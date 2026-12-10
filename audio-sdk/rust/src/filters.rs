//! The post-filter chain: what runs, and in which order.
//!
//! Denoising happens before this chain; the chain runs before the loudness
//! stage, because the gate and the expander have to compare against the level
//! the microphone delivered, not the level the gain stage normalised.
//!
//! Order: high-pass, gate, expander, keystroke attenuator, limiter.

use crate::config::FilterParams;
use crate::dsp::rms;
use crate::expander::Expander;
use crate::gate::Gate;
use crate::high_pass::HighPass;
use crate::keystroke::Keystroke;
use crate::{LIMIT, NF_MODE_STRONG};

/// The expander preset `strong` carries: RNNoise plus this, by design.
const STRONG_RATIO: f32 = 4.0;
const STRONG_THRESHOLD_DB: f32 = -40.0;

/// The selection the stages really run: `strong` adds its expander preset, and
/// the log prints the merged numbers instead of the raw toggles.
pub(crate) fn effective(mut params: FilterParams, mode: u32) -> FilterParams {
    if mode == NF_MODE_STRONG && !params.expander_enabled {
        params.expander_enabled = true;
        params.expander_ratio = STRONG_RATIO;
        params.expander_threshold_db = STRONG_THRESHOLD_DB;
    }
    params
}

/// Every stage, plus the state that says whether any of them is on.
pub(crate) struct Filters {
    params: FilterParams,
    channels: usize,
    high_pass: HighPass,
    gate: Gate,
    expander: Expander,
    keystroke: Keystroke,
    active: bool,
}

impl Filters {
    pub(crate) fn new() -> Self {
        Self {
            params: FilterParams::default(),
            channels: 0,
            high_pass: HighPass::new(),
            gate: Gate::new(),
            // Gentler and slower than the gate: it shapes the voice instead of
            // cutting it.
            expander: Expander::new(-50.0, 2.5, 24.0, 0.0, 20.0, 200.0),
            keystroke: Keystroke::new(),
            active: false,
        }
    }

    /// Applies a new selection, after [`effective`] merged the node's preset.
    pub(crate) fn configure(&mut self, params: FilterParams, mode: u32, channels: usize) {
        let params = effective(params, mode);
        // The merged selection is what the stages run: comparing against it
        // makes a frame that changes nothing cost two words of memory.
        if params == self.params && channels == self.channels {
            return;
        }
        self.high_pass
            .configure(params.high_pass_hz, params.high_pass_q);
        self.gate.configure(
            params.gate_enabled,
            params.gate_threshold_db,
            params.gate_range_db,
            params.gate_attack_ms,
            params.gate_hold_ms,
            params.gate_release_ms,
        );
        self.expander.configure(
            params.expander_enabled,
            params.expander_threshold_db,
            params.expander_ratio,
            params.expander_range_db,
            params.expander_hold_ms,
            params.expander_attack_ms,
            params.expander_release_ms,
        );
        self.keystroke.configure(
            params.keystroke_enabled,
            params.keystroke_depth_db,
            params.keystroke_hold_ms,
            params.keystroke_sensitivity,
        );
        self.params = params;
        self.channels = channels;
        self.active = self.high_pass.active()
            || params.gate_enabled
            || params.expander_enabled
            || params.keystroke_enabled;
    }

    pub(crate) fn reset(&mut self) {
        self.high_pass.reset();
        self.gate.reset();
        self.expander.reset();
        self.keystroke.reset();
    }

