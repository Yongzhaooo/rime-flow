//! Offline bilingual candidate generation for Rime. No persistent user database.
use ime_core::{AppScene, ImeCoreEngine};
use ime_lexicon::{CompiledLexicon, DomainTag, LexiconEntry};
use sha2::{Digest, Sha256};
use std::{fs, io, path::Path};
#[cfg(all(
    not(test),
    any(
        windows,
        target_os = "android",
        target_os = "ios",
        all(
            target_os = "macos",
            any(feature = "static-host", feature = "squirrel")
        ),
        all(target_os = "linux", feature = "lua55")
    )
))]
mod lua;
mod pack;
pub mod rank;
pub mod segment;

const LEX_HASH: &str = "a227f454b54f5876e3a87c9f4bbbcb5010efdf988355b78043e615d8452650c1";
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid lexicon or personal terms",
    )
}

pub struct Mixed(ImeCoreEngine);
impl Mixed {
    pub fn load(dir: &Path) -> io::Result<Self> {
        let path = dir.join("merged_lexicon.bin");
        let mut file = fs::File::open(&path)?;
        if file.metadata()?.len() != 68863301 {
            return Err(invalid());
        }
        let mut h = Sha256::new();
        io::copy(&mut file, &mut h)?;
        if format!("{:x}", h.finalize()) != LEX_HASH {
            return Err(invalid());
        }
        let lex = CompiledLexicon::load_mmap(path).map_err(|_| invalid())?;
        let mut engine = ImeCoreEngine::new(lex);
        let user = dir.join("terms.tsv");
        if user.try_exists()? {
            for (word, code, count) in parse_terms(&read_terms(&user)?)? {
                if word.is_ascii() && word.eq_ignore_ascii_case(code) && code.len() >= 4 {
                    // Upstream filters out verbatim lowercase user commits. Add reviewed
                    // technical names directly to the private in-memory English trie.
                    let lex = &mut engine.lexicon;
                    let cost = 10.0 - (count as f32).ln().min(4.0);
                    if let Some(&id) = lex
                        .english_trie
                        .exact_lookup(code)
                        .iter()
                        .find(|&&i| lex.entries[i as usize].text == word)
                    {
                        let entry = &mut lex.entries[id as usize];
                        entry.cost = entry.cost.min(cost);
                    } else {
                        let id = lex.entries.len() as u32;
                        lex.entries.push(LexiconEntry {
                            text: word.into(),
                            pinyin_syllables: vec![],
                            syllable_key: code.into(),
                            flat_key: code.into(),
                            abbrev_key: String::new(),
                            cost,
                            raw_weight: count.into(),
                            is_english: true,
                            domain: DomainTag::Tech,
                            tones: None,
                        });
                        lex.english_trie.insert_with_limit(code, id, false, 0, 24);
                    }
                } else if (2..=4).contains(&word.chars().count()) && word.chars().all(is_han) {
                    // Keep counts bounded and preserve the upstream single-syllable guard.
                    for _ in 0..(2 + count.ilog2().min(2)) {
                        engine.commit_candidate_ex(code, word, None, false);
                    }
                } else {
                    // Extended display rows (symbols, spaces, longer Chinese names) belong to
                    // the segmenter and the Rime pack; they must not invalidate legacy input.
                    continue;
                }
            }
        }
        Ok(Self(engine))
    }
    pub fn query(&self, input: &str) -> Option<String> {
        if !(6..=64).contains(&input.len()) || !input.bytes().all(|b| b.is_ascii_lowercase()) {
            return None;
        }
        let result = self.0.decode(input, AppScene::CodeEditor, "");
        let best = result.candidates.first()?;
        if best.consumed_len != input.len() || !best.text.chars().any(is_han) {
            return None;
        }
        // Raw unmatched ASCII and unfinished prefix suggestions are not evidence of English.
        let mut english = false;
        for s in &best.segment_spans {
            if s.text.is_ascii() {
                let code = input.get(s.start..s.end)?;
                if code.len() < 3
                    || !s.text.eq_ignore_ascii_case(code)
                    || self.0.lexicon.english_trie.exact_lookup(code).is_empty()
                {
                    return None;
                }
                english = true;
            }
        }
        english.then(|| best.text.clone())
    }
}
fn read_terms(path: &Path) -> io::Result<String> {
    if path.metadata()?.len() > 1024 * 1024 {
        return Err(invalid());
    }
    fs::read_to_string(path)
}

fn term_rows(text: &str) -> impl Iterator<Item = &str> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter(|row| !row.trim().is_empty())
}

