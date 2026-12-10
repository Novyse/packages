//! Filter selection shared with the app: the C layout, the atomics the audio
//! thread reads and the clamped form the stages consume.

use std::sync::atomic::{AtomicU32, Ordering};

use crate::dsp::{finite, sane_db};

/// Post filters the app switches on individually and tunes by hand. All of
/// them are optional and independent of the node: `off` plus a gate is a valid
/// setup.
///
/// Levels are dBFS: 0 is full scale, so every threshold is negative. Times are
/// milliseconds, rates in Hz. The struct is a flat bag of scalars so the same
/// layout works for the C ABI, the wasm module and the FFI: the app fills it
/// once per change, never per frame.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NfFilters {
    /// High-pass cutoff in Hz. 0 disables it.
    pub high_pass_hz: f32,
    /// High-pass resonance: 0.707 is Butterworth, higher peaks at the cutoff.
    pub high_pass_q: f32,
    /// Gate threshold in dBFS (-90..0).
    pub gate_threshold_db: f32,
    /// How far the closed gate pushes the signal down, in dB (6..90).
    pub gate_range_db: f32,
    /// Gate opening time in ms (0.1..50).
    pub gate_attack_ms: f32,
    /// How long the gate stays open after the level drops, in ms (0..300).
    pub gate_hold_ms: f32,
    /// Gate closing time in ms (5..1000).
    pub gate_release_ms: f32,
    /// Expander threshold in dBFS (-90..0).
    pub expander_threshold_db: f32,
    /// Downward expander ratio (1.0..8.0). 1.0 disables it.
    pub expander_ratio: f32,
    /// How far the expander pushes under the threshold, in dB (0..90).
    pub expander_range_db: f32,
    /// Expander opening time in ms (0.1..200).
    pub expander_attack_ms: f32,
    /// How long the expander stays open after the level drops, in ms.
    pub expander_hold_ms: f32,
    /// Expander closing time in ms (5..2000).
    pub expander_release_ms: f32,
    /// Keystroke ducking depth in dB (0..36).
    pub keystroke_depth_db: f32,
    /// How long a click keeps the attenuator closed, in ms (0..300).
    pub keystroke_hold_ms: f32,
    /// How eager the click detector is (0.0..1.0, higher catches more).
    pub keystroke_sensitivity: f32,
    /// Loudness target in dBFS (-40..-6).
    pub agc_target_db: f32,
    /// Loudest boost the loudness stage may apply, in dB (0..24).
    pub agc_max_db: f32,
    /// 1 enables the gate.
    pub gate_enabled: u32,
    /// 1 enables the expander.
    pub expander_enabled: u32,
    /// 1 enables the keystroke (transient) attenuator.
    pub keystroke_enabled: u32,
    /// 1 enables the loudness stage.
    pub agc_enabled: u32,
}

// Field order of [`NfFilters`], one atomic slot per word. Named so `load` and
// `store` cannot drift from the layout above.
const HIGH_PASS_HZ: usize = 0;
const HIGH_PASS_Q: usize = 1;
const GATE_DB: usize = 2;
const GATE_RANGE: usize = 3;
const GATE_ATTACK: usize = 4;
const GATE_HOLD: usize = 5;
const GATE_RELEASE: usize = 6;
const EXPANDER_DB: usize = 7;
const EXPANDER_RATIO: usize = 8;
const EXPANDER_RANGE: usize = 9;
const EXPANDER_ATTACK: usize = 10;
const EXPANDER_HOLD: usize = 11;
const EXPANDER_RELEASE: usize = 12;
const KEYSTROKE_DEPTH: usize = 13;
const KEYSTROKE_HOLD: usize = 14;
const KEYSTROKE_SENSITIVITY: usize = 15;
const AGC_TARGET: usize = 16;
const AGC_MAX: usize = 17;
const GATE: usize = 18;
const EXPANDER: usize = 19;
const KEYSTROKE: usize = 20;
const AGC: usize = 21;
const SLOTS: usize = 22;

