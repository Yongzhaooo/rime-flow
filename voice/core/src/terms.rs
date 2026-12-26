//! Reads the `terms.tsv` that typed input already uses (word, reading, weight).
//!
//! Voice accepts the display column independently of the typing-side validator. That keeps the
//! shared file format unchanged while allowing symbols that are useful in speech corrections.

use crate::bpe::is_han;

/// Same limits as the typing side: a broken or oversized list is ignored as a whole.
const MAX_BYTES: usize = 1 << 20;
const MAX_LINES: usize = 2000;

/// Development and game words that every user gets, see the notes in the file.
const COMMON: &str = include_str!("../../../data/voice_terms.txt");

pub fn common() -> impl Iterator<Item = String> {
    let lines = COMMON.lines().map(str::trim);
    lines
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
}

pub fn words(tsv: &[u8]) -> Vec<String> {
    let Ok(text) = std::str::from_utf8(tsv) else {
        return Vec::new();
    };
    // Some Windows editors start the file with a byte order mark, which typing accepts too.
    let text = text.trim_start_matches('\u{feff}');
    let lines = || text.lines().filter(|l| !l.trim().is_empty());
    if tsv.len() > MAX_BYTES || lines().count() > MAX_LINES {
        return Vec::new();
    }
    let mut words: Vec<&str> = lines()
        .filter_map(|l| l.split('\t').next())
        .map(str::trim)
        .filter(|w| usable(w))
        .collect();
    words.sort_unstable();
    words.dedup();
    words.into_iter().map(String::from).collect()
}

/// The `terms.tsv` typing validator remains strict. Voice additionally keeps printable ASCII
/// symbols for replacement (`C++`, `.NET`, `path/to`, and `foo-bar`). The hotword serializer
/// filters sherpa's reserved `:`, `#`, `@`, and `/` syntax separately.
fn usable(word: &str) -> bool {
    let has_han = word.chars().any(is_han);
    let has_symbol = word.chars().any(|c| c.is_ascii_punctuation());
    let has_word = word.chars().any(|c| is_han(c) || c.is_ascii_alphanumeric());
    let length = word.chars().filter(|c| !c.is_whitespace()).count();
    let minimum = if has_han || has_symbol { 2 } else { 3 };
    has_word
        && length >= minimum
        && !word.chars().any(|c| c == ':' || c == '@')
        && !word.starts_with('#')
        && word
            .chars()
            .all(|c| is_han(c) || c.is_ascii_alphanumeric() || c.is_ascii_punctuation() || c == ' ')
}

/// Words from the bird dictionary pack (first column of a Rime `.dict.yaml`).
/// Bird names include rare single characters such as 𫛭, so this path allows one Han character.
pub(crate) fn dictionary_words(dict: &[u8]) -> Vec<String> {
    let Ok(text) = std::str::from_utf8(dict) else {
        return Vec::new();
    };
    let body = text.split_once("\n...").map_or("", |(_, body)| body);
    let mut words: Vec<&str> = body
        .lines()
        .filter_map(|l| l.split('\t').next())
        .map(str::trim)
        .filter(|w| usable_bird(w))
        .collect();
    words.sort_unstable();
    words.dedup();
    words.into_iter().map(String::from).collect()
}

fn usable_bird(word: &str) -> bool {
    let length = word.chars().filter(|c| !c.is_whitespace()).count();
    let has_han = word.chars().any(is_han);
    has_han
        && (1..=8).contains(&length)
        && !word.chars().any(|c| matches!(c, ':' | '#' | '@'))
        && word
            .chars()
            .all(|c| is_han(c) || c.is_ascii_alphanumeric() || c.is_ascii_punctuation() || c == ' ')
}

/// Convert a retained term to sherpa-onnx's inline hotword spelling.
///
/// `/` separates phrases in sherpa's inline syntax, so an engineering path is sent as the
/// equivalent spoken phrase (`path/to` becomes `path to`). The original spelling remains in the
/// list used by replacements. The other reserved markers cannot be represented safely here.
pub fn hotword_text(word: &str) -> Option<String> {
    if word.chars().any(|c| matches!(c, ':' | '#' | '@')) {
        None
    } else {
        Some(word.replace('/', " "))
    }
}

/// The recognizer has different pieces for `astra` and `Astra`, and only a phrase in the case it is
/// about to write gets any help. The spelling shown to the user still comes from the list.
pub fn spellings(word: &str) -> Vec<String> {
    let mut all = vec![word.to_owned()];
    if word.is_ascii() {
        let lower = word.to_ascii_lowercase();
        let mut capital = lower.clone();
        let starts: Vec<usize> = (0..lower.len())
            .filter(|&i| i == 0 || lower.as_bytes()[i - 1] == b' ')
            .collect();
        for i in starts {
            capital[i..=i].make_ascii_uppercase();
        }
        for other in [lower, capital] {
            if !all.contains(&other) {
                all.push(other);
            }
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_words_and_drops_readings() {
        let got = words("Kubernetes\tkubernetes\t5\n万象\twan xiang\t9\n\nKubernetes\n".as_bytes());
        assert_eq!(got, ["Kubernetes", "万象"]);
    }

    #[test]
    fn a_byte_order_mark_does_not_hide_the_first_word() {
        let got = words("\u{feff}Kubernetes\tkubernetes\t5\r\n万象\twanxiang\t9\r\n".as_bytes());
        assert_eq!(got, ["Kubernetes", "万象"]);
    }

    #[test]
    fn keeps_case_and_engineering_symbols_for_voice() {
        let got = words("C++\nC#\n.NET\npath/to\nfoo-bar\nGo\n我\n".as_bytes());
        assert_eq!(got, [".NET", "C#", "C++", "foo-bar", "path/to"]);
        assert_eq!(hotword_text("C++").as_deref(), Some("C++"));
        assert_eq!(hotword_text("C#"), None);
        assert_eq!(hotword_text("path/to").as_deref(), Some("path to"));
    }

    #[test]
    fn common_words_are_usable_and_unique() {
        let all: Vec<String> = common().collect();
        assert!(all.len() > 100);
        let mut seen = std::collections::HashSet::new();
        for word in &all {
            assert!(usable(word), "{word}");
            assert!(seen.insert(word.to_lowercase()), "{word} is listed twice");
        }
    }

    #[test]
    fn helps_a_word_in_either_case() {
        assert_eq!(spellings("Astra"), ["Astra", "astra"]);
        assert_eq!(
            spellings("Claude code"),
            ["Claude code", "claude code", "Claude Code"]
        );
        assert_eq!(spellings("万象"), ["万象"]);
        assert_eq!(spellings(""), [""]);
    }

    #[test]
    fn reads_bird_dictionary_first_column() {
        let dict = b"# header\n---\nname: mixed_birds\n...\n\xf0\xab\x9b\xad\tku\xc3\xa1ng\t20000\n\xe9\xb8\xbb\the\xc3\xa9ng\t20000\n\xe8\x8b\x8d\xe9\xb9\xb0\tc\xc4\x81ng y\xc4\xabng\t30000\n";
        assert_eq!(
            dictionary_words(dict),
            ["\u{82cd}\u{9e70}", "\u{9e3b}", "\u{2b6ed}"]
        );
    }

    #[test]
    fn ignores_broken_oversized_and_duplicate_lists() {
        assert!(words(b"\xff\xfe").is_empty());
        assert!(words("word\n".repeat(2001).as_bytes()).is_empty());
        assert!(words(&vec![b'a'; MAX_BYTES + 1]).is_empty());
        assert_eq!(words(b"Kubernetes\nKubernetes\tother\n"), ["Kubernetes"]);
    }
}
