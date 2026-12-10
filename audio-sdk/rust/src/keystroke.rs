//! Keystroke attenuator.
//!
//! A keyboard click is a *high-frequency transient*: its energy sits above the
//! voice, and it reaches that energy in under a millisecond. A vowel has almost
//! nothing up there, and a sibilant — the other broadband sound a microphone
//! picks up — takes tens of milliseconds to get there.
//!
//! So the detector watches the signal above [`CLICK_HZ`] and asks three
//! questions at once: is it loud enough to bother (floor), did it jump far above
//! the bed of high frequencies the room and the voice already had (rise), and is
//! it a significant share of the whole level (share). A steady hiss fails the
//! rise test once it has settled; a voice fails the floor. No model, no FFT, no
//! look-ahead.
//!
//! When it trips, the next blocks are ducked by the configured depth with an
//! attack short enough to catch the click's own body, not just its tail: the
//! ear reads that as the click getting softer instead of the voice dropping out.

use crate::dsp::{db_to_linear, one_pole};
use crate::NF_RATE;

/// Everything above this is where a click lives and a vowel does not.
const CLICK_HZ: f32 = 3_500.0;

pub(crate) struct Keystroke {
    /// Two-pole high-pass state, `[pole][channel]`: one pole leaks a 220 Hz
    /// voice at -24 dB, two at -48 dB, which is what keeps vowels out.
    hp_in: [[f32; 2]; 2],
    hp_out: [[f32; 2]; 2],
    /// High-pass coefficient: 1 / (1 + 2*pi*fc/rate).
    hp_a: f32,
    /// 0.5 ms: long enough to see the burst, short enough not to smear it.
    fast: f32,
    /// 250 ms: slow enough that ordinary typing does not raise the bed between
    /// two clicks.
    bed_coefficient: f32,
    /// 80 ms: the voice level the click is compared against.
    level_coefficient: f32,
    /// Fast envelope of the high-passed signal: the click itself.
    hf: f32,
    /// Slow envelope of the same signal: the bed a click has to stand out of.
    bed: f32,
    /// Slow envelope of the full-band level: the level it has to be a share of.
    level: f32,
    duck: f32,
    /// Samples left of the current duck.
    remaining: u32,
    enabled: bool,
    attack: f32,
    release: f32,
    /// Linear gain the duck aims for.
    depth: f32,
    /// Samples a click keeps the duck closed.
    hold: u32,
    /// How far above `bed` the click has to rise (1.0 = no rise at all).
    rise: f32,
    /// High-frequency share of the level that counts as a click.
    share: f32,
    /// A click has to be this loud to be worth ducking, linear.
    floor: f32,
}

impl Keystroke {
    /// 40 ms: the burst, its mechanical tail and the room's answer.
    const DEFAULT_HOLD_MS: f32 = 40.0;
    /// -55 dBFS: a click at arm's length with the fan running is still this
    /// loud, and ducking it is the whole point.
    const FLOOR: f32 = 0.0018;

    pub(crate) fn new() -> Self {
        let w = 2.0 * std::f32::consts::PI * CLICK_HZ / NF_RATE as f32;
        let mut keystroke = Self {
            hp_in: [[0.0; 2]; 2],
            hp_out: [[0.0; 2]; 2],
            hp_a: 1.0 / (1.0 + w),
            fast: one_pole(0.5),
            bed_coefficient: one_pole(250.0),
            level_coefficient: one_pole(80.0),
            hf: 0.0,
            bed: 0.0,
            level: 0.0,
            duck: 1.0,
            remaining: 0,
            enabled: false,
            // Fast enough for the duck to be down before the click's body is
            // over: at 0.2 ms it is 90% closed within 1 ms.
            attack: one_pole(0.2),
            release: one_pole(60.0),
            depth: db_to_linear(-12.0),
            hold: 0,
            rise: 3.1,
            share: 0.05,
            floor: Self::FLOOR,
        };
        keystroke.configure(false, 12.0, Self::DEFAULT_HOLD_MS, 0.6);
        keystroke
    }

    /// `depth_db` how far a click is pushed down, `hold_ms` how long the duck
    /// lasts, `sensitivity` how eager the detector is (0..1): higher catches
    /// more, lower only the sharpest and loudest bursts.
    pub(crate) fn configure(&mut self, enabled: bool, depth_db: f32, hold_ms: f32, sensitivity: f32) {
        self.enabled = enabled;
        self.depth = db_to_linear(-depth_db.clamp(0.0, 36.0));
        self.hold = ((hold_ms.clamp(0.0, 300.0) * 0.001 * NF_RATE as f32).round()) as u32;
        let sensitivity = sensitivity.clamp(0.0, 1.0);
        // +15.6 dB over the bed at the bottom of the scale, +1.6 dB at the top.
        self.rise = 6.0 - 4.8 * sensitivity;
        // A click has to be 11% of the level at the bottom of the scale, 1% at
        // the top.
        self.share = 0.11 - 0.10 * sensitivity;
    }