// Selected filters, read by the audio thread on every frame exactly like the
// mode: one atomic per field, so a change never locks the capture. Written by
// `nf_set_filters_global` from the app's thread.
static SELECTION: [AtomicU32; SLOTS] = [
    AtomicU32::new(f32::to_bits(0.0)),
    AtomicU32::new(f32::to_bits(0.707)),
    AtomicU32::new(f32::to_bits(-42.0)),
    AtomicU32::new(f32::to_bits(80.0)),
    AtomicU32::new(f32::to_bits(2.0)),
    AtomicU32::new(f32::to_bits(40.0)),
    AtomicU32::new(f32::to_bits(120.0)),
    AtomicU32::new(f32::to_bits(-50.0)),
    AtomicU32::new(f32::to_bits(2.5)),
    AtomicU32::new(f32::to_bits(24.0)),
    AtomicU32::new(f32::to_bits(20.0)),
    AtomicU32::new(f32::to_bits(0.0)),
    AtomicU32::new(f32::to_bits(200.0)),
    AtomicU32::new(f32::to_bits(12.0)),
    AtomicU32::new(f32::to_bits(40.0)),
    AtomicU32::new(f32::to_bits(0.6)),
    AtomicU32::new(f32::to_bits(-18.0)),
    AtomicU32::new(f32::to_bits(12.0)),
    AtomicU32::new(0),
    AtomicU32::new(0),
    AtomicU32::new(0),
    AtomicU32::new(1),
];

/// The selection as the audio thread sees it.
///
/// A plain `Copy` value: the audio loop loads it once per frame and compares it
/// with the one it already applied, so reconfiguring costs nothing while the
/// settings do not change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FilterParams {
    pub(crate) high_pass_hz: f32,
    pub(crate) high_pass_q: f32,
    pub(crate) gate_enabled: bool,
    pub(crate) gate_threshold_db: f32,
    pub(crate) gate_range_db: f32,
    pub(crate) gate_attack_ms: f32,
    pub(crate) gate_hold_ms: f32,
    pub(crate) gate_release_ms: f32,
    pub(crate) expander_enabled: bool,
    pub(crate) expander_threshold_db: f32,
    pub(crate) expander_ratio: f32,
    pub(crate) expander_range_db: f32,
    pub(crate) expander_attack_ms: f32,
    pub(crate) expander_hold_ms: f32,
    pub(crate) expander_release_ms: f32,
    pub(crate) keystroke_enabled: bool,
    pub(crate) keystroke_depth_db: f32,
    pub(crate) keystroke_hold_ms: f32,
    pub(crate) keystroke_sensitivity: f32,
    pub(crate) agc_enabled: bool,
    pub(crate) agc_target_db: f32,
    pub(crate) agc_max_db: f32,
}

impl Default for FilterParams {
    fn default() -> Self {
        Self {
            high_pass_hz: 0.0,
            high_pass_q: 0.707,
            gate_enabled: false,
            gate_threshold_db: -42.0,
            gate_range_db: 80.0,
            gate_attack_ms: 2.0,
            gate_hold_ms: 40.0,
            gate_release_ms: 120.0,
            expander_enabled: false,
            expander_threshold_db: -50.0,
            expander_ratio: 2.5,
            expander_range_db: 24.0,
            expander_attack_ms: 20.0,
            expander_hold_ms: 0.0,
            expander_release_ms: 200.0,
            keystroke_enabled: false,
            keystroke_depth_db: 12.0,
            keystroke_hold_ms: 40.0,
            keystroke_sensitivity: 0.6,
            agc_enabled: true,
            agc_target_db: -18.0,
            agc_max_db: 12.0,
        }
    }
}

