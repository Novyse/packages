//! Noise gate.
//!
//! Silence under a threshold gets pushed down to nothing, so a call does not
//! carry the room, the fan or the keyboard between phrases. It is the
//! [`crate::expander`] law with a steep ratio, a short hold and a large range:
//! open and closed are the only audible states, and the hold keeps word tails
//! from being clipped.

use crate::expander::Expander;

/// Steep enough that the gate reads as open or closed, not as a slope.
const RATIO: f32 = 20.0;

pub(crate) struct Gate {
    inner: Expander,
}

impl Gate {
    /// -42 dBFS: under a quiet voice, over the noise floor of a normal room.
    pub(crate) const DEFAULT_THRESHOLD_DB: f32 = -42.0;

    pub(crate) fn new() -> Self {
        Self {
            // Closes on noise within ~20 ms, opens on speech without a click,
            // and stays open 40 ms after the level drops.
            inner: Expander::new(
                Self::DEFAULT_THRESHOLD_DB,
                RATIO,
                80.0,
                40.0,
                2.0,
                120.0,
            ),
        }
    }

    /// `threshold_db` is the level where the gate starts closing, `range_db`
    /// how far the closed gate pushes the signal down; the times are the
    /// opening (`attack`), the stay-open after the level drops (`hold`) and the
    /// closing (`release`), all in milliseconds.
    pub(crate) fn configure(
        &mut self,
        enabled: bool,
        threshold_db: f32,
        range_db: f32,
        attack_ms: f32,
        hold_ms: f32,
        release_ms: f32,
    ) {
        self.inner.configure(
            enabled,
            threshold_db,
            RATIO,
            range_db,
            hold_ms,
            attack_ms,
            release_ms,
        );
    }

    pub(crate) fn reset(&mut self) {
        self.inner.reset();
    }

    pub(crate) fn apply(&mut self, buffer: &mut [f32], rms: f32) {
        self.inner.apply(buffer, rms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: usize = 480;

    fn tone(amplitude: f32) -> Vec<f32> {
        (0..FRAME)
            .map(|index| {
                amplitude
                    * (2.0 * std::f32::consts::PI * 220.0 * index as f32 / 48_000.0).sin()
            })
            .collect()
    }

    fn peak(buffer: &[f32]) -> f32 {
        buffer
            .iter()
            .fold(0.0f32, |acc, sample| acc.max(sample.abs()))
    }

    #[test]
    fn closes_on_steady_noise() {
        let mut gate = Gate::new();
        gate.configure(true, -30.0, 80.0, 2.0, 40.0, 120.0);
        let mut noise = tone(0.001);
        for _ in 0..40 {
            let level = crate::dsp::rms(&noise);
            gate.apply(&mut noise, level);
        }
        assert!(peak(&noise) < 0.0005, "{}", peak(&noise));
    }

    #[test]
    fn opens_on_speech() {
        let mut gate = Gate::new();
        gate.configure(true, -30.0, 80.0, 2.0, 40.0, 120.0);
        let mut voice = tone(0.2);
        for _ in 0..10 {
            let level = crate::dsp::rms(&voice);
            gate.apply(&mut voice, level);
        }
        assert!(peak(&voice) > 0.19, "{}", peak(&voice));
    }

    #[test]
    fn a_small_range_keeps_the_room_audible() {
        // 6 dB is the gentlest the settings allow: the gate still lets the room
        // through, it only takes the edge off.
        let mut gate = Gate::new();
        gate.configure(true, -30.0, 6.0, 2.0, 40.0, 120.0);
        // A fresh block per iteration: the gate state settles while the source
        // keeps its level, instead of the gain compounding on itself.
        let mut noise = tone(0.001);
        for _ in 0..80 {
            noise = tone(0.001);
            let level = crate::dsp::rms(&noise);
            gate.apply(&mut noise, level);
        }
        // 6 dB down from -60 dBFS is -66, so the room is still there.
        assert!(peak(&noise) > 0.0004, "{}", peak(&noise));
    }

    #[test]
    fn a_forever_closed_threshold_still_opens_on_speech() {
        // -60 dBFS is the lowest the settings allow: anything audible above it
        // has to get through, or the call would be silent.
        let mut gate = Gate::new();
        gate.configure(true, -60.0, 80.0, 2.0, 40.0, 120.0);
        let mut voice = tone(0.01);
        for _ in 0..10 {
            let level = crate::dsp::rms(&voice);
            gate.apply(&mut voice, level);
        }
        assert!(peak(&voice) > 0.009, "{}", peak(&voice));
    }

    #[test]
    fn disabled_is_a_no_op() {
        let mut gate = Gate::new();
        gate.configure(false, -30.0, 80.0, 2.0, 40.0, 120.0);
        let mut noise = tone(0.001);
        let dry = noise.clone();
        let level = crate::dsp::rms(&noise);
        gate.apply(&mut noise, level);
        assert_eq!(noise, dry);
    }
}
