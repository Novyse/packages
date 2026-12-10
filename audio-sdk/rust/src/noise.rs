//! The `light` and `strong` node: RNNoise, one state per channel.
//!
//! RNNoise is mono, stereo is two independent states. The node only denoises;
//! the loudness stage ([`crate::gain`]) runs around it in the context.

use crate::FRAME;

/// One node per channel: RNNoise is mono, stereo is two independent states.
pub(crate) struct Node {
    pub(crate) channels: usize,
    denoisers: Vec<Box<nnnoiseless::DenoiseState<'static>>>,
    /// Interleaved, normalised range, at most one 10 ms block.
    pub(crate) dry: Vec<f32>,
    /// Mono scratch in the 16-bit range that `process_frame` expects, in and
    /// out. Separate buffers: the output of one channel never feeds the next.
    work_in: Vec<f32>,
    work_out: Vec<f32>,
}

impl Node {
    pub(crate) fn new(channels: usize) -> Self {
        let mut denoisers = Vec::with_capacity(channels);
        for _ in 0..channels {
            denoisers.push(nnnoiseless::DenoiseState::new());
        }
        Self {
            channels,
            denoisers,
            dry: vec![0.0; FRAME * channels],
            work_in: vec![0.0; FRAME],
            work_out: vec![0.0; FRAME],
        }
    }

    /// Denoises one 10 ms block, already deinterleaved into [`Node::dry`].
    ///
    /// The channel, `work_in`, `work_out` and the denoiser are separate fields,
    /// so the borrows stay disjoint.
    pub(crate) fn denoise(&mut self) {
        for channel in 0..self.channels {
            let start = channel * FRAME;
            let end = start + FRAME;
            for (index, sample) in self.dry[start..end].iter().enumerate() {
                self.work_in[index] = *sample * 32768.0;
            }
            self.denoisers[channel].process_frame(&mut self.work_out, &self.work_in);
            for (index, sample) in self.dry[start..end].iter_mut().enumerate() {
                *sample = clamp16(self.work_out[index]) / 32768.0;
            }
        }
    }
}

/// Clamps a 16-bit range sample before it is written to the normalised buffer.
fn clamp16(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(-32768.0, 32767.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_node_keeps_the_block_and_the_channel_count() {
        let mut node = Node::new(2);
        assert_eq!(node.dry.len(), FRAME * 2);
        for (index, sample) in node.dry.iter_mut().enumerate() {
            *sample = if index % 2 == 0 { 0.01 } else { -0.01 };
        }
        node.denoise();
        assert!(node.dry.iter().all(|value| value.is_finite()));
        assert!(node.dry.iter().all(|value| value.abs() <= 1.0));
    }
}