/// A value clamped into `lo..hi`, with `fallback` when it is not a number.
fn clamp(value: f32, fallback: f32, lo: f32, hi: f32) -> f32 {
    finite(value, fallback).clamp(lo, hi)
}

impl FilterParams {
    /// Clamps what the caller sent into the ranges the stages expect, so a wild
    /// value from the settings cannot silence the microphone.
    pub(crate) fn from_c(filters: &NfFilters) -> Self {
        let defaults = Self::default();
        Self {
            high_pass_hz: clamp(filters.high_pass_hz, 0.0, 0.0, 4000.0),
            high_pass_q: clamp(filters.high_pass_q, defaults.high_pass_q, 0.3, 3.0),
            gate_enabled: filters.gate_enabled != 0,
            gate_threshold_db: sane_db(filters.gate_threshold_db, defaults.gate_threshold_db),
            gate_range_db: clamp(filters.gate_range_db, defaults.gate_range_db, 6.0, 90.0),
            gate_attack_ms: clamp(filters.gate_attack_ms, defaults.gate_attack_ms, 0.1, 50.0),
            gate_hold_ms: clamp(filters.gate_hold_ms, defaults.gate_hold_ms, 0.0, 300.0),
            gate_release_ms: clamp(
                filters.gate_release_ms,
                defaults.gate_release_ms,
                5.0,
                1000.0,
            ),
            expander_enabled: filters.expander_enabled != 0,
            expander_threshold_db: sane_db(
                filters.expander_threshold_db,
                defaults.expander_threshold_db,
            ),
            expander_ratio: clamp(filters.expander_ratio, 1.0, 1.0, 8.0),
            expander_range_db: clamp(
                filters.expander_range_db,
                defaults.expander_range_db,
                0.0,
                90.0,
            ),
            expander_attack_ms: clamp(
                filters.expander_attack_ms,
                defaults.expander_attack_ms,
                0.1,
                200.0,
            ),
            expander_hold_ms: clamp(
                filters.expander_hold_ms,
                defaults.expander_hold_ms,
                0.0,
                500.0,
            ),
            expander_release_ms: clamp(
                filters.expander_release_ms,
                defaults.expander_release_ms,
                5.0,
                2000.0,
            ),
            keystroke_enabled: filters.keystroke_enabled != 0,
            keystroke_depth_db: clamp(
                filters.keystroke_depth_db,
                defaults.keystroke_depth_db,
                0.0,
                36.0,
            ),
            keystroke_hold_ms: clamp(
                filters.keystroke_hold_ms,
                defaults.keystroke_hold_ms,
                0.0,
                300.0,
            ),
            keystroke_sensitivity: clamp(
                filters.keystroke_sensitivity,
                defaults.keystroke_sensitivity,
                0.0,
                1.0,
            ),
            agc_enabled: filters.agc_enabled != 0,
            agc_target_db: clamp(filters.agc_target_db, defaults.agc_target_db, -40.0, -6.0),
            agc_max_db: clamp(filters.agc_max_db, defaults.agc_max_db, 0.0, 24.0),
        }
    }

    /// Reads the selection the app stored.
    pub(crate) fn load() -> Self {
        let value = |slot: usize| f32::from_bits(SELECTION[slot].load(Ordering::Acquire));
        let flag = |slot: usize| SELECTION[slot].load(Ordering::Acquire) != 0;
        Self {
            high_pass_hz: value(HIGH_PASS_HZ),
            high_pass_q: value(HIGH_PASS_Q),
            gate_enabled: flag(GATE),
            gate_threshold_db: value(GATE_DB),
            gate_range_db: value(GATE_RANGE),
            gate_attack_ms: value(GATE_ATTACK),
            gate_hold_ms: value(GATE_HOLD),
            gate_release_ms: value(GATE_RELEASE),
            expander_enabled: flag(EXPANDER),
            expander_threshold_db: value(EXPANDER_DB),
            expander_ratio: value(EXPANDER_RATIO),
            expander_range_db: value(EXPANDER_RANGE),
            expander_attack_ms: value(EXPANDER_ATTACK),
            expander_hold_ms: value(EXPANDER_HOLD),
            expander_release_ms: value(EXPANDER_RELEASE),
            keystroke_enabled: flag(KEYSTROKE),
            keystroke_depth_db: value(KEYSTROKE_DEPTH),
            keystroke_hold_ms: value(KEYSTROKE_HOLD),
            keystroke_sensitivity: value(KEYSTROKE_SENSITIVITY),
            agc_enabled: flag(AGC),
            agc_target_db: value(AGC_TARGET),
            agc_max_db: value(AGC_MAX),
        }
    }

