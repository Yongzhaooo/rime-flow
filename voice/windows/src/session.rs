//! What keys and core messages do to one speech session. Mirrors the Fcitx5 frontend
//! (`voice/fcitx5/rimeflowvoice.cpp`) and makes no Windows calls, so it is tested anywhere.
//!
//! A session belongs to the input box it started in. Hold the key and speak, let go, and the
//! sentence becomes a candidate. Only confirming it puts text into the application.

/// Above this original length, only English spans can be edited.
const ALL_WORDS_LIMIT: usize = 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Idle,
    Recording,
    Recognizing,
    Confirming,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Trigger,
    Escape,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    Space,
    Enter,
    Digit(u8),
    Modifier,
    Other,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Action {
    /// Check the focused box and, if it may be recorded, start the core and send `start`.
    Listen,
    /// A protocol line: verb, session id and optional text.
    Send(&'static str, u64, String),
    Commit(String),
    SaveError,
    Draw,
}

struct Piece {
    /// What was recognized, then replacements.
    options: Vec<String>,
    /// `None` when the word was dropped.
    chosen: Option<usize>,
}

impl Piece {
    fn text(&self) -> &str {
        self.chosen.map_or("", |i| &self.options[i])
    }
    /// Spaces and punctuation are passed over.
    fn word(&self, all_words: bool) -> bool {
        if !all_words {
            return self.options[0].bytes().any(|b| b.is_ascii_alphabetic());
        }
        self.options.len() > 1
            || self.options[0]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric)
    }
}

/// Like Fcitx5's InputPanel: one auxiliary line and, only after final, a candidate list.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct View {
    pub aux: String,
    pub candidates: Vec<String>,
    pub cursor: Option<usize>,
}

#[derive(Default)]
pub struct Session {
    state: Option<State>,
    pieces: Vec<Piece>,
    all_words: Option<bool>,
    pending_arrow: Option<Key>,
    /// `None` while the whole sentence is selected.
    focus: Option<usize>,
    /// Tells this session's answers from those of an earlier one.
    pub id: u64,
    status: String,
}

impl Session {
    pub fn state(&self) -> State {
        self.state.unwrap_or(State::Idle)
    }

    /// Returns whether to keep a press, and what to do. The hook pairs releases with
    /// the presses it actually kept, independently of the current session.
    pub fn key(&mut self, key: Key, down: bool) -> (bool, Vec<Action>) {
        let mut actions = Vec::new();
        if key == Key::Trigger {
            if !down {
                if self.state() == State::Recording {
                    actions.push(self.send("stop"));
                    self.state = Some(State::Recognizing);
                }
            } else if self.state() != State::Recording {
                // Key repeat while held changes nothing.
                self.cancel(&mut actions);
                self.state = Some(State::Recording);
                self.id += 1;
                actions.push(Action::Listen);
            }
            return (down, actions);
        }
        if !down || self.state() == State::Idle || key == Key::Modifier {
            return (false, actions);
        }
        if key == Key::Escape {
            if self.focus.is_some() {
                // First back to what was recognized, then out.
                self.pieces.iter_mut().for_each(|p| p.chosen = Some(0));
                self.focus = None;
                actions.push(Action::Draw);
            } else {
                self.cancel(&mut actions);
            }
            return (true, actions);
        }
        let confirming = self.state() == State::Confirming;
        if confirming && matches!(key, Key::Left | Key::Right) {
            if self.pieces.is_empty() {
                self.pending_arrow = Some(key);
            } else if self.navigate(key) {
                actions.push(Action::Draw);
            }
            return (true, actions);
        }
        if confirming && self.revise(key) {
            actions.push(Action::Draw);
            return (true, actions);
        }
        if confirming && matches!(key, Key::Space | Key::Enter | Key::Digit(1)) {
            let text = self.sentence(false);
            actions.push(Action::Send("accept", self.id, text.clone()));
            self.clear();
            actions.extend([Action::Commit(text), Action::Draw]);
            return (true, actions);
        }
        if confirming && self.all_words == Some(false) && harmless(key) {
            return (true, actions); // keep the long candidate on screen
        }
        self.cancel(&mut actions); // the user went on typing; the key still does its normal work
        (false, actions)
    }

