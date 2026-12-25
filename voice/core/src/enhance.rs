//! RNNoise in front of the end-of-speech detector, the same on every platform. 16 kHz in and
//! out, any length, one block (10 ms) late; RNNoise runs at 48 kHz, so each block is resampled
//! up and back down.
//!
//! By default the cleaned audio only decides when speech has ended, and recognition hears the
//! microphone as it is. On 23 public sentences at a quiet talker's level (-34 dBFS), each mixed
//! three times with steady hum or nearby talkers at 10 and 5 dB SNR (eval/voice_noise.py),
//! feeding the recognizer cleaned audio helped in three conditions but raised the character
//! error rate in 5 dB hum from 9.6% to 14.2%. In front of the detector it ends sentences sooner
//! in noise: 500 ms after release in hum became 20 ms. A gain toward a normal level changed
//! nothing for this model and is not kept. It costs 0.4% of one Apple M5 core.
use nnnoiseless::DenoiseState;
use std::borrow::Cow;
use std::collections::VecDeque;

/// 10 ms at 16 kHz.
pub const BLOCK: usize = 160;
const UP: usize = 3;
/// Low-pass at 7.2 kHz for both resampling directions, 16 taps per phase.
const TAPS: usize = 48;

/// What the cleaned audio is used for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    /// Only the end-of-speech detector hears it.
    Tail,
    /// Recognition hears it too.
    Denoise,
}

impl Mode {
    pub const DEFAULT: Mode = Mode::Tail;

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "off" => Self::Off,
            "tail" => Self::Tail,
            "denoise" => Self::Denoise,
            _ => return None,
        })
    }
}

pub struct Denoiser {
    taps: [f32; TAPS],
    state: Box<DenoiseState<'static>>,
    /// The last input samples, for the up-sampling filter.
    low: [f32; TAPS / UP],
    /// The last denoised 48 kHz samples, for the down-sampling filter.
    high: [f32; TAPS],
    /// Samples short of a block, and cleaned ones not yet handed back: one block in all.
    input: Vec<f32>,
    output: VecDeque<f32>,
}

impl Default for Denoiser {
    fn default() -> Self {
        let mut taps = [0.0; TAPS];
        let cutoff = 7200.0 / 48_000.0;
        let middle = (TAPS - 1) as f32 / 2.0;
        for (i, tap) in taps.iter_mut().enumerate() {
            let x = i as f32 - middle;
            let sinc = if x == 0.0 {
                2.0 * cutoff
            } else {
                (2.0 * std::f32::consts::PI * cutoff * x).sin() / (std::f32::consts::PI * x)
            };
            let hann =
                0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (TAPS - 1) as f32).cos();
            *tap = sinc * hann;
        }
        let sum: f32 = taps.iter().sum();
        taps.iter_mut().for_each(|t| *t /= sum);
        Self {
            taps,
            state: DenoiseState::new(),
            low: [0.0; TAPS / UP],
            high: [0.0; TAPS],
            input: Vec::with_capacity(BLOCK),
            output: std::iter::repeat_n(0.0, BLOCK).collect(),
        }
    }
}

impl Denoiser {
    /// Cleans `samples` in place, handing back what came in one block earlier.
    pub fn process(&mut self, samples: &mut [f32]) {
        self.input.extend_from_slice(samples);
        let mut start = 0;
        while self.input.len() - start >= BLOCK {
            let mut block = [0.0; BLOCK];
            block.copy_from_slice(&self.input[start..start + BLOCK]);
            start += BLOCK;
            self.block(&mut block);
            self.output.extend(block);
        }
        self.input.drain(..start);
        // There is always enough: output and input together hold one block before the call.
        for sample in samples.iter_mut() {
            *sample = self.output.pop_front().unwrap_or(0.0);
        }
    }

