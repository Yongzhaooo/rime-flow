//! One speech session at a time, driven by key events that Squirrel's Rime plugin forwards.
//!
//! The interaction is the Windows frontend's own: `session.rs` decides what keys and core
//! messages do, and `rime.rs` formats what Rime shows, so the three desktops behave alike.
//! Only the transport differs. Windows hooks the keyboard and hands Rime an encrypted file plus
//! F24; here Rime itself sees the trigger key and asks over a socket, so no key is synthesized
//! and the text stays in memory.
//!
//! Requests, one line each, fields separated by tabs:
//!   `key NAME 1|0`   a press (1) or release (0); NAME as in [`key`]
//!   `focus`          the input context went away: drop the session without committing
//! Answer: `pass\n` when the key is not the agent's, otherwise one view block in the format of
//! `rime::format`, which `lua/mixed_voice.lua` parses.
use crate::rime::{format, Op};
use crate::session::{Action, Key, Session, State, View};
use std::time::{Duration, Instant};

/// How long a release waits for the sentence. The core ends an utterance at most 500 ms after
/// release; recognition itself took 62 ms at P95 on an Apple M5.
const FINAL_WAIT: Duration = Duration::from_secs(3);
/// How long a press waits for the microphone to open, so that "正在听…" shows at once.
const OPEN_WAIT: Duration = Duration::from_millis(150);
/// Shown when the microphone is not open by then: on the first use macOS is still asking for
/// access. Rime redraws only on a key, so whatever the press shows stays until the release; an
/// empty view would look as if the key did nothing.
const OPENING: &str = "正在打开麦克风…";

/// The speech core process, or a scripted one in tests.
pub trait Core {
    /// Starts the core when it is not running. An error is shown to the user.
    fn ensure(&mut self) -> Result<(), String>;
    fn send(&mut self, line: &str);
    /// The next line from the core. `Some(None)` means it exited.
    fn recv(&mut self, timeout: Duration) -> Option<Option<String>>;
}

pub struct Agent<C: Core> {
    session: Session,
    core: C,
}

pub fn key(name: &str) -> Option<Key> {
    Some(match name {
        "Trigger" => Key::Trigger,
        "Escape" => Key::Escape,
        "Left" => Key::Left,
        "Right" => Key::Right,
        "Up" => Key::Up,
        "Down" => Key::Down,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "Backspace" => Key::Backspace,
        "Delete" => Key::Delete,
        "Space" => Key::Space,
        "Enter" => Key::Enter,
        "Modifier" => Key::Modifier,
        "Other" => Key::Other,
        _ => Key::Digit(
            name.strip_prefix("Digit")?
                .parse()
                .ok()
                .filter(|d: &u8| *d <= 9)?,
        ),
    })
}

impl<C: Core> Agent<C> {
    pub fn new(core: C) -> Self {
        Self {
            session: Session::default(),
            core,
        }
    }

    pub fn handle(&mut self, request: &str) -> String {
        self.drain();
        let mut fields = request.split('\t');
        match (fields.next(), fields.next(), fields.next()) {
            (Some("focus"), None, None) => {
                let mut actions = Vec::new();
                self.session.cancel(&mut actions);
                self.run(actions);
                format(self.session.id, Op::Clear, None, "")
            }
            (Some("key"), Some(name), Some(state @ ("0" | "1"))) => match key(name) {
                Some(key) => self.key(key, state == "1"),
                None => "pass\n".into(),
            },
            _ => "pass\n".into(),
        }
    }

    fn key(&mut self, key: Key, down: bool) -> String {
        let (keep, actions) = self.session.key(key, down);
        let mut commit = self.run(actions);
        if key == Key::Trigger {
            if down {
                self.wait(OPEN_WAIT, |s| {
                    s.state() != State::Recording || s.view().is_some()
                });
            } else {
                self.wait(FINAL_WAIT, |s| s.state() != State::Recognizing);
            }
            // The release of a key whose press was kept belongs to the agent as well.
            return self.show(None);
        }
        if !keep {
            return "pass\n".into();
        }
        self.show(commit.take())
    }

    fn show(&self, commit: Option<String>) -> String {
        let id = self.session.id;
        match (commit, self.session.view()) {
            (Some(text), _) => format(id, Op::Commit, None, &text),
            (None, Some(view)) => format(id, Op::Show, Some(&view), ""),
            (None, None) if self.session.state() == State::Recording => {
                let view = View {
                    aux: OPENING.into(),
                    ..View::default()
                };
                format(id, Op::Show, Some(&view), "")
            }
            (None, None) => format(id, Op::Clear, None, ""),
        }
    }

    /// Carries out the session's actions; returns the text to commit, if any.
    fn run(&mut self, actions: Vec<Action>) -> Option<String> {
        let mut commit = None;
        for action in actions {
            match action {
                Action::Listen => match self.core.ensure() {
                    Ok(()) => self.core.send(&format!("start\t{}", self.session.id)),
                    Err(reason) => {
                        let more = self.session.fail(format!("语音输入失败：{reason}"));
                        commit = commit.or(self.run(more));
                    }
                },
                Action::Send(verb, id, text) if text.is_empty() => {
                    self.core.send(&format!("{verb}\t{id}"));
                }
                Action::Send(verb, id, text) => self.core.send(&format!("{verb}\t{id}\t{text}")),
                Action::Commit(text) => commit = Some(text),
                // Rime draws on the answer; a failed save is in the core's diagnostics log.
                Action::Draw | Action::SaveError => {}
            }
        }
        commit
    }

