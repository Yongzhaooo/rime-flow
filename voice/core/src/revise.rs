//! Splits a recognized sentence into words and offers replacements that sound alike, so that one
//! wrong word does not cost the whole sentence.
//!
//! Chinese comes from the Rime dictionaries already on the machine, names from `terms.tsv`.
use crate::bpe::is_han;
use std::collections::HashMap;
use std::path::Path;

/// With the original in front this fills the number keys.
const CHOICES: usize = 8;
const LONGEST: usize = 4;
/// Rarer words of the big shared dictionaries only take up memory. Not higher: a misheard word is
/// often written as a rare one, and must be recognized as a word to be replaced.
const COMMON: u32 = 200;

/// A stretch of the sentence. All pieces joined give the sentence back.
#[derive(Debug, PartialEq)]
pub struct Piece {
    pub text: String,
    pub choices: Vec<String>,
}

impl Piece {
    pub fn to_field(&self) -> String {
        let all = std::iter::once(&self.text).chain(&self.choices);
        all.map(String::as_str).collect::<Vec<_>>().join("\u{1f}")
    }
}

struct Word {
    text: Box<str>,
    /// Toneless syllables.
    sound: Box<str>,
    weight: u32,
}

#[derive(Default)]
pub struct Lexicon {
    words: Vec<Word>,
    by_text: HashMap<Box<str>, u32>,
    /// Words whose vowels agree; the consonants are compared when asked.
    by_finals: HashMap<Box<str>, Vec<u32>>,
    english: HashMap<u8, Vec<(String, u32)>>,
}