    pub(crate) fn store(&self) {
        let put = |slot: usize, value: f32| {
            SELECTION[slot].store(value.to_bits(), Ordering::Release);
        };
        let flag = |slot: usize, value: bool| {
            SELECTION[slot].store(u32::from(value), Ordering::Release);
        };
        put(HIGH_PASS_HZ, self.high_pass_hz);
        put(HIGH_PASS_Q, self.high_pass_q);
        put(GATE_DB, self.gate_threshold_db);
        put(GATE_RANGE, self.gate_range_db);
        put(GATE_ATTACK, self.gate_attack_ms);
        put(GATE_HOLD, self.gate_hold_ms);
        put(GATE_RELEASE, self.gate_release_ms);
        put(EXPANDER_DB, self.expander_threshold_db);
        put(EXPANDER_RATIO, self.expander_ratio);
        put(EXPANDER_RANGE, self.expander_range_db);
        put(EXPANDER_ATTACK, self.expander_attack_ms);
        put(EXPANDER_HOLD, self.expander_hold_ms);
        put(EXPANDER_RELEASE, self.expander_release_ms);
        put(KEYSTROKE_DEPTH, self.keystroke_depth_db);
        put(KEYSTROKE_HOLD, self.keystroke_hold_ms);
        put(KEYSTROKE_SENSITIVITY, self.keystroke_sensitivity);
        put(AGC_TARGET, self.agc_target_db);
        put(AGC_MAX, self.agc_max_db);
        flag(GATE, self.gate_enabled);
        flag(EXPANDER, self.expander_enabled);
        flag(KEYSTROKE, self.keystroke_enabled);
        flag(AGC, self.agc_enabled);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_matches_the_slots() {
        // One atomic per field: a field added to the struct without a slot would
        // make `load` return a selection the caller never asked for.
        assert_eq!(std::mem::size_of::<NfFilters>() / 4, SLOTS);
    }

    fn tuned() -> FilterParams {
        FilterParams {
            high_pass_hz: 90.0,
            high_pass_q: 1.2,
            gate_enabled: true,
            gate_threshold_db: -38.0,
            gate_range_db: 60.0,
            gate_attack_ms: 1.5,
            gate_hold_ms: 30.0,
            gate_release_ms: 150.0,
            expander_enabled: true,
            expander_threshold_db: -48.0,
            expander_ratio: 3.5,
            expander_range_db: 18.0,
            expander_attack_ms: 15.0,
            expander_hold_ms: 10.0,
            expander_release_ms: 250.0,
            keystroke_enabled: true,
            keystroke_depth_db: 18.0,
            keystroke_hold_ms: 60.0,
            keystroke_sensitivity: 0.4,
            agc_enabled: false,
            agc_target_db: -20.0,
            agc_max_db: 9.0,
        }
    }

    #[test]
    fn a_round_trip_through_the_atomics_keeps_every_field() {
        let params = tuned();
        params.store();
        assert_eq!(FilterParams::load(), params);
        // Leave the process-wide selection where the other tests expect it.
        FilterParams::default().store();
    }

    #[test]
    fn every_field_survives_the_c_layout() {
        let params = tuned();
        // The C struct mirrors `FilterParams`, so the same numbers round-trip
        // through it without a shock.
        let filters = NfFilters {
            high_pass_hz: params.high_pass_hz,
            high_pass_q: params.high_pass_q,
            gate_threshold_db: params.gate_threshold_db,
            gate_range_db: params.gate_range_db,
            gate_attack_ms: params.gate_attack_ms,
            gate_hold_ms: params.gate_hold_ms,
            gate_release_ms: params.gate_release_ms,
            expander_threshold_db: params.expander_threshold_db,
            expander_ratio: params.expander_ratio,
            expander_range_db: params.expander_range_db,
            expander_attack_ms: params.expander_attack_ms,
            expander_hold_ms: params.expander_hold_ms,
            expander_release_ms: params.expander_release_ms,
            keystroke_depth_db: params.keystroke_depth_db,
            keystroke_hold_ms: params.keystroke_hold_ms,
            keystroke_sensitivity: params.keystroke_sensitivity,
            agc_target_db: params.agc_target_db,
            agc_max_db: params.agc_max_db,
            gate_enabled: 1,
            expander_enabled: 1,
            keystroke_enabled: 1,
            agc_enabled: 0,
        };
        assert_eq!(FilterParams::from_c(&filters), params);
    }

    #[test]
    fn wild_values_are_clamped_not_trusted() {
        let params = FilterParams::from_c(&NfFilters {
            high_pass_hz: f32::NAN,
            high_pass_q: 99.0,
            gate_threshold_db: 12.0,
            gate_range_db: 400.0,
            gate_attack_ms: -5.0,
            gate_hold_ms: f32::INFINITY,
            gate_release_ms: 0.0,
            expander_threshold_db: -400.0,
            expander_ratio: 40.0,
            expander_range_db: -3.0,
            expander_attack_ms: 9_000.0,
            expander_hold_ms: -1.0,
            expander_release_ms: 90_000.0,
            keystroke_depth_db: 90.0,
            keystroke_hold_ms: 9_000.0,
            keystroke_sensitivity: 4.0,
            agc_target_db: 3.0,
            agc_max_db: 60.0,
            gate_enabled: 7,
            expander_enabled: 0,
            keystroke_enabled: 1,
            agc_enabled: 1,
        });
        assert_eq!(params.high_pass_hz, 0.0);
        assert_eq!(params.high_pass_q, 3.0);
        assert_eq!(params.gate_threshold_db, 0.0);
        assert_eq!(params.gate_range_db, 90.0);
        assert_eq!(params.gate_attack_ms, 0.1);
        assert_eq!(params.gate_hold_ms, FilterParams::default().gate_hold_ms);
        assert_eq!(params.gate_release_ms, 5.0);
        assert_eq!(params.expander_ratio, 8.0);
        assert_eq!(params.expander_threshold_db, -90.0);
        assert_eq!(params.expander_range_db, 0.0);
        assert_eq!(params.expander_release_ms, 2000.0);
        assert_eq!(params.keystroke_depth_db, 36.0);
        assert_eq!(params.keystroke_sensitivity, 1.0);
        assert_eq!(params.agc_target_db, -6.0);
        assert_eq!(params.agc_max_db, 24.0);
        assert!(params.gate_enabled);
        assert!(!params.expander_enabled);
        assert!(params.keystroke_enabled);
        assert!(params.agc_enabled);
    }

    #[test]
    fn a_zeroed_struct_leaves_the_filters_off() {
        // A caller that never filled the struct gets passthrough, never
        // silence: every flag is off and ratio 1 means bypass.
        let params = FilterParams::from_c(&NfFilters::default());
        assert!(!params.gate_enabled && !params.expander_enabled && !params.keystroke_enabled);
        assert!(!params.agc_enabled);
        assert_eq!(params.high_pass_hz, 0.0);
        assert_eq!(params.expander_ratio, 1.0);
    }
}
