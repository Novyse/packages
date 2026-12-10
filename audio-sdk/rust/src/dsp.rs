//! Primitives shared by the filter stages: level maths and smoothing.
//!
//! Everything here is allocation-free: the stages call it from the audio
//! thread, where nothing may allocate, lock or read a clock.

use crate::NF_RATE;

/// Linear gain of a level in dBFS.
pub(crate) fn db_to_linear(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// `value`, or `fallback` when it is NaN or infinite.
pub(crate) fn finite(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

/// A threshold in dBFS, kept in a range that always leaves the microphone
/// audible once speech is above it.
pub(crate) fn sane_db(value: f32, fallback: f32) -> f32 {
    finite(value, fallback).clamp(-90.0, 0.0)
}

/// One-pole smoothing coefficient for a time constant in milliseconds at
/// [`NF_RATE`].
pub(crate) fn one_pole(ms: f32) -> f32 {
    if ms <= 0.0 {
        return 1.0;
    }
    1.0 - (-1.0 / (ms * 0.001 * NF_RATE as f32)).exp()
}

/// RMS level of a block, linear (1.0 is full scale).
pub(crate) fn rms(buffer: &[f32]) -> f32 {
    if buffer.is_empty() {
        return 0.0;
    }
    let mut sum = 0.0f32;
    for sample in buffer.iter() {
        sum += *sample * *sample;
    }
    (sum / buffer.len() as f32).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothing_hits_the_usual_landmark() {
        // A one-pole with a 10 ms constant is ~63% of the way after 10 ms,
        // i.e. after 480 samples at 48 kHz.
        let coefficient = one_pole(10.0);
        let mut value = 0.0f32;
        for _ in 0..480 {
            value += (1.0 - value) * coefficient;
        }
        assert!((value - 0.632).abs() < 0.01, "{value}");
        assert_eq!(one_pole(0.0), 1.0, "zero time means no smoothing");
    }

    #[test]
    fn rms_of_a_constant_and_of_silence() {
        assert!((rms(&[0.5f32; 480]) - 0.5).abs() < 1e-6);
        assert_eq!(rms(&[]), 0.0);
        assert_eq!(rms(&[0.0; 4]), 0.0);
    }

    #[test]
    fn db_conversion_and_clamping() {
        assert!((db_to_linear(-6.0) - 0.501_187_2).abs() < 1e-4);
        assert_eq!(db_to_linear(0.0), 1.0);
        assert_eq!(sane_db(f32::NAN, -42.0), -42.0);
        assert_eq!(sane_db(3.0, -42.0), 0.0);
        assert_eq!(finite(f32::INFINITY, 7.0), 7.0);
    }
}
