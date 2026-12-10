//! Downward expander.
//!
//! Under the threshold the level is pushed down by
//! `(threshold - level) * (1 - 1/ratio)` dB, never more than the stage's range.
//! The gate ([`crate::gate`]) is the same law with a steep ratio, a short hold
//! and a large range, so one implementation covers both and the settings only
//! move numbers.

use crate::dsp::{db_to_linear, one_pole, sane_db};

pub(crate) struct Expander {
    threshold_db: f32,
    /// `1 - 1/ratio`, precomputed: the block path multiplies by it.
    slope: f32,
    range_db: f32,
    /// Blocks the stage stays fully open after the level was above threshold.
    hold_blocks: u32,
    open_blocks: u32,
    /// Gain smoothing: opening (attack) and closing (release).
    attack: f32,
    release: f32,
    gain: f32,
    enabled: bool,
}

impl Expander {
    pub(crate) fn new(
        threshold_db: f32,
        ratio: f32,
        range_db: f32,
        hold_ms: f32,
        attack_ms: f32,
        release_ms: f32,
    ) -> Self {
        Self {
            threshold_db,
            slope: 1.0 - 1.0 / ratio.max(1.0),
            range_db,
            hold_blocks: (hold_ms / 10.0).round().min(50.0) as u32,
            open_blocks: 0,
            attack: one_pole(attack_ms),
            release: one_pole(release_ms),
            gain: 1.0,
            enabled: false,
        }
    }

    /// Applies a selection. A ratio of 1 (or less) leaves no work to do, so the
    /// stage stays bypassed even when it is flagged on.
    ///
    /// `hold_ms` is how long the stage stays open after the level was above the
    /// threshold, `attack_ms` how fast it opens and `release_ms` how slowly it
    /// closes.
    pub(crate) fn configure(
        &mut self,
        enabled: bool,
        threshold_db: f32,
        ratio: f32,
        range_db: f32,
        hold_ms: f32,
        attack_ms: f32,
        release_ms: f32,
    ) {
        let ratio = ratio.clamp(1.0, 8.0);
        self.enabled = enabled && ratio > 1.0 + 1e-3;
        self.threshold_db = sane_db(threshold_db, self.threshold_db);
        self.slope = 1.0 - 1.0 / ratio.max(1.0);
        self.range_db = range_db.clamp(0.0, 90.0);
        self.hold_blocks = (hold_ms.max(0.0) / 10.0).round().min(50.0) as u32;
        self.attack = one_pole(attack_ms.max(0.1));
        self.release = one_pole(release_ms.max(5.0));
    }

    pub(crate) fn reset(&mut self) {
        self.gain = 1.0;
        self.open_blocks = 0;
    }

    /// Ramps the gain towards what the block's level asks for: up on `attack`
    /// (the gate opening), down on `release` (it closing).
    pub(crate) fn apply(&mut self, buffer: &mut [f32], rms: f32) {
        if !self.enabled {
            return;
        }
        let target = self.target(rms);
        let coefficient = if target > self.gain {
            self.attack
        } else {
            self.release
        };
        for sample in buffer.iter_mut() {
            self.gain += (target - self.gain) * coefficient;
            *sample *= self.gain;
        }
    }

    fn target(&mut self, rms: f32) -> f32 {
        let level = if rms <= 1e-7 {
            -140.0
        } else {
            20.0 * rms.log10()
        };
        if level >= self.threshold_db {
            // Speech: stay open for the hold time, so a pause between
            // syllables does not chop the word.
            self.open_blocks = self.hold_blocks;
            return 1.0;
        }
        if self.open_blocks > 0 {
            self.open_blocks -= 1;
            return 1.0;
        }
        let reduction = (self.threshold_db - level) * self.slope;
        db_to_linear(-reduction.min(self.range_db))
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

    fn expander() -> Expander {
        let mut expander = Expander::new(-30.0, 4.0, 24.0, 0.0, 20.0, 200.0);
        expander.configure(true, -30.0, 4.0, 24.0, 0.0, 20.0, 200.0);
        expander
    }

    #[test]
    fn above_the_threshold_nothing_happens() {
        let mut expander = expander();
        let mut buffer = tone(0.2);
        for _ in 0..20 {
            let level = crate::dsp::rms(&buffer);
            expander.apply(&mut buffer, level);
        }
        assert!(peak(&buffer) > 0.19, "{}", peak(&buffer));
    }

    #[test]
    fn below_the_threshold_follows_the_ratio() {
        let mut expander = expander();
        let mut buffer = tone(0.001);
        for _ in 0..120 {
            let level = crate::dsp::rms(&buffer);
            expander.apply(&mut buffer, level);
        }
        // -60 dBFS, 30 dB under the threshold, 4:1 -> 22.5 dB down.
        assert!(peak(&buffer) < 0.0005, "{}", peak(&buffer));
    }

    #[test]
    fn a_disabled_expander_is_a_no_op() {
        let mut expander = Expander::new(-30.0, 4.0, 24.0, 0.0, 20.0, 200.0);
        expander.configure(false, -30.0, 4.0, 24.0, 0.0, 20.0, 200.0);
        let mut buffer = tone(0.001);
        let dry = buffer.clone();
        let level = crate::dsp::rms(&buffer);
        expander.apply(&mut buffer, level);
        assert_eq!(buffer, dry);
    }

    #[test]
    fn hold_keeps_the_stage_open_across_a_pause() {
        let mut expander = Expander::new(-30.0, 4.0, 24.0, 100.0, 1.0, 1.0);
        expander.configure(true, -30.0, 4.0, 24.0, 100.0, 1.0, 1.0);
        let mut speech = tone(0.2);
        let level = crate::dsp::rms(&speech);
        expander.apply(&mut speech, level);
        // A quiet block right after speech stays open thanks to the hold.
        let mut pause = tone(0.001);
        let level = crate::dsp::rms(&pause);
        expander.apply(&mut pause, level);
        assert!(peak(&pause) > 0.0009, "{}", peak(&pause));
    }
}
