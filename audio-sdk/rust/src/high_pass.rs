//! High-pass against rumble, desk thumps and handling noise.
//!
//! Two cascaded sections at 90 Hz by default: under the voice, over the DC and
//! sub-bass a hand on the microphone or a desk produces. 24 dB per octave, which
//! is what makes the cutoff audible on a knock.

/// One biquad section, transposed direct form II.
#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Biquad {
    /// Passes the signal untouched.
    const BYPASS: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    /// RBJ cookbook high-pass; `q` is 0.707 for Butterworth, higher for a peak
    /// at the cutoff.
    fn high_pass(hz: f32, q: f32, rate: f32) -> Self {
        let hz = hz.clamp(20.0, rate * 0.25);
        let q = q.clamp(0.3, 3.0);
        let w = 2.0 * std::f32::consts::PI * hz / rate;
        let (sin, cos) = (w.sin(), w.cos());
        // alpha = sin(w) / (2 * Q).
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 + cos) * 0.5 / a0,
            b1: -(1.0 + cos) / a0,
            b2: (1.0 + cos) * 0.5 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    fn process(&self, state: &mut [f32; 2], input: f32) -> f32 {
        let output = self.b0 * input + state[0];
        state[0] = self.b1 * input - self.a1 * output + state[1];
        state[1] = self.b2 * input - self.a2 * output;
        output
    }
}

/// The stage: two cascaded sections, plus one state per section per channel.
pub(crate) struct HighPass {
    /// Cutoff the current coefficients were built for, 0 when bypassed.
    hz: f32,
    /// Resonance the current coefficients were built for.
    q: f32,
    /// Two in series: one biquad drops 12 dB per octave and leaves most of a
    /// desk thump under the voice.
    sections: [Biquad; 2],
    state: [[[f32; 2]; 2]; 2],
}

impl HighPass {
    pub(crate) fn new() -> Self {
        Self {
            hz: 0.0,
            q: 0.707,
            sections: [Biquad::BYPASS; 2],
            state: [[[0.0; 2]; 2]; 2],
        }
    }

    /// Rebuilds the section for [hz] and resonance [q]; `0` bypasses the stage.
    pub(crate) fn configure(&mut self, hz: f32, q: f32) {
        let q = q.clamp(0.3, 3.0);
        if hz == self.hz && q == self.q {
            return;
        }
        self.hz = hz;
        self.q = q;
        let section = if hz > 0.0 {
            Biquad::high_pass(hz, q, crate::NF_RATE as f32)
        } else {
            Biquad::BYPASS
        };
        self.sections = [section; 2];
        self.state = [[[0.0; 2]; 2]; 2];
    }

    pub(crate) fn active(&self) -> bool {
        self.hz > 0.0
    }

    pub(crate) fn reset(&mut self) {
        self.state = [[[0.0; 2]; 2]; 2];
    }

    pub(crate) fn process(&mut self, buffer: &mut [f32], channels: usize) {
        if !self.active() {
            return;
        }
        let channels = channels.clamp(1, 2);
        for frame in buffer.chunks_mut(channels) {
            for (index, sample) in frame.iter_mut().enumerate() {
                let slot = index.min(1);
                let mut value = *sample;
                for section in 0..2 {
                    value = self.sections[section].process(&mut self.state[section][slot], value);
                }
                *sample = value;
            }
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

    fn rms(buffer: &[f32]) -> f32 {
        let sum: f32 = buffer.iter().map(|value| value * value).sum();
        (sum / buffer.len() as f32).sqrt()
    }

    #[test]
    fn bypass_leaves_the_signal_untouched() {
        let mut filter = HighPass::new();
        filter.configure(0.0, 0.707);
        let mut buffer = tone(100.0, 0.25);
        let dry = buffer.clone();
        filter.process(&mut buffer, 1);
        assert_eq!(buffer, dry);
    }

    #[test]
    fn rumble_goes_and_the_voice_stays() {
        let mut low = HighPass::new();
        low.configure(200.0, 0.707);
        let mut rumble = tone(40.0, 0.5);
        for _ in 0..10 {
            low.process(&mut rumble, 1);
        }

        let mut high = HighPass::new();
        high.configure(200.0, 0.707);
        let mut voice = tone(1000.0, 0.5);
        for _ in 0..10 {
            high.process(&mut voice, 1);
        }

        assert!(
            rms(&rumble) < rms(&voice) * 0.1,
            "rumble {} vs voice {}",
            rms(&rumble),
            rms(&voice)
        );
    }

    #[test]
    fn the_slope_is_twice_a_single_section() {
        // Two sections, not one: a cutoff 40 dB above the tone has to take it
        // down far enough that an octave under the corner is really gone.
        let mut filter = HighPass::new();
        filter.configure(400.0, 0.707);
        let mut low = tone(50.0, 0.5);
        for _ in 0..10 {
            filter.process(&mut low, 1);
        }
        assert!(rms(&low) < 0.01, "{}", rms(&low));
    }

    #[test]
    fn each_channel_has_its_own_state() {
        let mut filter = HighPass::new();
        filter.configure(100.0, 0.707);
        // A left-only signal must not appear on the right channel.
        let mut buffer = vec![0.0f32; FRAME * 2];
        for index in 0..FRAME {
            buffer[index * 2] = 0.25;
        }
        for _ in 0..4 {
            filter.process(&mut buffer, 2);
        }
        let right: f32 = buffer
            .iter()
            .skip(1)
            .step_by(2)
            .fold(0.0, |acc, value| acc.max(value.abs()));
        assert!(right < 1e-6, "{right}");
    }
}