fn display_ok(word: &str) -> bool {
    if word.is_empty() || word.trim() != word {
        return false;
    }
    if word.is_ascii() {
        word.bytes().all(|b| (0x20..=0x7e).contains(&b))
            && word.bytes().any(|b| b.is_ascii_alphanumeric())
    } else {
        let count = word.chars().count();
        (2..=8).contains(&count) && word.chars().all(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
    }
}

fn parse_term(row: &str) -> io::Result<(&str, &str, u32)> {
    let mut parts = row.split('\t');
    let (Some(word), Some(code), Some(weight), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(invalid());
    };
    let count = weight.parse::<u32>().map_err(|_| invalid())?;
    if !(1..=1000000).contains(&count)
        || !(3..=24).contains(&code.len())
        || !code.bytes().all(|b| b.is_ascii_lowercase())
        || !display_ok(word)
    {
        return Err(invalid());
    }
    Ok((word, code, count))
}

/// Reviewed personal terms: word, flat lowercase code, weight.
fn parse_terms(text: &str) -> io::Result<Vec<(&str, &str, u32)>> {
    let mut terms = Vec::new();
    for row in term_rows(text) {
        if terms.len() >= 2000 {
            return Err(invalid());
        }
        terms.push(parse_term(row)?);
    }
    Ok(terms)
}

fn read_counts(text: &str) -> io::Result<Vec<(&str, u64)>> {
    text.lines()
        .map(|line| {
            let (w, n) = line.split_once('\t').ok_or_else(invalid)?;
            Ok((w, n.parse::<u64>().map_err(|_| invalid())?))
        })
        .collect()
}

fn parse_lists(dir: &Path, params: segment::Params) -> io::Result<segment::Segmenter> {
    let english = fs::read_to_string(dir.join("english.tsv"))?;
    let pinyin = fs::read_to_string(dir.join("pinyin.tsv"))?;
    Ok(segment::Segmenter::new(
        read_counts(&english)?,
        read_counts(&pinyin)?,
        params,
    ))
}

fn list_sizes(dir: &Path) -> io::Result<[u64; 2]> {
    let size = |name| Ok::<_, io::Error>(dir.join(name).metadata()?.len());
    Ok([size("english.tsv")?, size("pinyin.tsv")?])
}

fn packed_lists(dir: &Path, params: segment::Params) -> Option<segment::Segmenter> {
    let file = pack::Bytes::open(&dir.join("segment.bin")).ok()?;
    let origin = segment::Segmenter::origin(list_sizes(dir).ok()?, &params);
    let lists = pack::Packed::new(file, origin)?;
    Some(segment::Segmenter::packed(lists, params))
}

/// The content of `segment.bin` for the lists and the optional `segment.params` in `dir`.
/// Personal terms are not part of it.
pub fn pack_lists(dir: &Path) -> io::Result<Vec<u8>> {
    Ok(parse_lists(dir, host_params(dir)?)?.pack(list_sizes(dir)?))
}

/// Load `english.tsv` and `pinyin.tsv` (key, count) from `dir` for the route B segmenter,
/// plus the English rows of the optional personal `terms.tsv`. Chinese rows are skipped:
/// the host converts Chinese, so such words belong in its own dictionary.
///
/// A `segment.bin` made from the same lists and parameters is used in their place.
pub fn load_segmenter(dir: &Path, params: segment::Params) -> io::Result<segment::Segmenter> {
    let mut seg = match packed_lists(dir, params) {
        Some(seg) => seg,
        None => parse_lists(dir, params)?,
    };
    // The personal list is optional, so its errors never switch off the base split: a list
    // that cannot be read as a whole (unreadable, not UTF-8, over 1 MiB or 2000 rows) is
    // ignored, a row that cannot be parsed is skipped. The installer reports both.
    if let Ok(text) = read_terms(&dir.join("terms.tsv")) {
        if term_rows(&text).nth(2000).is_none() {
            seg.add_named_terms(
                term_rows(&text)
                    .filter_map(|row| parse_term(row).ok())
                    .filter(|(w, _, _)| w.is_ascii()),
            );
        }
    }
    Ok(seg)
}
/// The segmenter a host plugin loads from `dir`. Without `segment.params` this is exactly
/// `load_segmenter(dir, Params::default())`. The optional file holds one
/// `name=value,name=value` line, for opt-in experiments such as Chinese typo correction;
/// a malformed file is an error, so a typo never silently falls back to other settings.
pub fn load_host_segmenter(dir: &Path) -> io::Result<segment::Segmenter> {
    load_segmenter(dir, host_params(dir)?)
}

fn host_params(dir: &Path) -> io::Result<segment::Params> {
    let mut params = segment::Params::default();
    let path = dir.join("segment.params");
    if path.try_exists()? {
        if path.metadata()?.len() > 4096 {
            return Err(invalid());
        }
        params = params
            .parse(fs::read_to_string(&path)?.trim())
            .ok_or_else(invalid)?;
    }
    Ok(params)
}

fn is_han(c: char) -> bool {
    matches!(c, '\u{4e00}'..='\u{9fff}')
}
