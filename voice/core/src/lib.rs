//! UI- and audio-device-free streaming voice API.
//! Frontends own microphone capture and feed normalized 16 kHz mono samples.
mod asr;
mod bpe;
pub mod clean;
pub mod enhance;
pub mod names;
mod revise;
mod tail;
mod terms;

pub use asr::{Asr, Options, Utterance};
pub use revise::{all_words, Lexicon, Piece};
pub use tail::{Tail, FRAME};

/// One deterministic push-to-talk session. Audio is accepted while recording; after release,
/// callers must continue feeding frames through [`Session::poll_tail`] until it reports done.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Lifecycle {
    Recording,
    Released,
    Cancelled,
}

impl Lifecycle {
    fn release(&mut self) -> Result<(), &'static str> {
        if *self != Self::Recording {
            return Err("session is not recording");
        }
        *self = Self::Released;
        Ok(())
    }
    fn cancel(&mut self) {
        *self = Self::Cancelled;
    }
}

pub struct Session<'a> {
    utterance: Utterance<'a>,
    tail: Tail,
    lifecycle: Lifecycle,
    split: enhance::Split,
}

impl<'a> Session<'a> {
    pub fn start(asr: &'a Asr) -> Self {
        Self {
            utterance: asr.start(),
            tail: Tail::default(),
            lifecycle: Lifecycle::Recording,
            split: enhance::Split::new(enhance::Mode::DEFAULT),
        }
    }

    pub fn accept(&mut self, samples: &[f32]) -> Result<Option<String>, &'static str> {
        if self.lifecycle != Lifecycle::Recording {
            return Err("session is not recording");
        }
        if samples.is_empty() {
            return Ok(None);
        }
        let (heard, detector) = self.split.split(samples);
        self.tail.push(&detector);
        self.utterance.accept(&heard);
        Ok(Some(self.utterance.text()))
    }

    pub fn release(&mut self) -> Result<(), &'static str> {
        self.lifecycle.release()
    }

    /// Feed a post-release frame and report whether the tail is complete.
    pub fn poll_tail(&mut self, samples: &[f32]) -> Result<bool, &'static str> {
        if self.lifecycle != Lifecycle::Released {
            return Err("session has not been released");
        }
        if !samples.is_empty() {
            let (heard, detector) = self.split.split(samples);
            self.tail.push(&detector);
            self.utterance.accept(&heard);
        }
        Ok(self.tail.finished())
    }

    pub fn cancel(&mut self) {
        self.lifecycle.cancel();
    }

    pub fn finish(self) -> Result<String, &'static str> {
        if self.lifecycle != Lifecycle::Released {
            return Err("session has not been released");
        }
        self.utterance.finish(|| false).ok_or("session cancelled")
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::Lifecycle;

    #[test]
    fn rejects_second_release() {
        let mut state = Lifecycle::Released;
        assert_eq!(state.release(), Err("session is not recording"));
    }

    #[test]
    fn accepts_release_and_cancel() {
        let mut state = Lifecycle::Recording;
        state.release().unwrap();
        assert_eq!(state, Lifecycle::Released);
        state.cancel();
        assert_eq!(state, Lifecycle::Cancelled);
    }
}