impl Lexicon {
    /// `rime` is a Rime user directory. Whatever is missing there is simply not offered.
    pub fn load(rime: &Path) -> Self {
        let mut lexicon = Self::default();
        for (directory, least) in [(rime.to_owned(), 0), (rime.join("dicts"), COMMON)] {
            let mut files: Vec<_> = std::fs::read_dir(directory)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.to_string_lossy().ends_with(".dict.yaml"))
                .collect();
            files.sort();
            for text in files.iter().filter_map(|f| std::fs::read_to_string(f).ok()) {
                lexicon.add(&text, least);
            }
        }
        let english = std::fs::read_to_string(rime.join("mixed-input/english.tsv"));
        for line in english.unwrap_or_default().lines() {
            let Some((word, count)) = line.split_once('\t') else {
                continue;
            };
            if let (Some(first), Ok(count)) = (word.as_bytes().first(), count.parse()) {
                lexicon
                    .english
                    .entry(first.to_ascii_lowercase())
                    .or_default()
                    .push((word.to_owned(), count));
            }
        }
        lexicon
    }

    fn add(&mut self, dictionary: &str, least: u32) {
        let body = dictionary.split_once("\n...").map_or("", |(_, body)| body);
        for line in body.lines() {
            let mut fields = line.split('\t');
            let (Some(text), Some(code)) = (fields.next(), fields.next()) else {
                continue;
            };
            let weight = fields
                .next()
                .and_then(|w| w.trim().parse().ok())
                .unwrap_or(0);
            let length = text.chars().count();
            if weight < least
                || length > LONGEST
                || !text.chars().all(is_han)
                || code.split(' ').count() != length
            {
                continue;
            }
            let sound = code.chars().map(toneless).collect::<String>();
            let index = self.words.len() as u32;
            let finals = finals(&sound);
            self.by_finals.entry(finals.into()).or_default().push(index);
            let best = self.by_text.entry(text.into()).or_insert(index);
            if self
                .words
                .get(*best as usize)
                .is_some_and(|w| w.weight < weight)
            {
                *best = index;
            }
            self.words.push(Word {
                text: text.into(),
                sound: sound.into(),
                weight,
            });
        }
    }

    pub fn pieces(&self, sentence: &str, terms: &[String]) -> Vec<Piece> {
        self.segment(sentence, terms, false)
    }

    /// Long dictation still commits as a whole. Only prepare menus for its English spans.
    pub fn english_pieces(&self, sentence: &str, terms: &[String]) -> Vec<Piece> {
        if !sentence.bytes().any(|b| b.is_ascii_alphabetic()) {
            return Vec::new();
        }
        self.segment(sentence, terms, true)
    }

    fn segment(&self, sentence: &str, terms: &[String], english_only: bool) -> Vec<Piece> {
        let mut out = Vec::new();
        let mut rest = sentence;
        while let Some(first) = rest.chars().next() {
            let kind = kind(first);
            let end = rest.find(|c| self::kind(c) != kind).unwrap_or(rest.len());
            let (run, after) = rest.split_at(end);
            rest = after;
            if kind == Kind::Han && !english_only {
                self.split(run, LONGEST, &mut out);
            } else {
                // A sentence-final period belongs to the sentence, not to the replacement.
                let word = if english_only && kind == Kind::Latin {
                    run.trim_end_matches('.')
                } else {
                    run
                };
                for part in [word, &run[word.len()..]] {
                    if !part.is_empty() {
                        out.push(Piece {
                            text: part.to_owned(),
                            choices: Vec::new(),
                        });
                    }
                }
            }
        }
        self.name(&mut out, terms, english_only);
        out
    }

    /// The most likely words of a Chinese stretch, each with its replacements. A long word that
    /// has none is split further, or a mistake inside it could not be corrected.
    fn split(&self, run: &str, longest: usize, out: &mut Vec<Piece>) {
        let chars: Vec<char> = run.chars().collect();
        let mut best = vec![(0.0f64, 0usize)];
        for end in 1..=chars.len() {
            let options = (end.saturating_sub(longest)..end).filter_map(|start| {
                let text: String = chars[start..end].iter().collect();
                let cost = match self.by_text.get(text.as_str()) {
                    Some(&i) => 18.0 - f64::from(self.words[i as usize].weight + 1).ln(),
                    None if end - start == 1 => 25.0,
                    None => return None,
                };
                Some((best[start].0 + cost, start))
            });
            best.push(options.min_by(|a, b| a.0.total_cmp(&b.0)).unwrap());
        }
        let (mut words, mut end) = (Vec::new(), chars.len());
        while end > 0 {
            let start = best[end].1;
            words.push(chars[start..end].iter().collect::<String>());
            end = start;
        }
        for text in words.into_iter().rev() {
            let (choices, length) = (self.alike(&text), text.chars().count());
            if choices.is_empty() && length > 2 {
                self.split(&text, length - 1, out);
            } else {
                out.push(Piece { text, choices });
            }
        }
    }

    fn alike(&self, text: &str) -> Vec<String> {
        let Some(&index) = self.by_text.get(text) else {
            return Vec::new();
        };
        let sound = &self.words[index as usize].sound;
        // One character has too many loose relatives to be worth showing.
        let loosest = if text.chars().count() > 1 { 2 } else { 1 };
        let mut found: Vec<_> = self.by_finals[finals(sound).as_str()]
            .iter()
            .map(|&i| &self.words[i as usize])
            .filter(|w| &*w.text != text)
            .map(|w| {
                (
                    distance(sound, &w.sound),
                    std::cmp::Reverse(w.weight),
                    &*w.text,
                )
            })
            .filter(|(distance, ..)| *distance <= loosest)
            .collect();
        found.sort_unstable();
        let mut choices: Vec<String> = Vec::new();
        for (.., text) in found {
            if choices.len() == CHOICES {
                break;
            }
            if !choices.iter().any(|c| c == text) {
                choices.push(text.to_owned());
            }
        }
        choices
    }

    /// Replacements for Latin words. Up to three in a row may really be one name, so those are
    /// joined into one piece: "Slade Spire" is offered "Slay the Spire".
    fn name(&self, pieces: &mut Vec<Piece>, terms: &[String], english_only: bool) {
        let latin = |p: &Piece| {
            p.text.starts_with(|c| kind(c) == Kind::Latin)
                && (!english_only || p.text.bytes().any(|b| b.is_ascii_alphabetic()))
        };
        let names: Vec<_> = terms
            .iter()
            .map(|t| (t, squeeze(t)))
            .filter(|(name, plain)| name_like_term(name, plain))
            .map(|(name, plain)| {
                let sound = if english_only {
                    english_sound(&plain)
                } else {
                    String::new()
                };
                (name, plain, sound)
            })
            .collect();
        let mut at = 0;
        while at < pieces.len() {
            if !latin(&pieces[at]) {
                at += 1;
                continue;
            }
            for words in (1..=3).rev() {
                let end = at + words * 2 - 1; // the pieces between are the spaces
                let span = pieces.get(at..end).unwrap_or_default();
                let whole = span.iter().enumerate();
                if span.is_empty()
                    || !whole
                        .into_iter()
                        .all(|(i, p)| if i % 2 == 0 { latin(p) } else { p.text == " " })
                {
                    continue;
                }
                let text: String = span.iter().map(|p| p.text.as_str()).collect();
                let heard = squeeze(&text);
                let limit = if words == 1 { 40 } else { 30 };
                let mut close = Vec::new();
                for (name, plain, _) in &names {
                    let len = heard.len().max(plain.len());
                    if **name != text && heard.len().abs_diff(plain.len()) * 100 / len <= limit {
                        let score = edits(&heard, plain) * 100 / len;
                        if score <= limit {
                            close.push((score, *name));
                        }
                    }
                }
                if close.is_empty() && words > 1 {
                    continue;
                }
                close.sort_unstable();
                let mut choices: Vec<String> = close
                    .into_iter()
                    .take(CHOICES)
                    .map(|(_, n)| n.clone())
                    .collect();
                if words == 1 && choices.len() < CHOICES {
                    // Sound alone must not join separate words or displace a close spelling.
                    let key = if english_only {
                        english_sound(&heard)
                    } else {
                        String::new()
                    };
                    let similar = names.iter().filter_map(|(name, _, sound)| {
                        (!key.is_empty() && *sound == key && **name != text).then_some(*name)
                    });
                    for word in similar.chain(self.spelled_like(&text)) {
                        if !choices.contains(word) {
                            choices.push(word.clone());
                            if choices.len() == CHOICES {
                                break;
                            }
                        }
                    }
                }
                pieces.splice(at..end, [Piece { text, choices }]);
                break;
            }
            at += 1;
        }
    }

    fn spelled_like(&self, word: &str) -> Vec<&String> {
        let heard = word.to_ascii_lowercase();
        let allowed = if heard.len() > 5 { 2 } else { 1 };
        if heard.len() < 3 {
            return Vec::new();
        }
        let Some(words) = self.english.get(&heard.as_bytes()[0]) else {
            return Vec::new();
        };
        let mut found: Vec<_> = words
            .iter()
            .filter(|(w, _)| w.len().abs_diff(heard.len()) <= allowed)
            .filter_map(|(w, count)| {
                let edits = edits(&heard, &w.to_ascii_lowercase());
                (1..=allowed)
                    .contains(&edits)
                    .then_some((edits, std::cmp::Reverse(*count), w))
            })
            .collect();
        found.sort_unstable();
        found.into_iter().take(CHOICES).map(|(.., w)| w).collect()
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    Han,
    Latin,
    Other,
}