    /// Runs the chain in place on one block.
    pub(crate) fn process(&mut self, buffer: &mut [f32], channels: usize) {
        if !self.active || buffer.is_empty() {
            return;
        }
        let channels = channels.clamp(1, 2);
        self.high_pass.process(buffer, channels);
        // One level for both stages, taken before either of them moves it.
        let level = rms(buffer);
        self.gate.apply(buffer, level);
        self.expander.apply(buffer, level);
        self.keystroke.apply(buffer, channels);
        // The stages only attenuate, but the high-pass can overshoot on a step
        // and the encoder must never see a clipped sample.
        for sample in buffer.iter_mut() {
            *sample = if sample.is_finite() {
                sample.clamp(-LIMIT, LIMIT)
            } else {
                0.0
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: usize = 480;

    fn tone(frequency: f32, amplitude: f32) -> Vec<f32> {
        (0..FRAME)
            .map(|index| {
                amplitude
                    * (2.0 * std::f32::consts::PI * frequency * index as f32 / 48_000.0).sin()
            })
            .collect()
    }

    fn peak(buffer: &[f32]) -> f32 {
        buffer
            .iter()
            .fold(0.0f32, |acc, sample| acc.max(sample.abs()))
    }

    fn params() -> FilterParams {
        FilterParams::default()
    }

    #[test]
    fn an_empty_selection_is_a_no_op() {
        let mut filters = Filters::new();
        filters.configure(params(), crate::NF_MODE_LIGHT, 1);
        let mut buffer = tone(220.0, 0.25);
        let dry = buffer.clone();
        filters.process(&mut buffer, 1);
        assert_eq!(buffer, dry);
    }

    #[test]
    fn a_gate_runs_with_the_denoiser_off() {
        let mut filters = Filters::new();
        filters.configure(
            FilterParams {
                gate_enabled: true,
                gate_threshold_db: -30.0,
                ..params()
            },
            crate::NF_MODE_OFF,
            1,
        );
        let mut noise = tone(220.0, 0.001);
        for _ in 0..40 {
            filters.process(&mut noise, 1);
        }
        assert!(peak(&noise) < 0.0005, "{}", peak(&noise));
    }

    #[test]
    fn the_strong_node_carries_its_own_expander() {
        let mut filters = Filters::new();
        filters.configure(params(), crate::NF_MODE_STRONG, 1);
        let mut quiet = tone(220.0, 0.001);
        for _ in 0..120 {
            filters.process(&mut quiet, 1);
        }
        assert!(peak(&quiet) < 0.0005, "{}", peak(&quiet));
    }

    #[test]
    fn the_strong_preset_is_merged_but_the_users_own_wins() {
        let merged = effective(params(), crate::NF_MODE_STRONG);
        assert!(merged.expander_enabled);
        assert_eq!(merged.expander_ratio, STRONG_RATIO);
        assert_eq!(merged.expander_threshold_db, STRONG_THRESHOLD_DB);

        let own = FilterParams {
            expander_enabled: true,
            expander_ratio: 2.0,
            expander_threshold_db: -55.0,
            ..params()
        };
        assert_eq!(effective(own, crate::NF_MODE_STRONG), own);
        assert_eq!(effective(params(), crate::NF_MODE_LIGHT), params());
        assert_eq!(effective(params(), crate::NF_MODE_OFF), params());
    }

    #[test]
    fn the_chain_stays_small() {
        // One context is alive per call: a few hundred bytes of state is the
        // budget, and the crate allocates nothing per frame.
        let size = std::mem::size_of::<Filters>();
        assert!(size <= 384, "{size} bytes");
    }

    #[test]
    fn reset_reopens_the_stages() {
        let mut filters = Filters::new();
        filters.configure(
            FilterParams {
                gate_enabled: true,
                gate_threshold_db: -30.0,
                ..params()
            },
            crate::NF_MODE_LIGHT,
            1,
        );
        let mut noise = tone(220.0, 0.001);
        for _ in 0..40 {
            filters.process(&mut noise, 1);
        }
        assert!(peak(&noise) < 0.0005, "the gate had to close first");
        filters.reset();
        // After a reset the gate starts open: the first block is untouched.
        let mut fresh = tone(220.0, 0.001);
        filters.process(&mut fresh, 1);
        assert!(peak(&fresh) > 0.0009, "{}", peak(&fresh));
    }
}