    fn navigate(&mut self, key: Key) -> bool {
        let size = self.pieces.len() as isize;
        let step = if key == Key::Left { -1 } else { 1 };
        let mut next = match self.focus {
            None if key == Key::Left => size - 1,
            None => 0,
            Some(at) => at as isize + step,
        };
        while next >= 0 && next < size {
            if self.pieces[next as usize].word(self.all_words == Some(true)) {
                self.focus = Some(next as usize);
                return true;
            }
            next += step;
        }
        false
    }

    fn revise(&mut self, key: Key) -> bool {
        let Some(at) = self.focus else { return false };
        let piece = &mut self.pieces[at];
        let last = piece.options.len() - 1;
        piece.chosen = match key {
            Key::Up => Some(piece.chosen.unwrap_or(0).saturating_sub(1)),
            Key::Down => Some(piece.chosen.map_or(0, |c| (c + 1).min(last))),
            Key::Backspace if piece.chosen.is_none() => Some(0),
            Key::Backspace => None,
            Key::Digit(d) if d >= 1 => {
                if usize::from(d) <= last + 1 {
                    Some(usize::from(d) - 1)
                } else {
                    piece.chosen
                }
            }
            _ => return false,
        };
        true
    }

    /// Ends the session without putting any text into the application.
    pub fn cancel(&mut self, actions: &mut Vec<Action>) {
        match self.state() {
            State::Idle => return,
            State::Recording | State::Recognizing => actions.push(self.send("cancel")),
            State::Confirming => actions.push(self.send("reject")),
            State::Failed => {}
        }
        self.clear();
        actions.push(Action::Draw);
    }

    pub fn clear(&mut self) {
        self.state = None;
        self.pieces.clear();
        self.all_words = None;
        self.pending_arrow = None;
        self.focus = None;
        self.status.clear();
    }

    /// The message stays until the next key press or focus change.
    pub fn fail(&mut self, reason: String) -> Vec<Action> {
        if self.state() == State::Idle {
            return Vec::new();
        }
        self.state = Some(State::Failed);
        self.status = reason;
        vec![Action::Draw]
    }

    pub fn core_exited(&mut self) -> Vec<Action> {
        match self.state() {
            State::Recording | State::Recognizing => {
                self.fail("语音核心已退出，再按一次会重新启动".into())
            }
            _ => Vec::new(),
        }
    }

    /// One line from the core: `KIND \t ID \t TEXT`.
    pub fn message(&mut self, line: &str) -> Vec<Action> {
        let mut fields = line.splitn(3, '\t');
        let (Some(kind), Some(id), text) =
            (fields.next(), fields.next(), fields.next().unwrap_or(""))
        else {
            return Vec::new();
        };
        // Saving can finish after acceptance, even during a new session.
        if kind == "save_error" {
            return vec![Action::SaveError];
        }
        let ours = id == self.id.to_string();
        if kind == "choices" {
            if self.state() == State::Confirming && ours && self.pieces.is_empty() {
                self.pieces = split(text);
                if self
                    .pending_arrow
                    .take()
                    .is_some_and(|key| self.navigate(key))
                {
                    return vec![Action::Draw];
                }
            }
            return Vec::new();
        }
        let waiting = matches!(self.state(), State::Recording | State::Recognizing);
        if !waiting || !(ours || id == "0") {
            return Vec::new();
        }
        match kind {
            // Only now is the microphone really open.
            "recording" => self.status = "正在听…".into(),
            "partial" => self.status = text.into(),
            "error" => return self.fail(format!("语音输入失败：{text}")),
            "editable" if ours && matches!(text, "0" | "1") => {
                self.all_words = Some(text == "1");
                return Vec::new();
            }
            "final" if text.is_empty() => {
                let mut actions = Vec::new();
                self.cancel(&mut actions);
                return actions;
            }
            "final" => {
                self.state = Some(State::Confirming);
                self.all_words
                    .get_or_insert_with(|| text.chars().nth(ALL_WORDS_LIMIT).is_none());
                self.status = text.into(); // not a deletable word while waiting for choices
                self.focus = None;
            }
            _ => return Vec::new(),
        }
        vec![Action::Draw]
    }