fn kind(c: char) -> Kind {
    if is_han(c) {
        Kind::Han
    } else if c.is_ascii_alphanumeric() || matches!(c, '\'' | '-' | '+' | '.' | '/' | '_' | '#') {
        Kind::Latin
    } else {
        Kind::Other
    }
}

fn squeeze(text: &str) -> String {
    let letters = text.chars().filter(char::is_ascii_alphanumeric);
    letters.map(|c| c.to_ascii_lowercase()).collect()
}

fn name_like_term(name: &str, plain: &str) -> bool {
    plain.len() >= 3
        || (name
            .chars()
            .any(|c| matches!(c, '+' | '.' | '/' | '_' | '#'))
            && !plain.is_empty())
}

/// Conservative English spelling-to-sound folds for optional term suggestions only.
/// Keep vowels and require a complete key match. Skip short names and numbers.
fn english_sound(plain: &str) -> String {
    if plain.len() < 4 || !plain.bytes().all(|c| c.is_ascii_lowercase()) {
        return String::new();
    }
    let mut key = String::with_capacity(plain.len());
    let mut rest = if plain.starts_with("kn") || plain.starts_with("wr") {
        &plain[1..]
    } else {
        plain
    };
    while !rest.is_empty() {
        let (letter, n) = if rest.starts_with("igh") {
            ('i', 3)
        } else if rest.starts_with("ph") {
            ('f', 2)
        } else if rest.starts_with("ck") {
            ('k', 2)
        } else if rest.starts_with("sh") || rest.starts_with("ch") {
            ('x', 2)
        } else if rest == "e" && key.len() >= 3 {
            break;
        } else {
            let c = match rest.as_bytes()[0] {
                b'c' if rest[1..].starts_with(['e', 'i', 'y']) => 's',
                b'c' | b'q' => 'k',
                b'z' => 's',
                c => c as char,
            };
            (c, 1)
        };
        if !key.ends_with(letter) {
            key.push(letter);
        }
        rest = &rest[n..];
    }
    key
}