    pub(crate) fn reset(&mut self) {
        self.hp_in = [[0.0; 2]; 2];
        self.hp_out = [[0.0; 2]; 2];
        self.hf = 0.0;
        self.bed = 0.0;
        self.level = 0.0;
        self.duck = 1.0;
        self.remaining = 0;
    }

    pub(crate) fn apply(&mut self, buffer: &mut [f32], channels: usize) {
        if !self.enabled {
            return;
        }
        let channels = channels.clamp(1, 2);
        for frame in buffer.chunks_mut(channels) {
            // The loudest channel, so a click on one side of a stereo mic is
            // not averaged away.
            let mut high = 0.0f32;
            let mut magnitude = 0.0f32;
            for (index, sample) in frame.iter().enumerate() {
                let slot = index.min(1);
                let input = *sample;
                let mut stage_in = input;
                for pole in 0..2 {
                    let stage_out =
                        self.hp_a * (self.hp_out[pole][slot] + stage_in - self.hp_in[pole][slot]);
                    self.hp_in[pole][slot] = stage_in;
                    self.hp_out[pole][slot] = stage_out;
                    stage_in = stage_out;
                }
                let energy = stage_in.abs();
                if energy > high {
                    high = energy;
                }
                let level = input.abs();
                if level > magnitude {
                    magnitude = level;
                }
            }
            self.hf += (high - self.hf) * self.fast;
            self.bed += (high - self.bed) * self.bed_coefficient;
            self.level += (magnitude - self.level) * self.level_coefficient;
            if self.hf > self.floor
                && self.hf > self.bed * self.rise
                && self.hf > self.level * self.share
            {
                self.remaining = self.hold;
            }
            let target = if self.remaining > 0 { self.depth } else { 1.0 };
            // Ducking has to be fast (attack), coming back slow (release): the
            // click is gone before the ear can follow the change.
            let coefficient = if target < self.duck {
                self.attack
            } else {
                self.release
            };
            self.duck += (target - self.duck) * coefficient;
            if self.remaining > 0 {
                self.remaining -= 1;
            }
            for sample in frame.iter_mut() {
                *sample *= self.duck;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: usize = 480;

    fn rms(buffer: &[f32]) -> f32 {
        let sum: f32 = buffer.iter().map(|value| value * value).sum();
        (sum / buffer.len() as f32).sqrt()
    }

    /// Deterministic white noise, so the tests do not need a random crate.
    fn room(seed: &mut u32, amplitude: f32) -> Vec<f32> {
        (0..FRAME)
            .map(|_| {
                *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let unit = (*seed >> 8) as f32 / 8_388_608.0 - 1.0;
                unit * amplitude
            })
            .collect()
    }

    /// A full-scale alternating burst, as a keyboard click looks to a mic.
    fn click() -> Vec<f32> {
        (0..FRAME)
            .map(|index| {
                if index < 192 {
                    if index % 2 == 0 { 0.8 } else { -0.8 }
                } else {
                    0.0
                }
            })
            .collect()
    }

    /// A quieter, broadband click: 3 ms of noise, the way a real key sounds
    /// through a headset three feet away.
    fn soft_click(amplitude: f32) -> Vec<f32> {
        let mut seed = 0x1234_5678u32;
        (0..FRAME)
            .map(|index| {
                if index < 144 {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let unit = (seed >> 8) as f32 / 8_388_608.0 - 1.0;
                    unit * amplitude
                } else {
                    0.0
                }
            })
            .collect()
    }

    fn settled(sensitivity: f32) -> Keystroke {
        let mut filter = Keystroke::new();
        filter.configure(true, 12.0, 40.0, sensitivity);
        filter
    }

    /// One continuous signal cut into blocks: a live microphone never restarts
    /// the waveform at a block boundary, and a step there would look like a
    /// click to the detector.
    fn stream(frequency: f32, amplitude: f32, blocks: usize) -> Vec<Vec<f32>> {
        (0..blocks)
            .map(|block| {
                (0..FRAME)
                    .map(|index| {
                        let sample = (block * FRAME + index) as f32;
                        amplitude
                            * (2.0 * std::f32::consts::PI * frequency * sample / 48_000.0).sin()
                    })
                    .collect()
            })
            .collect()
    }

    /// Feeds every block but the last, which the caller measures.
    fn settle(filter: &mut Keystroke, mut blocks: Vec<Vec<f32>>) -> Vec<f32> {
        let last = blocks.pop().expect("at least one block");
        for mut block in blocks {
            filter.apply(&mut block, 1);
        }
        last
    }

    #[test]
    fn a_voice_is_left_alone() {
        let mut filter = settled(0.6);
        let mut wet = settle(&mut filter, stream(220.0, 0.2, 41));
        let dry = wet.clone();
        filter.apply(&mut wet, 1);
        assert!(
            (rms(&wet) - rms(&dry)).abs() < rms(&dry) * 0.01,
            "the voice was ducked: {} vs {}",
            rms(&wet),
            rms(&dry)
        );
    }

    #[test]
    fn a_click_is_ducked() {
        let mut filter = settled(0.6);
        let mut wet = click();
        let dry = wet.clone();
        filter.apply(&mut wet, 1);
        assert!(
            rms(&wet) < rms(&dry) * 0.6,
            "the click went through: {} vs {}",
            rms(&wet),
            rms(&dry)
        );
    }

    #[test]
    fn a_quiet_click_still_closes_the_duck() {
        // The room is already there and the click is only ~24 dB above it:
        // exactly the case the old detector missed.
        let mut filter = settled(0.6);
        let mut seed = 7u32;
        for _ in 0..30 {
            let mut room_only = room(&mut seed, 0.002);
            filter.apply(&mut room_only, 1);
        }
        let mut burst = soft_click(0.03);
        filter.apply(&mut burst, 1);
        // The duck holds for `hold_ms`: the block after the click keeps the
        // room down, which is the audible half of the effect.
        let mut after = room(&mut seed, 0.002);
        let dry = after.clone();
        filter.apply(&mut after, 1);
        assert!(
            rms(&after) < rms(&dry) * 0.6,
            "the tail was not ducked: {} vs {}",
            rms(&after),
            rms(&dry)
        );
    }

    #[test]
    fn a_settled_hiss_is_not_ducked() {
        // A sibilant is broadband too: the rise test is what tells it apart
        // from a click, once it has been going for a few blocks.
        let mut filter = settled(0.0);
        let mut wet = settle(&mut filter, stream(4_000.0, 0.2, 41));
        let dry = wet.clone();
        filter.apply(&mut wet, 1);
        assert!(
            rms(&wet) > rms(&dry) * 0.95,
            "a hiss was mistaken for a click: {} vs {}",
            rms(&wet),
            rms(&dry)
        );
    }

    #[test]
    fn a_higher_sensitivity_catches_more_than_a_lower_one() {
        // A loud room is what makes the two settings differ: the floor is the
        // same for both, only the rise over the bed changes.
        let mut seed = 7u32;
        let mut eager = settled(1.0);
        for _ in 0..30 {
            let mut room_only = room(&mut seed, 0.02);
            eager.apply(&mut room_only, 1);
        }
        let mut mild = soft_click(0.03);
        eager.apply(&mut mild, 1);
        // The click itself is already over when the detector fires: the duck
        // is audible on what follows, which is what the settings promise.
        let mut mild_tail = room(&mut seed, 0.02);
        eager.apply(&mut mild_tail, 1);

        let mut seed = 7u32;
        let mut strict = settled(0.0);
        for _ in 0..30 {
            let mut room_only = room(&mut seed, 0.02);
            strict.apply(&mut room_only, 1);
        }
        let mut harsh = soft_click(0.03);
        strict.apply(&mut harsh, 1);
        let mut harsh_tail = room(&mut seed, 0.02);
        strict.apply(&mut harsh_tail, 1);

        assert!(
            rms(&mild_tail) < rms(&harsh_tail) * 0.9,
            "the eager setting has to duck more: {} vs {}",
            rms(&mild_tail),
            rms(&harsh_tail)
        );
    }

    #[test]
    fn the_depth_moves_the_duck() {
        let mut shallow = Keystroke::new();
        shallow.configure(true, 3.0, 40.0, 0.6);
        let mut gentle = click();
        shallow.apply(&mut gentle, 1);

        let mut deep = Keystroke::new();
        deep.configure(true, 36.0, 40.0, 0.6);
        let mut hard = click();
        deep.apply(&mut hard, 1);

        assert!(rms(&gentle) > rms(&hard), "{} vs {}", rms(&gentle), rms(&hard));
    }

    #[test]
    fn silence_and_quiet_rooms_are_not_ducked() {
        let mut filter = settled(0.6);
        let mut quiet = vec![0.0f32; FRAME];
        let dry = quiet.clone();
        filter.apply(&mut quiet, 1);
        assert_eq!(quiet, dry);
    }

    #[test]
    fn disabled_is_a_no_op() {
        let mut filter = Keystroke::new();
        filter.configure(false, 12.0, 40.0, 0.6);
        let mut buffer: Vec<f32> = vec![0.8f32; FRAME];
        let dry = buffer.clone();
        filter.apply(&mut buffer, 1);
        assert_eq!(buffer, dry);
    }
}