    fn sentence(&self, mark: bool) -> String {
        if self.focus.is_none() {
            return self.status.clone();
        }
        let mut all = String::new();
        for (i, piece) in self.pieces.iter().enumerate() {
            let here = mark && self.focus == Some(i);
            if here {
                all.push('〔');
            }
            all.push_str(piece.text());
            if here {
                all.push('〕');
            }
        }
        all
    }

    /// Either the whole sentence as the only candidate, or the sentence with the current word
    /// marked above that word's replacements. Nothing before the microphone is open.
    pub fn view(&self) -> Option<View> {
        match self.state() {
            State::Idle => None,
            State::Recording | State::Recognizing | State::Failed => (!self.status.is_empty())
                .then(|| View {
                    aux: self.status.clone(),
                    ..View::default()
                }),
            State::Confirming => Some(match self.focus {
                None => View {
                    candidates: vec![self.sentence(false)],
                    cursor: Some(0),
                    ..View::default()
                },
                Some(at) => View {
                    aux: self.sentence(true),
                    candidates: self.pieces[at].options.clone(),
                    cursor: self.pieces[at].chosen,
                },
            }),
        }
    }

    fn send(&self, verb: &'static str) -> Action {
        Action::Send(verb, self.id, String::new())
    }
}

/// Navigation and editing keys that must not dismiss a long candidate.
fn harmless(key: Key) -> bool {
    matches!(
        key,
        Key::Up
            | Key::Down
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
            | Key::Backspace
            | Key::Delete
            | Key::Digit(1..=9)
    )
}