fn edits(a: &str, b: &str) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.bytes().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, y) in b.bytes().enumerate() {
            let next = (row[j] + 1)
                .min(row[j + 1] + 1)
                .min(corner + usize::from(x != y));
            corner = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[b.len()]
}

fn toneless(c: char) -> char {
    match c {
        'ā' | 'á' | 'ǎ' | 'à' => 'a',
        'ē' | 'é' | 'ě' | 'è' | 'ê' => 'e',
        'ī' | 'í' | 'ǐ' | 'ì' => 'i',
        'ō' | 'ó' | 'ǒ' | 'ò' => 'o',
        'ū' | 'ú' | 'ǔ' | 'ù' => 'u',
        'ü' | 'ǖ' | 'ǘ' | 'ǚ' | 'ǜ' => 'v',
        'ń' | 'ň' | 'ǹ' => 'n',
        other => other,
    }
}

/// Consonant and vowel of a syllable, with the pairs many speakers do not separate made equal:
/// zh/z, ch/c, sh/s, and -ng/-n.
fn parts(syllable: &str) -> (&str, &str) {
    let at = syllable.find(|c| "aeiouv".contains(c)).unwrap_or(0);
    let (initial, rest) = syllable.split_at(at);
    let initial = initial
        .strip_suffix('h')
        .filter(|i| !i.is_empty())
        .unwrap_or(initial);
    (initial, rest.strip_suffix('g').unwrap_or(rest))
}

fn finals(sound: &str) -> String {
    let each: Vec<_> = sound.split(' ').map(|s| parts(s).1).collect();
    each.join(" ")
}

