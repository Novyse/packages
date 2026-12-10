//! Loudness stage: the RMS gain that replaces WebRTC's automatic gain control.
//!
//! Shared by every node, so switching mode does not change how loud the
//! microphone sounds. Attack is fast and release slow: no pumping on speech.
//! Target and the loudest boost are the user's call.

use crate::dsp::db_to_linear;
use crate::LIMIT;

/// Keep the gain usable for quiet headsets without lifting the noise floor.
const MIN: f32 = 0.15;

pub(crate) struct Gain {
    enabled: bool,
    /// Wanted RMS after the stage, linear.
    target: f32,
    /// Loudest boost the stage may apply, linear.
    max: f32,
    smoothed: f32,
}

impl Gain {
    /// -18 dBFS target and +12 dB of boost: speech sits where the encoder
    /// expects it without amplifying the room.
    pub(crate) fn new() -> Self {
        let mut gain = Self {
            enabled: true,
            target: db_to_linear(-18.0),
            max: db_to_linear(12.0),
            smoothed: 1.0,
        };
        gain.configure(true, -18.0, 12.0);
        gain
    }

    /// `target_db` is the RMS the stage aims for, `max_db` the loudest boost it
    /// may apply; both are clamped to what keeps the microphone audible and the
    /// encoder happy.
    pub(crate) fn configure(&mut self, enabled: bool, target_db: f32, max_db: f32) {
        self.enabled = enabled;
        self.target = db_to_linear(target_db.clamp(-40.0, -6.0)).clamp(0.01, 0.5);
        self.max = db_to_linear(max_db.clamp(0.0, 24.0)).max(1.0);
    }

    pub(crate) fn process(&mut self, buffer: &mut [f32]) {
        if !self.enabled || buffer.is_empty() {
            return;
        }
        let mut sum = 0.0f32;
        for sample in buffer.iter() {
            sum += *sample * *sample;
        }
        let rms = (sum / buffer.len() as f32).sqrt();
        if rms <= 1e-6 {
            // Silence: hold the gain instead of ramping it up on noise.
            return;
        }
        let wanted = (self.target / rms).clamp(MIN, self.max);
        // Attack fast (10 ms), release slow (500 ms): no pumping.
        let coefficient = if wanted < self.smoothed { 0.35 } else { 0.012 };
        self.smoothed += (wanted - self.smoothed) * coefficient;
        for sample in buffer.iter_mut() {
            *sample = (*sample * self.smoothed).clamp(-LIMIT, LIMIT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(amplitude: f32) -> Vec<f32> {
        (0..480)
            .map(|index| {
                amplitude
                    * (2.0 * std::f32::consts::PI * 440.0 * index as f32 / 48_000.0).sin()
            })
            .collect()
    }

    #[test]
    fn quiet_speech_is_raised_towards_the_target() {
        let mut gain = Gain::new();
        let amplitude = 0.002f32;
        let mut buffer = block(amplitude);
        let mut peak = 0.0f32;
        for _ in 0..40 {
            gain.process(&mut buffer);
            peak = buffer.iter().fold(peak, |acc, v| acc.max(v.abs()));
        }
        assert!(peak > amplitude * 1.5, "{peak}");
    }

    #[test]
    fn silence_keeps_the_gain_and_the_output_clean() {
        let mut gain = Gain::new();
        let mut buffer = vec![0.0f32; 480];
        gain.process(&mut buffer);
        assert!(buffer.iter().all(|value| *value == 0.0));
    }

    #[test]
    fn the_output_never_clips() {
        let mut gain = Gain::new();
        let mut buffer = vec![0.9f32; 480];
        for _ in 0..10 {
            gain.process(&mut buffer);
        }
        assert!(buffer.iter().all(|value| value.abs() <= LIMIT + 1e-6));
    }

    #[test]
    fn a_disabled_stage_is_a_no_op() {
        let mut gain = Gain::new();
        gain.configure(false, -18.0, 12.0);
        let mut buffer = block(0.002);
        let dry = buffer.clone();
        gain.process(&mut buffer);
        assert_eq!(buffer, dry);
    }

    #[test]
    fn the_boost_ceiling_is_followed() {
        let mut quiet = Gain::new();
        quiet.configure(true, -18.0, 0.0);
        let mut buffer = block(0.002);
        for _ in 0..200 {
            quiet.process(&mut buffer);
        }
        let peak = buffer.iter().fold(0.0f32, |acc, v| acc.max(v.abs()));
        assert!(peak < 0.01, "boost above the ceiling: {peak}");
    }
}