/// `choices` fields: pieces separated by tabs, each followed by its replacements after U+001F.
fn split(fields: &str) -> Vec<Piece> {
    fields
        .split('\t')
        .map(|field| Piece {
            options: field.split('\u{1f}').map(str::to_owned).collect(),
            chosen: Some(0),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn confirming(final_text: &str, choices: &str) -> Session {
        let mut s = Session::default();
        s.key(Key::Trigger, true);
        s.key(Key::Trigger, false);
        s.message(&format!("final\t1\t{final_text}"));
        s.message(&format!("choices\t1\t{choices}"));
        s
    }

    #[test]
    fn speech_has_one_preview_and_only_a_final_can_be_accepted() {
        let mut s = Session::default();
        s.key(Key::Trigger, true);
        assert!(s.view().is_none());
        for (msg, expected) in [
            ("recording\t1\t", "正在听…"),
            ("partial\t1\t开", "开"),
            ("partial\t1\t开放", "开放"),
        ] {
            s.message(msg);
            assert_eq!(
                s.view(),
                Some(View {
                    aux: expected.into(),
                    ..View::default()
                })
            );
        }
        s.key(Key::Trigger, false);
        assert_eq!(s.view().unwrap().aux, "开放");
        let (kept, actions) = s.key(Key::Space, true);
        assert!(!kept);
        assert_eq!(
            actions,
            [Action::Send("cancel", 1, String::new()), Action::Draw]
        );
        assert!(s.message("final\t1\t开放时间").is_empty());
        assert!(s.view().is_none());
    }

    #[test]
    fn save_failure_does_not_replace_candidates_or_capture_typing() {
        let mut session = confirming("hello", "hello");
        assert_eq!(
            session.message("save_error\t1\tprivate"),
            [Action::SaveError]
        );
        assert_eq!(session.view().unwrap().candidates, ["hello"]);
        session.key(Key::Space, true);
        assert_eq!(
            session.message("save_error\t1\tprivate"),
            [Action::SaveError]
        );
        assert_eq!(session.key(Key::Other, true), (false, vec![]));
    }

    #[test]
    fn unmatched_trigger_release_passes_through() {
        let mut s = Session::default();
        assert_eq!(s.key(Key::Trigger, false), (false, vec![]));
        s.key(Key::Trigger, true);
        s.key(Key::Escape, true);
        assert_eq!(s.key(Key::Trigger, false), (false, vec![]));
        assert_eq!(s.state(), State::Idle);
    }

    #[test]
    fn hold_release_confirm_commits_once() {
        let mut s = Session::default();
        assert_eq!(s.key(Key::Trigger, true), (true, vec![Action::Listen]));
        assert_eq!(s.key(Key::Trigger, true), (true, vec![])); // repeat
        assert_eq!(
            s.key(Key::Trigger, false),
            (false, vec![Action::Send("stop", 1, String::new())])
        );
        assert_eq!(s.message("recording\t1\t"), vec![Action::Draw]);
        assert_eq!(s.message("partial\t1\t帮我"), vec![Action::Draw]);
        let view = s.view().unwrap();
        assert_eq!(view.aux, "帮我");
        assert!(view.candidates.is_empty());
        assert_eq!(s.message("final\t1\t帮我 check 一下"), vec![Action::Draw]);
        assert_eq!(s.view().unwrap().aux, "");
        let (kept, actions) = s.key(Key::Space, true);
        assert!(kept);
        assert!(actions.contains(&Action::Commit("帮我 check 一下".into())));
        assert_eq!(s.state(), State::Idle);
    }

    #[test]
    fn late_answers_of_an_old_session_are_ignored() {
        let mut s = Session::default();
        s.key(Key::Trigger, true);
        s.key(Key::Trigger, false);
        s.key(Key::Trigger, true); // second session, id 2
        assert!(s.message("final\t1\told").is_empty());
        assert_eq!(s.state(), State::Recording);
    }

    #[test]
    fn typing_cancels_and_lets_the_key_through() {
        let mut s = confirming("你好", "你好\u{1f}拟好");
        let (kept, actions) = s.key(Key::Other, true);
        assert!(!kept);
        assert_eq!(actions[0], Action::Send("reject", 1, String::new()));
        assert_eq!(s.state(), State::Idle);
    }

    #[test]
    fn words_are_revised_and_escape_restores() {
        let mut s = confirming("用 python 写", "用\t \tpython\u{1f}Python\t \t写\u{1f}些");
        s.key(Key::Left, true); // last word
        s.key(Key::Down, true);
        assert_eq!(s.view().unwrap().aux, "用 python 〔些〕");
        s.key(Key::Left, true); // skips the space
        s.key(Key::Digit(2), true);
        s.key(Key::Backspace, true); // drop it
        assert_eq!(s.sentence(false), "用  些");
        s.key(Key::Backspace, true); // restore the first option
        assert_eq!(s.sentence(false), "用 python 些");
        s.key(Key::Escape, true);
        assert_eq!(
            s.view().unwrap().candidates,
            vec!["用 python 写".to_string()]
        );
        assert_eq!(s.state(), State::Confirming);
        s.key(Key::Escape, true);
        assert_eq!(s.state(), State::Idle);
    }

    #[test]
    fn fcitx_panel_sequence_at_the_editing_limit() {
        let tail = format!("{}𠀀", "中".repeat(15));
        let text = format!("开放时间{tail}");
        let choices = format!("开放\u{1f}开饭\t时间\u{1f}事件\t{tail}");
        let mut s = confirming(&text, &choices);
        for row in include_str!("../../tests/panel.txt").lines() {
            let mut fields = row.split_whitespace();
            let key = match fields.next().unwrap() {
                "right" => Key::Right,
                "left" => Key::Left,
                "up" => Key::Up,
                "down" => Key::Down,
                "one" => Key::Digit(1),
                "two" => Key::Digit(2),
                "backspace" => Key::Backspace,
                name => panic!("missing key {name}"),
            };
            assert_eq!(s.key(key, true), (true, vec![Action::Draw]), "{row}");
            let view = s.view().unwrap();
            assert_eq!(view.aux, format!("{}{tail}", fields.next().unwrap()));
            assert_eq!(view.candidates, fields.collect::<Vec<_>>(), "{row}");
        }
        s.key(Key::Escape, true);
        assert_eq!(s.view().unwrap().candidates, std::slice::from_ref(&text));
        assert!(s.key(Key::Digit(1), true).1.contains(&Action::Commit(text)));
    }

    #[test]
    fn cleanup_across_the_limit_does_not_change_editability() {
        let mut s = Session::default();
        for (id, editable, text) in [(1, "0", "清洗后的短句"), (2, "1", "a long normalized name")]
        {
            s.key(Key::Trigger, true);
            s.key(Key::Trigger, false);
            s.message(&format!("editable\t{id}\t{editable}"));
            s.message(&format!("final\t{id}\t{text}"));
            s.message(&format!("choices\t{id}\t{text}"));
            let (taken, actions) = s.key(Key::Right, true);
            assert!(taken);
            assert_eq!(actions.contains(&Action::Draw), editable == "1");
            s.clear();
        }
    }

    #[test]
    fn long_sentences_jump_to_english_and_keep_the_rest_intact() {
        let text = "先检查 2026 年的 comit，再看看这个 .NET 项目。";
        let choices =
            "先检查\t 2026 年的 \tcomit\u{1f}commit\t，再看看这个 \t.NET\u{1f}NET\t 项目。";
        let mut s = confirming(text, choices);
        s.key(Key::Right, true);
        assert_eq!(s.view().unwrap().candidates, ["comit", "commit"]);
        s.key(Key::Digit(2), true);
        s.key(Key::Right, true);
        assert_eq!(
            s.view().unwrap().aux,
            "先检查 2026 年的 commit，再看看这个 〔.NET〕 项目。"
        );
        s.key(Key::Backspace, true);
        assert_eq!(s.view().unwrap().cursor, None);
        s.key(Key::Backspace, true);
        s.key(Key::Escape, true);
        assert_eq!(s.view().unwrap().candidates, [text]);
        s.key(Key::Left, true);
        s.key(Key::Down, true);
        assert!(s
            .key(Key::Enter, true)
            .1
            .contains(&Action::Commit(text.replace(".NET", "NET"))));
    }

    #[test]
    fn early_navigation_waits_for_matching_pieces_and_never_deletes_the_sentence() {
        let mut s = Session::default();
        s.key(Key::Trigger, true);
        s.key(Key::Trigger, false);
        s.message("editable\t1\t0");
        s.message("final\t1\t试试 nite");
        s.key(Key::Left, true);
        s.key(Key::Backspace, true);
        s.message("choices\t2\twrong");
        assert_eq!(s.view().unwrap().candidates, ["试试 nite"]);
        assert_eq!(
            s.message("choices\t1\t试试 \tnite\u{1f}Knight"),
            [Action::Draw]
        );
        assert_eq!(s.view().unwrap().aux, "试试 〔nite〕");
        s.key(Key::Digit(2), true);
        s.key(Key::Escape, true);
        s.message("choices\t1\tlate");
        assert!(s
            .key(Key::Space, true)
            .1
            .contains(&Action::Commit("试试 nite".into())));
    }

    #[test]
    fn long_results_confirm_whole_and_ignore_navigation() {
        let long = "这是一句超过二十个字的很长很长的语音识别结果用来测试";
        let mut s = confirming(long, long);
        assert_eq!(s.key(Key::Left, true), (true, vec![]));
        assert_eq!(s.view().unwrap().candidates, vec![long.to_string()]);
        let (_, actions) = s.key(Key::Digit(1), true);
        assert!(actions.contains(&Action::Commit(long.into())));
    }

    #[test]
    fn empty_final_and_errors_end_the_session() {
        let mut s = Session::default();
        s.key(Key::Trigger, true);
        s.key(Key::Trigger, false);
        s.message("final\t1\t");
        assert_eq!(s.state(), State::Idle);
        s.key(Key::Trigger, true);
        s.message("partial\t2\t听到一半"); // what was heard goes with the error
        s.message("error\t0\tno microphone");
        assert_eq!(s.state(), State::Failed);
        assert_eq!(s.view().unwrap().aux, "语音输入失败：no microphone");
        assert!(s.view().unwrap().candidates.is_empty());
        let (kept, _) = s.key(Key::Other, true);
        assert!(!kept);
        assert_eq!(s.state(), State::Idle);
    }
}