/// For two sounds with equal finals: 0 the same, 1 the same to many ears, 2 one consonant
/// differs, more otherwise.
fn distance(a: &str, b: &str) -> usize {
    if a == b {
        return 0;
    }
    let pairs = a.split(' ').zip(b.split(' '));
    1 + pairs.filter(|(x, y)| parts(x).0 != parts(y).0).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lexicon() -> Lexicon {
        let mut lexicon = Lexicon::default();
        lexicon.add(
            "name: x\n...\n# note\n开放\tkāi fàng\t36634\n菜饭\tcài fàn\t261\n时间\tshí jiān\t90000\n\
             事件\tshì jiàn\t40000\n实践\tshí jiàn\t30000\n吧\tba\t900\n把\tbǎ\t800\n爸\tbà\t100\n怕\tpà\t700\n\
             根据\tgj\n放\tfàng\t5000\n早上好啊你\tzǎo shàng hǎo a nǐ\t9\n开放时间\tkāi fàng shí jiān\t99999\n",
            0,
        );
        lexicon.english.insert(
            b'c',
            vec![
                ("comet".into(), 5),
                ("commit".into(), 90),
                ("common".into(), 800),
            ],
        );
        lexicon
    }

    fn texts(pieces: &[Piece]) -> Vec<&str> {
        pieces.iter().map(|p| p.text.as_str()).collect()
    }

    #[test]
    fn splits_and_offers_what_sounds_alike() {
        let long = lexicon().pieces("开放时间", &[]);
        assert_eq!(
            texts(&long),
            ["开放", "时间"],
            "no replacement for the whole"
        );
        let pieces = lexicon().pieces("菜饭时间，龘吧", &[]);
        assert_eq!(texts(&pieces), ["菜饭", "时间", "，", "龘", "吧"]);
        assert_eq!(pieces[0].choices, ["开放"]);
        assert_eq!(pieces[1].choices, ["事件", "实践"]);
        assert!(pieces[2].choices.is_empty() && pieces[3].choices.is_empty());
        assert_eq!(
            pieces[4].choices,
            ["把", "爸"],
            "a lone character stays strict"
        );
    }

    #[test]
    fn joins_words_that_are_really_one_name() {
        let terms = ["Slay the Spire".to_owned(), "herdr".to_owned()];
        let pieces = lexicon().pieces("玩Slade Spire, comit 了 a b", &terms);
        let want = [
            "玩",
            "Slade Spire",
            ", ",
            "comit",
            " ",
            "了",
            " ",
            "a",
            " ",
            "b",
        ];
        assert_eq!(texts(&pieces), want);
        assert_eq!(pieces[1].choices, ["Slay the Spire"]);
        assert_eq!(pieces[3].choices, ["commit", "comet"]);
        assert!(lexicon().pieces("Slay the Spire", &terms)[0]
            .choices
            .is_empty());
    }

    #[test]
    fn keeps_case_and_symbols_in_personal_name_replacements() {
        let terms = ["C++".to_owned(), ".NET".to_owned(), "path/to".to_owned()];
        for (heard, wanted) in [("C--", "C++"), (".net", ".NET"), ("path-to", "path/to")] {
            let pieces = lexicon().pieces(heard, &terms);
            assert_eq!(pieces[0].choices, [wanted]);
        }
    }

    #[test]
    fn long_english_choices_preserve_context_and_include_sound_matches() {
        let terms = [
            "Knight".into(),
            "Slay the Spire".into(),
            "C++".into(),
            "commit".into(),
        ];
        let text = "开放时间 123，Slade Spire 用 nite 和 comit.";
        let words = lexicon().english_pieces(text, &terms);
        assert_eq!(texts(&words).concat(), text);
        let choices = |word| &words.iter().find(|p| p.text == word).unwrap().choices;
        assert!(choices("开放时间").is_empty());
        assert!(choices("123").is_empty());
        assert_eq!(*choices("Slade Spire"), ["Slay the Spire"]);
        assert_eq!(*choices("nite"), ["Knight"]);
        assert_eq!(*choices("comit"), ["commit", "comet"]);
        assert!(lexicon()
            .english_pieces("开放时间 123。", &terms)
            .is_empty());
        assert_eq!(english_sound("right"), english_sound("write"));
    }

    #[test]
    fn always_gives_the_sentence_back() {
        for text in ["", " ", "a", "我 的API测试 it's ok。", "ü龘1-2，"] {
            assert_eq!(texts(&lexicon().pieces(text, &[])).concat(), text);
        }
    }
}