    /// Takes what the core said while no key was pressed.
    fn drain(&mut self) {
        while let Some(line) = self.core.recv(Duration::ZERO) {
            self.message(line);
        }
    }

    fn wait(&mut self, limit: Duration, done: impl Fn(&Session) -> bool) {
        let end = Instant::now() + limit;
        while !done(&self.session) {
            let left = end.saturating_duration_since(Instant::now());
            match self.core.recv(left) {
                Some(line) => self.message(line),
                None => break,
            }
        }
    }

    fn message(&mut self, line: Option<String>) {
        let actions = match line {
            Some(line) => self.session.message(&line),
            None => self.session.core_exited(),
        };
        self.run(actions);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// Answers each `start` with a recording, and each `stop` with a sentence and its pieces.
    #[derive(Default)]
    struct Scripted {
        sent: Vec<String>,
        queued: VecDeque<String>,
        sentence: &'static str,
        pieces: &'static str,
        /// The microphone does not open, as while macOS asks for access.
        closed: bool,
    }

    impl Core for Scripted {
        fn ensure(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn send(&mut self, line: &str) {
            self.sent.push(line.into());
            let id = line.split('\t').nth(1).unwrap_or("0");
            if line.starts_with("start") && !self.closed {
                self.queued.push_back(format!("recording\t{id}\t"));
            } else if line.starts_with("stop") {
                self.queued
                    .push_back(format!("final\t{id}\t{}", self.sentence));
                self.queued
                    .push_back(format!("choices\t{id}\t{}", self.pieces));
            }
        }
        fn recv(&mut self, _timeout: Duration) -> Option<Option<String>> {
            self.queued.pop_front().map(Some)
        }
    }

    fn agent() -> Agent<Scripted> {
        Agent::new(Scripted {
            sentence: "帮我 check 一下",
            pieces: "帮我\t \tcheck\u{1f}Check\t \t一下",
            ..Scripted::default()
        })
    }

    #[test]
    fn hold_speak_release_confirm() {
        let mut a = agent();
        assert_eq!(
            a.handle("key\tTrigger\t1"),
            "rime-flow-voice 1\n1\nshow\n-1\n正在听…\nend\n"
        );
        assert_eq!(
            a.handle("key\tTrigger\t0"),
            "rime-flow-voice 1\n1\nshow\n0\n帮我 check 一下\n帮我 check 一下\nend\n"
        );
        assert_eq!(
            a.handle("key\tSpace\t1"),
            "rime-flow-voice 1\n1\ncommit\n-1\n帮我 check 一下\nend\n"
        );
        assert_eq!(
            a.core.sent,
            ["start\t1", "stop\t1", "accept\t1\t帮我 check 一下"]
        );
        assert_eq!(
            a.handle("key\tSpace\t1"),
            "pass\n",
            "no session: the key is the application's"
        );
    }

    #[test]
    fn arrows_pick_a_word_and_digits_replace_it() {
        let mut a = agent();
        a.handle("key\tTrigger\t1");
        a.handle("key\tTrigger\t0");
        assert_eq!(
            a.handle("key\tRight\t1"),
            "rime-flow-voice 1\n1\nshow\n0\n〔帮我〕 check 一下\n帮我\nend\n"
        );
        a.handle("key\tRight\t1");
        assert_eq!(
            a.handle("key\tDigit2\t1"),
            "rime-flow-voice 1\n1\nshow\n1\n帮我 〔Check〕 一下\ncheck\nCheck\nend\n"
        );
        assert_eq!(
            a.handle("key\tEnter\t1"),
            "rime-flow-voice 1\n1\ncommit\n-1\n帮我 Check 一下\nend\n"
        );
    }

    #[test]
    fn typing_on_or_losing_focus_drops_the_sentence() {
        let mut a = agent();
        a.handle("key\tTrigger\t1");
        a.handle("key\tTrigger\t0");
        assert_eq!(a.handle("key\tOther\t1"), "pass\n");
        assert_eq!(a.core.sent.last().unwrap(), "reject\t1");
        a.handle("key\tTrigger\t1");
        assert_eq!(
            a.handle("focus"),
            "rime-flow-voice 1\n2\nclear\n-1\n\nend\n"
        );
        assert_eq!(a.core.sent.last().unwrap(), "cancel\t2");
    }

    #[test]
    fn a_microphone_still_opening_is_said_so() {
        let mut a = agent();
        a.core.closed = true;
        assert_eq!(
            a.handle("key\tTrigger\t1"),
            "rime-flow-voice 1\n1\nshow\n-1\n正在打开麦克风…\nend\n"
        );
        a.core.queued.push_back("recording\t1\t".into());
        a.handle("key\tTrigger\t0");
        assert_eq!(a.core.sent, ["start\t1", "stop\t1"]);
    }

    #[test]
    fn unknown_requests_are_passed_on() {
        let mut a = agent();
        for request in ["", "key\tDigit10\t1", "key\tTrigger\tx", "hello"] {
            assert_eq!(a.handle(request), "pass\n");
        }
        assert!(a.core.sent.is_empty());
    }
}