    fn block(&mut self, block: &mut [f32; BLOCK]) {
        let mut wide = [0.0f32; BLOCK * UP];
        for (n, &x) in block.iter().enumerate() {
            self.low.rotate_right(1);
            self.low[0] = x;
            for phase in 0..UP {
                let y: f32 = (0..TAPS / UP)
                    .map(|m| self.taps[m * UP + phase] * self.low[m])
                    .sum();
                // RNNoise works on 16-bit sample values.
                wide[n * UP + phase] = y * UP as f32 * 32768.0;
            }
        }
        let mut clean = [0.0f32; BLOCK * UP];
        self.state.process_frame(&mut clean, &wide);
        for (n, out) in block.iter_mut().enumerate() {
            for &x in &clean[n * UP..n * UP + UP] {
                self.high.rotate_right(1);
                self.high[0] = x / 32768.0;
            }
            *out = self.taps.iter().zip(&self.high).map(|(t, h)| t * h).sum();
        }
    }
}

/// Audio for recognition and for the end-of-speech detector, as the mode says.
pub struct Split {
    mode: Mode,
    denoiser: Option<Denoiser>,
}

impl Split {
    pub fn new(mode: Mode) -> Self {
        Self {
            mode,
            denoiser: (mode != Mode::Off).then(Denoiser::default),
        }
    }

    /// Returns (for recognition, for the detector). Without cleaning both are the input.
    pub fn split<'a>(&mut self, samples: &'a [f32]) -> (Cow<'a, [f32]>, Cow<'a, [f32]>) {
        let Some(denoiser) = self.denoiser.as_mut() else {
            return (Cow::Borrowed(samples), Cow::Borrowed(samples));
        };
        let mut clean = samples.to_vec();
        denoiser.process(&mut clean);
        match self.mode {
            Mode::Denoise => (Cow::Owned(clean.clone()), Cow::Owned(clean)),
            _ => (Cow::Borrowed(samples), Cow::Owned(clean)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f32, amplitude: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| amplitude * (2.0 * std::f32::consts::PI * freq * i as f32 / 16_000.0).sin())
            .collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// `cargo test --release cost -- --ignored --nocapture`: CPU per second of audio.
    #[test]
    #[ignore]
    fn cost() {
        let mut x = tone(300.0, 0.05, 16_000 * 60);
        let clock = std::time::Instant::now();
        Denoiser::default().process(&mut x);
        let ms = clock.elapsed().as_secs_f64() * 1000.0 / 60.0;
        println!(
            "denoise: {ms:.2} ms per second of audio ({:.2}% of one core)",
            ms / 10.0
        );
    }

    #[test]
    fn recognition_hears_the_microphone_unless_asked() {
        let x = tone(440.0, 0.05, BLOCK * 10);
        for mode in [Mode::Off, Mode::Tail] {
            let (heard, _) = Split::new(mode).split(&x);
            assert_eq!(heard.as_ref(), x.as_slice());
        }
        let (heard, detector) = Split::new(Mode::Denoise).split(&x);
        assert_eq!(heard, detector);
        assert_ne!(heard.as_ref(), x.as_slice());
    }

    #[test]
    fn any_length_comes_back_one_block_late() {
        let x = tone(500.0, 0.1, BLOCK * 40);
        let mut whole = x.clone();
        Denoiser::default().process(&mut whole);
        let mut pieces = x.clone();
        let mut d = Denoiser::default();
        for chunk in pieces.chunks_mut(97) {
            d.process(chunk);
        }
        assert_eq!(whole, pieces);
        assert!(whole[..BLOCK].iter().all(|v| *v == 0.0));
    }

    #[test]
    fn steady_noise_is_pushed_down() {
        // White noise at -30 dBFS: RNNoise should take most of it away once it has adapted.
        let mut seed = 1u32;
        let mut x: Vec<f32> = (0..BLOCK * 300)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((seed >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0) * 0.055
            })
            .collect();
        let before = rms(&x[BLOCK * 200..]);
        Denoiser::default().process(&mut x);
        assert!(rms(&x[BLOCK * 200..]) < before * 0.3);
    }
}
