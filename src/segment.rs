//! Split a run of lowercase letters into pinyin chunks and English words.
//!
//! Chinese text is not produced here: the host converts each pinyin chunk with its own
//! translator, so the user's dictionary, grammar model and learning keep applying.
//! English tokens are dictionary words, corrected dictionary words, or unknown words kept
//! as typed. All costs are scaled negative log probabilities, so they compare directly.
use super::pack::{Origin, Packed, Section, Writer};
use std::collections::{HashMap, HashSet};

const SYLLABLES: &str = "a ai an ang ao ba bai ban bang bao bei ben beng bi bian biao bie bin bing bo bu \
ca cai can cang cao ce cen ceng cha chai chan chang chao che chen cheng chi chong chou chu chua chuai chuan \
chuang chui chun chuo ci cong cou cu cuan cui cun cuo da dai dan dang dao de dei den deng di dia dian diao die \
ding diu dong dou du duan dui dun duo e ei en eng er fa fan fang fei fen feng fo fou fu ga gai gan gang gao ge \
gei gen geng gong gou gu gua guai guan guang gui gun guo ha hai han hang hao he hei hen heng hong hou hu hua \
huai huan huang hui hun huo ji jia jian jiang jiao jie jin jing jiong jiu ju juan jue jun ka kai kan kang kao \
ke kei ken keng kong kou ku kua kuai kuan kuang kui kun kuo la lai lan lang lao le lei leng li lia lian liang \
liao lie lin ling liu lo long lou lu luan lun luo lv lve lue ma mai man mang mao me mei men meng mi mian miao \
mie min ming miu mo mou mu na nai nan nang nao ne nei nen neng ni nian niang niao nie nin ning niu nong nou nu \
nuan nun nuo nv nve nue o ou pa pai pan pang pao pei pen peng pi pian piao pie pin ping po pou pu qi qia qian \
qiang qiao qie qin qing qiong qiu qu quan que qun ran rang rao re ren reng ri rong rou ru rua ruan rui run ruo \
sa sai san sang sao se sen seng sha shai shan shang shao she shei shen sheng shi shou shu shua shuai shuan \
shuang shui shun shuo si song sou su suan sui sun suo ta tai tan tang tao te tei teng ti tian tiao tie ting tong \
tou tu tuan tui tun tuo wa wai wan wang wei wen weng wo wu xi xia xian xiang xiao xie xin xing xiong xiu xu xuan \
xue xun ya yan yang yao ye yi yin ying yo yong you yu yuan yue yun za zai zan zang zao ze zei zen zeng zha zhai \
zhan zhang zhao zhe zhei zhen zheng zhi zhong zhou zhu zhua zhuai zhuan zhuang zhui zhun zhuo zi zong zou zu \
zuan zui zun zuo";

/// Tunable costs; lower is more likely.
#[derive(Clone, Copy, Debug)]
pub struct Params {
    pub zh_scale: f32,
    /// A lone initial used as an abbreviation inside a pinyin chunk.
    pub initial: f32,
    /// A slipped key: a letter that can be neither a syllable nor an initial.
    pub stray: f32,
    pub en_scale: f32,
    /// Extra cost of two-letter words that are not acronyms.
    pub short_word: f32,
    /// Extra cost of English words that are also one pinyin syllable, such as "wan".
    pub syllable_word: f32,
    /// Cost of each change between Chinese and English.
    pub switch: f32,
    /// Cost of a personal term of weight 1; heavier terms cost up to 3 less.
    pub term: f32,
    /// Cost per edit when a typed word is corrected to a dictionary word.
    pub typo: f32,
    /// Only words cheaper than this are correction targets.
    pub correct_max_cost: f32,
    /// Unknown English word kept as typed: base plus scaled letter-sequence cost.
    pub oov_base: f32,
    pub oov_scale: f32,
    /// The mixed reading becomes the first candidate when it beats all-pinyin by this much.
    pub margin: f32,
    /// Above this margin the mixed reading is not offered at all.
    pub secondary: f32,
    /// Chinese typo correction: the base cost of undoing one slipped key inside pinyin.
    /// 0 turns it off, which is the default, so stock output never changes.
    pub zh_typo: f32,
    /// Extra cost by kind of slip: a neighbouring key on QWERTY, two keys swapped, a key
    /// pressed twice, one extra key, one missing key.
    pub zh_near: f32,
    pub zh_swap: f32,
    pub zh_double: f32,
    pub zh_extra: f32,
    pub zh_missing: f32,
    /// Extra cost of correcting letters that already read as complete syllables (a typo
    /// that makes other valid pinyin). Infinite by default: only letters that cannot be read
    /// as whole syllables are corrected.
    pub zh_real: f32,
    /// At most this many corrections in one split.
    pub zh_fixes: f32,
    /// Only pinyin words cheaper than this are correction targets.
    pub zh_target_max: f32,
    /// R3 experiments, all inert at their defaults. Extra cost of correcting letters that
    /// are a pinyin word themselves (on top of `zh_real`); infinite keeps them as typed.
    pub zh_word: f32,
    /// Added to a missing-key correction when it is the only thing that keeps the whole
    /// input from reading as whole syllables (a stable boundary on both sides).
    pub zh_bound: f32,
    /// A reading that only corrects pinyin is returned when its margin is below this
    /// (default: below `-margin`, so it must clearly beat the typed letters).
    pub zh_keep: f32,
    /// Extra paths kept per DP cell while correcting.
    pub zh_width: f32,
    /// With `zh_bound`: 0 asks the whole input to read as whole syllables around the gap;
    /// a positive value only asks this many letters on each side (or the input's edge), so
    /// a gap next to English can qualify, unless the gap's letters are an English word.
    pub zh_ctx: f32,
    /// Added to a correction whose typed letters also read as whole syllables plus bare
    /// initials (an abbreviation such as `shujku`), where the slip and the shorthand cannot
    /// be told apart from the letters alone.
    pub zh_abbr: f32,
    /// At most this many returned readings may only correct pinyin (no English), so
    /// corrections do not push English readings out of the `k` slots. 0 = no limit.
    pub zh_slots: f32,
    /// Longest input split, in letters (64 when unset, at most 120 so that every end of a
    /// position still fits the u128 bit sets); longer inputs are left to the host.
    pub max_len: f32,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            zh_scale: 1.0,
            initial: 6.0,
            stray: 10.0,
            en_scale: 1.0,
            short_word: 4.0,
            syllable_word: 2.0,
            switch: 3.0,
            term: 10.0,
            typo: 12.0,
            correct_max_cost: 14.5,
            oov_base: 8.0,
            oov_scale: 1.0,
            margin: 1.0,
            secondary: 4.0,
            zh_typo: 0.0,
            zh_near: 0.0,
            zh_swap: 0.0,
            zh_double: 0.0,
            zh_extra: 2.0,
            zh_missing: 2.0,
            zh_real: f32::INFINITY,
            zh_fixes: 2.0,
            zh_target_max: 16.0,
            zh_word: f32::INFINITY,
            zh_bound: 0.0,
            zh_keep: f32::NEG_INFINITY,
            zh_width: 0.0,
            zh_ctx: 0.0,
            zh_abbr: 0.0,
            zh_slots: 0.0,
            max_len: 64.0,
        }
    }
}

impl Params {
    /// Override fields from "name=value,name=value" (used by the evaluation tools).
    pub fn parse(mut self, spec: &str) -> Option<Self> {
        for kv in spec.split(',').filter(|s| !s.is_empty()) {
            let (k, v) = kv.split_once('=')?;
            let v: f32 = v.parse().ok()?;
            if !v.is_finite() {
                return None;
            }
            *match k {
                "zh_scale" => &mut self.zh_scale,
                "initial" => &mut self.initial,
                "stray" => &mut self.stray,
                "en_scale" => &mut self.en_scale,
                "short_word" => &mut self.short_word,
                "syllable_word" => &mut self.syllable_word,
                "switch" => &mut self.switch,
                "term" => &mut self.term,
                "typo" => &mut self.typo,
                "correct_max_cost" => &mut self.correct_max_cost,
                "oov_base" => &mut self.oov_base,
                "oov_scale" => &mut self.oov_scale,
                "margin" => &mut self.margin,
                "secondary" => &mut self.secondary,
                "zh_typo" => &mut self.zh_typo,
                "zh_near" => &mut self.zh_near,
                "zh_swap" => &mut self.zh_swap,
                "zh_double" => &mut self.zh_double,
                "zh_extra" => &mut self.zh_extra,
                "zh_missing" => &mut self.zh_missing,
                "zh_real" => &mut self.zh_real,
                "zh_fixes" => &mut self.zh_fixes,
                "zh_target_max" => &mut self.zh_target_max,
                "zh_word" => &mut self.zh_word,
                "zh_bound" => &mut self.zh_bound,
                "zh_keep" => &mut self.zh_keep,
                "zh_width" => &mut self.zh_width,
                "zh_ctx" => &mut self.zh_ctx,
                "zh_abbr" => &mut self.zh_abbr,
                "zh_slots" => &mut self.zh_slots,
                "max_len" => &mut self.max_len,
                _ => return None,
            } = v;
        }
        Some(self)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    /// Byte range of a pinyin chunk inside the input.
    Pinyin(usize, usize),
    English(String),
}

#[derive(Debug)]
pub struct Split {
    pub pieces: Vec<Piece>,
    /// Mixed cost minus the best all-pinyin cost; negative means mixed is preferred.
    pub margin: f32,
    /// Cost of the English words and language changes alone.
    pub english: f32,
    pub primary: bool,
    /// Whether any English word differs from what was typed.
    pub corrected: bool,
    /// Pinyin chunks read from corrected letters: (index in `pieces`, code to convert).
    /// Empty unless Chinese typo correction is on.
    pub fixed: Vec<(usize, String)>,
    /// Every Chinese correction in this split: typed range, corrected letters, kind.
    pub fixes: Vec<Fix>,
}

/// One undone slip inside pinyin.
#[derive(Clone, Debug, PartialEq)]
pub struct Fix {
    pub start: usize,
    pub end: usize,
    pub code: String,
    pub slip: Slip,
}

/// Kinds of one-key slips that a Chinese correction may undo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slip {
    /// A neighbouring key on QWERTY instead of the intended one.
    Near,
    /// Two adjacent keys in the wrong order.
    Swap,
    /// One key pressed twice.
    Double,
    /// One key too many.
    Extra,
    /// One key left out.
    Missing,
}

impl Split {
    /// The letters the host converts for piece `i`, which must be a pinyin chunk.
    pub fn code<'a>(&'a self, input: &'a str, i: usize) -> &'a str {
        if let Some((_, code)) = self.fixed.iter().find(|(k, _)| *k == i) {
            return code;
        }
        match &self.pieces[i] {
            Piece::Pinyin(a, b) => &input[*a..*b],
            Piece::English(w) => w,
        }
    }
}

struct Word {
    text: Box<str>,
    cost: f32,
}

pub struct Segmenter {
    syllables: HashSet<&'static str>,
    /// The lists of `segment.bin`, used in place. The lists below then hold only personal terms,
    /// whose ids follow the packed ones.
    base: Option<Packed>,
    /// Personal spelling and cost of words that are in `base`.
    changed: HashMap<u32, Word>,
    /// Toneless pinyin keys such as "wo'men" with their negative log probability.
    pinyin: HashMap<Box<str>, f32>,
    words: Vec<Word>,
    /// Lowercase key to index in `words`.
    index: HashMap<Box<str>, u32>,
    keys: Vec<Box<str>>,
    /// Symmetric delete index: hash of a word or of the word minus one letter, word id.
    deletes: Vec<(u64, u32)>,
    /// Letter trigram costs learned from the spelling of `words`, index 0 being the word edge.
    letters: Vec<f32>,
    /// Chinese correction targets: pinyin keys without apostrophes and their cost, plus a
    /// symmetric delete index over them. Empty unless `zh_typo` was on at construction.
    zh_keys: Vec<(Box<str>, f32)>,
    zh_deletes: Vec<(u64, u32)>,
    pub params: Params,
}

/// What produced the token that ends at a DP cell.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Pinyin,
    /// Pinyin read from corrected letters: index into the split call's list of fixes.
    Fix(u16),
    Word(u32, bool),
    Raw,
}

#[derive(Clone, Copy)]
struct Cell {
    cost: f32,
    /// The part of `cost` that does not come from pinyin.
    english: f32,
    /// Identifies the English tokens so far; paths that only divide pinyin differently share it.
    sig: u64,
    /// Position, state and rank of the previous cell.
    back: (u8, u8, u8),
    len: u8,
    kind: Kind,
    /// Chinese corrections on the path so far.
    fixes: u8,
}

/// Keep the `k` cheapest cells with different signatures, sorted by cost.
fn keep(cells: &mut Vec<Cell>, new: Cell, k: usize) {
    if cells.len() == k && new.cost >= cells[k - 1].cost {
        return;
    }
    if let Some(i) = cells.iter().position(|c| c.sig == new.sig) {
        if cells[i].cost <= new.cost {
            return;
        }
        cells.remove(i);
    }
    let at = cells.partition_point(|c| c.cost <= new.cost);
    cells.insert(at, new);
    cells.truncate(k);
}

fn neg_log_probs<'a>(rows: impl IntoIterator<Item = (&'a str, u64)>) -> Vec<(&'a str, f32)> {
    let rows: Vec<_> = rows.into_iter().collect();
    let total: f64 = rows.iter().map(|r| r.1 as f64).sum::<f64>().max(1.0);
    rows.into_iter()
        .map(|(k, n)| (k, -((n as f64 + 1.0) / total).ln() as f32))
        .collect()
}

pub(crate) fn fnv(parts: &[&[u8]]) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for b in parts.iter().flat_map(|p| p.iter()) {
        h = (h ^ *b as u64).wrapping_mul(0x100000001b3);
    }
    h
}

/// Hashes of `s` and of every string obtained by deleting one byte of `s`.
fn delete_hashes(s: &[u8], out: &mut Vec<u64>) {
    out.push(fnv(&[s]));
    for i in 0..s.len() {
        out.push(fnv(&[&s[..i], &s[i + 1..]]));
    }
}

/// Optimal string alignment distance (Damerau-Levenshtein with adjacent transpositions).
fn osa(a: &[u8], b: &[u8]) -> usize {
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let sub = d[i - 1][j - 1] + (a[i - 1] != b[j - 1]) as usize;
            d[i][j] = sub.min(d[i - 1][j] + 1).min(d[i][j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[n][m]
}

/// Costs of a letter given the two before it, from word types so that rare names count as
/// much as frequent words. Trigram counts back off to bigrams.
fn letter_costs<'a>(words: impl Iterator<Item = &'a str>) -> Vec<f32> {
    let mut tri = vec![0f32; 27 * 27 * 27];
    let mut bi = vec![0f32; 27 * 27];
    for w in words {
        let (mut a, mut b) = (0, 0);
        for c in w.bytes().map(letter).chain([0]) {
            tri[(a * 27 + b) * 27 + c] += 1.0;
            bi[b * 27 + c] += 1.0;
            (a, b) = (b, c);
        }
    }
    let bi_sum: Vec<f32> = bi.chunks(27).map(|r| r.iter().sum()).collect();
    for (ab, row) in tri.chunks_mut(27).enumerate() {
        let (b, sum) = (ab % 27, row.iter().sum::<f32>());
        for (c, cell) in row.iter_mut().enumerate() {
            let backoff = (bi[b * 27 + c] + 0.1) / (bi_sum[b] + 2.7);
            *cell = -((*cell + 5.0 * backoff) / (sum + 5.0)).ln();
        }
    }
    tri
}

/// Correction targets for Chinese: every pinyin key cheaper than `max_cost`, written without
/// apostrophes (the host splits syllables itself), with the cheapest cost of that spelling,
/// and a symmetric delete index of them for lookups within one edit.
/// Chinese typo targets (flat key, cost), sorted by key, and their delete-hash index.
type ZhIndex = (Vec<(Box<str>, f32)>, Vec<(u64, u32)>);

fn zh_targets(pinyin: &HashMap<Box<str>, f32>, max_cost: f32) -> ZhIndex {
    let mut best: HashMap<String, f32> = HashMap::new();
    for (k, &c) in pinyin {
        if c >= max_cost {
            continue;
        }
        let flat: String = k.chars().filter(|&ch| ch != '\'').collect();
        if (2..=12).contains(&flat.len()) {
            let e = best.entry(flat).or_insert(c);
            *e = e.min(c);
        }
    }
    let mut keys: Vec<(Box<str>, f32)> = best.into_iter().map(|(k, c)| (k.into(), c)).collect();
    keys.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut deletes = Vec::new();
    let mut hashes = Vec::new();
    for (id, (k, _)) in keys.iter().enumerate() {
        hashes.clear();
        delete_hashes(k.as_bytes(), &mut hashes);
        deletes.extend(hashes.iter().map(|&h| (h, id as u32)));
    }
    deletes.sort_unstable();
    deletes.dedup();
    (keys, deletes)
}

/// Row and column of a letter on QWERTY, rows shifted as on a real keyboard.
fn key_place(b: u8) -> (i32, i32) {
    for (row, keys) in ["qwertyuiop", "asdfghjkl", "zxcvbnm"].iter().enumerate() {
        if let Some(col) = keys.bytes().position(|k| k == b) {
            return (row as i32, col as i32);
        }
    }
    (9, 99)
}

/// Whether two letters are next to each other on QWERTY (same row, or touching in the row
/// above or below).
fn near_keys(a: u8, b: u8) -> bool {
    let ((r1, c1), (r2, c2)) = (key_place(a), key_place(b));
    match r2 - r1 {
        0 => (c1 - c2).abs() == 1,
        1 => c2 == c1 || c2 == c1 - 1,
        -1 => c2 == c1 || c2 == c1 + 1,
        _ => false,
    }
}

/// What single slip turns `want` into `typed`, if one does. Substitutions only count between
/// neighbouring keys.
pub fn slip(typed: &[u8], want: &[u8]) -> Option<Slip> {
    let (n, m) = (typed.len(), want.len());
    if n == m {
        let diff: Vec<usize> = (0..n).filter(|&i| typed[i] != want[i]).collect();
        return match diff[..] {
            [i] if near_keys(typed[i], want[i]) => Some(Slip::Near),
            [i, j] if j == i + 1 && typed[i] == want[j] && typed[j] == want[i] => Some(Slip::Swap),
            _ => None,
        };
    }
    if n == m + 1 {
        let i = (0..m).find(|&i| typed[i] != want[i]).unwrap_or(m);
        if typed[..i] != want[..i] || typed[i + 1..] != want[i..] {
            return None;
        }
        let twice = (i > 0 && typed[i - 1] == typed[i]) || typed.get(i + 1) == Some(&typed[i]);
        return Some(if twice { Slip::Double } else { Slip::Extra });
    }
    if m == n + 1 {
        let i = (0..n).find(|&i| typed[i] != want[i]).unwrap_or(n);
        return (typed[..i] == want[..i] && typed[i..] == want[i + 1..]).then_some(Slip::Missing);
    }
    None
}

fn letter(b: u8) -> usize {
    (b - b'a') as usize + 1
}

/// The text the native Lua module returns for `splits`: one line per split, holding the
/// margin, the English cost, then `P:start:end` for pinyin chunks and `E:word` for English,
/// separated by tabs. Shared by every host binding so the format stays the same.
pub fn lua_lines(splits: &[Split]) -> String {
    let mut out = String::new();
    for s in splits {
        out += &format!("{:.3}\t{:.3}", s.margin, s.english);
        for (i, p) in s.pieces.iter().enumerate() {
            match p {
                Piece::Pinyin(a, b) => match s.fixed.iter().find(|(k, _)| *k == i) {
                    // Only with Chinese typo correction on: convert `code`, not the typed keys.
                    Some((_, code)) => out += &format!("\tP:{a}:{b}:{code}"),
                    None => out += &format!("\tP:{a}:{b}"),
                },
                Piece::English(w) => out += &format!("\tE:{w}"),
            }
        }
        out.push('\n');
    }
    out
}

impl Segmenter {
    /// `english` rows are (word, count); case variants of one key compete by count and ties
    /// keep lowercase. `pinyin` rows are (toneless key with apostrophes, count).
    pub fn new<'a>(
        english: impl IntoIterator<Item = (&'a str, u64)>,
        pinyin: impl IntoIterator<Item = (&'a str, u64)>,
        params: Params,
    ) -> Self {
        let mut best: HashMap<String, (&'a str, u64, u64)> = HashMap::new();
        for (word, count) in english {
            let e = best
                .entry(word.to_ascii_lowercase())
                .or_insert((word, 0, 0));
            e.2 += count;
            let lower = word.bytes().all(|b| b.is_ascii_lowercase());
            if count > e.1 || (count == e.1 && lower) {
                e.0 = word;
                e.1 = count;
            }
        }
        let mut rows: Vec<(String, &str, u64)> =
            best.into_iter().map(|(k, (t, _, n))| (k, t, n)).collect();
        rows.sort_unstable();
        let costs = neg_log_probs(rows.iter().map(|(_, t, n)| (*t, *n)));
        let mut words = Vec::with_capacity(rows.len());
        let mut index = HashMap::with_capacity(rows.len());
        let mut keys: Vec<Box<str>> = Vec::with_capacity(rows.len());
        let mut deletes = Vec::new();
        let mut hashes = Vec::new();
        for (id, ((key, text, _), (_, cost))) in rows.iter().zip(costs).enumerate() {
            if key.len() >= 4 && cost < params.correct_max_cost {
                hashes.clear();
                delete_hashes(key.as_bytes(), &mut hashes);
                deletes.extend(hashes.iter().map(|&h| (h, id as u32)));
            }
            words.push(Word {
                text: (*text).into(),
                cost,
            });
            index.insert(key.as_str().into(), id as u32);
            keys.push(key.as_str().into());
        }
        let letters = letter_costs(
            keys.iter()
                .map(|k| &**k)
                .filter(|k| k.bytes().all(|b| b.is_ascii_lowercase())),
        );
        deletes.sort_unstable();
        deletes.dedup();
        let pinyin: HashMap<Box<str>, f32> = neg_log_probs(pinyin)
            .into_iter()
            .map(|(k, c)| (k.into(), c))
            .collect();
        let (zh_keys, zh_deletes) = if params.zh_typo > 0.0 {
            zh_targets(&pinyin, params.zh_target_max)
        } else {
            Default::default()
        };
        Self {
            syllables: SYLLABLES.split(' ').collect(),
            base: None,
            changed: HashMap::new(),
            pinyin,
            words,
            index,
            keys,
            deletes,
            letters,
            zh_keys,
            zh_deletes,
            params,
        }
    }

    /// What a packed file must have been built from to stand in for these lists.
    pub(crate) fn origin(sources: [u64; 2], params: &Params) -> Origin {
        let zh = if params.zh_typo > 0.0 {
            params.zh_target_max
        } else {
            0.0
        };
        let on = (params.zh_typo > 0.0) as u32;
        Origin {
            sources,
            params: [params.correct_max_cost.to_bits(), zh.to_bits(), on],
        }
    }

    /// The lists as the content of `segment.bin`. Only for a segmenter without personal terms.
    pub(crate) fn pack(&self, sources: [u64; 2]) -> Vec<u8> {
        use Section::*;
        assert!(self.base.is_none());
        let mut out = Writer::new(Self::origin(sources, &self.params));
        let keys: Vec<&str> = self.keys.iter().map(|k| &**k).collect();
        out.strings(Keys, KeyText, &keys);
        let texts: Vec<&str> = self.words.iter().map(|w| &*w.text).collect();
        out.strings(Words, WordText, &texts);
        out.costs(WordCost, self.words.iter().map(|w| w.cost));
        out.slots(WordSlots, &keys);
        let mut pinyin: Vec<(&str, f32)> = self.pinyin.iter().map(|(k, c)| (&**k, *c)).collect();
        pinyin.sort_unstable_by_key(|r| r.0);
        let keys: Vec<&str> = pinyin.iter().map(|r| r.0).collect();
        out.strings(Pinyin, PinyinText, &keys);
        out.costs(PinyinCost, pinyin.iter().map(|r| r.1));
        out.slots(PinyinSlots, &keys);
        out.index(Deletes, DeleteIds, &self.deletes);
        out.costs(Letters, self.letters.iter().copied());
        let keys: Vec<&str> = self.zh_keys.iter().map(|r| &*r.0).collect();
        out.strings(ZhKeys, ZhText, &keys);
        out.costs(ZhCost, self.zh_keys.iter().map(|r| r.1));
        out.index(ZhDeletes, ZhDeleteIds, &self.zh_deletes);
        out.finish()
    }

    /// A segmenter over packed lists. Same results as `new` with the lists they were made from.
    pub(crate) fn packed(base: Packed, params: Params) -> Self {
        let letters = (0..base.len(Section::Letters))
            .map(|i| base.cost(Section::Letters, i))
            .collect();
        Self {
            syllables: SYLLABLES.split(' ').collect(),
            base: Some(base),
            changed: HashMap::new(),
            pinyin: HashMap::new(),
            words: Vec::new(),
            index: HashMap::new(),
            keys: Vec::new(),
            deletes: Vec::new(),
            letters,
            zh_keys: Vec::new(),
            zh_deletes: Vec::new(),
            params,
        }
    }

    /// The id of the first word that is not packed.
    fn first_own(&self) -> usize {
        self.base.as_ref().map_or(0, |b| b.len(Section::WordCost))
    }

    fn find_word(&self, key: &str) -> Option<u32> {
        if let Some(&id) = self.index.get(key) {
            return Some(id);
        }
        let b = self.base.as_ref()?;
        b.find(Section::WordSlots, Section::Keys, Section::KeyText, key)
            .map(|id| id as u32)
    }

    fn word_key(&self, id: u32) -> &str {
        let id = id as usize;
        match &self.base {
            Some(b) if id < self.first_own() => b.string(Section::Keys, Section::KeyText, id),
            _ => &self.keys[id - self.first_own()],
        }
    }

    fn word(&self, id: u32) -> (&str, f32) {
        match &self.base {
            Some(b) if (id as usize) < self.first_own() => match self.changed.get(&id) {
                Some(w) => (&w.text, w.cost),
                None => (
                    b.string(Section::Words, Section::WordText, id as usize),
                    b.cost(Section::WordCost, id as usize),
                ),
            },
            _ => {
                let w = &self.words[id as usize - self.first_own()];
                (&w.text, w.cost)
            }
        }
    }

    fn pinyin_cost(&self, key: &str) -> Option<f32> {
        match &self.base {
            Some(b) => b
                .find(
                    Section::PinyinSlots,
                    Section::Pinyin,
                    Section::PinyinText,
                    key,
                )
                .map(|i| b.cost(Section::PinyinCost, i)),
            None => self.pinyin.get(key).copied(),
        }
    }

    fn zh_len(&self) -> usize {
        match &self.base {
            Some(b) => b.len(Section::ZhCost),
            None => self.zh_keys.len(),
        }
    }

    fn zh_target(&self, id: usize) -> (&str, f32) {
        match &self.base {
            Some(b) => (
                b.string(Section::ZhKeys, Section::ZhText, id),
                b.cost(Section::ZhCost, id),
            ),
            None => (&self.zh_keys[id].0, self.zh_keys[id].1),
        }
    }

    /// Ids under hash `h` of a delete index, packed and own rows together in ascending order.
    fn listed<'a>(
        &'a self,
        packed: (Section, Section),
        own: &'a [(u64, u32)],
        h: u64,
    ) -> impl Iterator<Item = u32> + 'a {
        let lo = own.partition_point(|e| e.0 < h);
        let mut own = own[lo..]
            .iter()
            .take_while(move |e| e.0 == h)
            .map(|e| e.1)
            .peekable();
        let mut base = self
            .base
            .iter()
            .flat_map(move |b| b.listed(packed.0, packed.1, h))
            .peekable();
        std::iter::from_fn(move || match (own.peek(), base.peek()) {
            (Some(a), Some(b)) if a < b => own.next(),
            (_, Some(_)) => base.next(),
            _ => own.next(),
        })
    }

    /// Reviewed personal names: they set the spelling and are at least as likely as a common
    /// word. They also become correction targets.
    pub fn add_terms<'a>(&mut self, terms: impl IntoIterator<Item = (&'a str, u32)>) {
        for (text, weight) in terms {
            let key = text.to_ascii_lowercase();
            self.add_named_term(text, &key, weight);
        }
        self.finish_terms();
    }

    /// Personal names with an explicit lowercase input key. Legacy rows use the word itself
    /// as the key; rows such as `C++`/`cpp` or `Claude Code`/`claudecode` share the same path.
    pub fn add_named_terms<'a>(
        &mut self,
        terms: impl IntoIterator<Item = (&'a str, &'a str, u32)>,
    ) {
        for (text, code, weight) in terms {
            self.add_named_term(text, code, weight);
        }
        self.finish_terms();
    }

    fn add_named_term(&mut self, text: &str, key: &str, weight: u32) {
        let cost = self.params.term - (weight as f32).ln().min(3.0);
        let first_own = self.first_own();
        let id = self.find_word(key).unwrap_or_else(|| {
            self.keys.push(key.into());
            self.words.push(Word {
                text: text.into(),
                cost,
            });
            let id = (first_own + self.words.len() - 1) as u32;
            self.index.insert(key.into(), id);
            id
        });
        let word = Word {
            text: text.into(),
            cost: self.word(id).1.min(cost),
        };
        if (id as usize) < first_own {
            self.changed.insert(id, word);
        } else {
            self.words[id as usize - first_own] = word;
        }
        if key.len() >= 4 {
            let mut hashes = Vec::new();
            delete_hashes(key.as_bytes(), &mut hashes);
            self.deletes.extend(hashes.iter().map(|&h| (h, id)));
        }
    }

    fn finish_terms(&mut self) {
        self.deletes.sort_unstable();
        self.deletes.dedup();
    }

    fn is_syllable(&self, s: &str) -> bool {
        self.syllables.contains(s)
    }

    fn word_cost(&self, id: u32, typed_len: usize) -> f32 {
        let (text, cost) = self.word(id);
        let p = &self.params;
        let mut cost = p.en_scale * cost;
        if typed_len <= 2 && !text.bytes().all(|b| b.is_ascii_uppercase()) {
            cost += p.short_word;
        }
        if self.is_syllable(self.word_key(id)) {
            cost += p.syllable_word;
        }
        cost
    }

    /// Dictionary words within edit distance 2 of `s` (1 for short strings), with their cost.
    fn corrections(&self, s: &str, hashes: &mut Vec<u64>, out: &mut Vec<(u32, f32)>) {
        let max = if s.len() >= 7 { 2 } else { 1 };
        hashes.clear();
        delete_hashes(s.as_bytes(), hashes);
        let start = out.len();
        for &h in hashes.iter() {
            for id in self.listed((Section::Deletes, Section::DeleteIds), &self.deletes, h) {
                if out[start..].iter().any(|c| c.0 == id) {
                    continue;
                }
                let key = self.word_key(id);
                let d = osa(s.as_bytes(), key.as_bytes());
                if d >= 1 && d <= max {
                    out.push((
                        id,
                        self.word_cost(id, s.len()) + self.params.typo * d as f32,
                    ));
                }
            }
        }
    }

    /// Chinese word tokens starting at `i`: (end, cost) for 1 to 4 syllable dictionary keys,
    /// plus a lone initial as an expensive abbreviation.
    fn chinese_tokens(&self, input: &str, i: usize, out: &mut Vec<(usize, f32)>) {
        let p = &self.params;
        let mut stack = vec![(i, String::new(), 0usize)];
        while let Some((pos, key, depth)) = stack.pop() {
            for j in pos + 1..=input.len().min(pos + 6) {
                let syl = &input[pos..j];
                if !self.is_syllable(syl) {
                    continue;
                }
                let mut k = key.clone();
                if depth > 0 {
                    k.push('\'');
                }
                k.push_str(syl);
                if let Some(c) = self.pinyin_cost(&k) {
                    out.push((j, p.zh_scale * c));
                }
                if depth < 3 {
                    stack.push((j, k, depth + 1));
                }
            }
        }
        let first = &input[i..i + 1];
        if matches!(first, "i" | "u" | "v") {
            out.push((i + 1, p.stray));
        } else if !self.is_syllable(first) {
            out.push((i + 1, p.initial));
            if matches!(input.get(i..i + 2), Some("zh" | "ch" | "sh")) {
                out.push((i + 2, p.initial));
            }
        }
    }

    /// English tokens starting at `i`: exact words, corrected words and unknown words.
    fn english_tokens(
        &self,
        input: &str,
        i: usize,
        hashes: &mut Vec<u64>,
        out: &mut Vec<(usize, f32, Kind)>,
    ) {
        let p = &self.params;
        let n = input.len();
        let mut fixes = Vec::new();
        // "I" is the only one-letter word kept: no pinyin syllable starts with i.
        if input.as_bytes()[i] == b'i' {
            if let Some(id) = self.find_word("i") {
                out.push((i + 1, self.word_cost(id, 1), Kind::Word(id, false)));
            }
        }
        let (mut a, mut b, mut spelling) = (0, letter(input.as_bytes()[i]), 0.0);
        spelling += self.letters[b];
        for j in i + 2..=n.min(i + 24) {
            let s = &input[i..j];
            let c = letter(input.as_bytes()[j - 1]);
            spelling += self.letters[(a * 27 + b) * 27 + c];
            (a, b) = (b, c);
            if let Some(id) = self.find_word(s) {
                out.push((j, self.word_cost(id, s.len()), Kind::Word(id, false)));
            } else if s.len() >= 4 {
                fixes.clear();
                self.corrections(s, hashes, &mut fixes);
                if let Some(&(id, c)) = fixes.iter().min_by(|a, b| a.1.total_cmp(&b.1)) {
                    out.push((j, c, Kind::Word(id, true)));
                }
            }
            if s.len() >= 3 {
                let end = self.letters[(a * 27 + b) * 27];
                out.push((j, p.oov_base + p.oov_scale * (spelling + end), Kind::Raw));
            }
        }
    }

    /// Best split that contains English, compared with the best all-pinyin reading.
    pub fn split(&self, input: &str) -> Option<Split> {
        self.splits(input, 1).into_iter().next()
    }

    /// For each start position, a bit set of the ends `j` such that `input[i..j]` reads as
    /// whole syllables. Inputs are at most 120 letters (`max_len`), so a u128 holds every end.
    fn whole_syllables(&self, input: &str) -> Vec<u128> {
        let n = input.len();
        let mut whole = vec![0u128; n + 1];
        for i in (0..n).rev() {
            for m in i + 1..=n.min(i + 6) {
                if self.is_syllable(&input[i..m]) {
                    whole[i] |= (1u128 << m) | whole[m];
                }
            }
        }
        whole
    }

    fn zh_key(&self, flat: &str) -> Option<f32> {
        let (mut lo, mut hi) = (0, self.zh_len());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let (key, cost) = self.zh_target(mid);
            match key.cmp(flat) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Some(cost),
            }
        }
        None
    }

    /// Chinese words starting at `i` that undo one slipped key: (end, cost, target id, slip).
    /// Only letters that cannot be read as whole syllables are corrected, unless `zh_real` is
    /// finite; a missing key at the very end is left to the host's own completion.
    fn chinese_fixes(
        &self,
        input: &str,
        i: usize,
        whole: &[u128],
        hashes: &mut Vec<u64>,
        out: &mut Vec<(usize, f32, u32, Slip)>,
    ) {
        let p = &self.params;
        let n = input.len();
        for j in i + 2..=n.min(i + 10) {
            let typed = &input[i..j];
            let readable = whole[i] >> j & 1 == 1;
            let extra = if readable {
                // A real-word slip: only when the typed letters are not a word themselves,
                // unless `zh_word` prices that too.
                if !p.zh_real.is_finite() {
                    continue;
                }
                if self.zh_key(typed).is_some() {
                    if !p.zh_word.is_finite() {
                        continue;
                    }
                    p.zh_real + p.zh_word
                } else {
                    p.zh_real
                }
            } else {
                0.0
            };
            let abbr = if p.zh_abbr != 0.0 && !readable && abbreviated(whole, input, i, j) {
                p.zh_abbr
            } else {
                0.0
            };
            hashes.clear();
            delete_hashes(typed.as_bytes(), hashes);
            let start = out.len();
            for &h in hashes.iter() {
                let packed = (Section::ZhDeletes, Section::ZhDeleteIds);
                for id in self.listed(packed, &self.zh_deletes, h) {
                    let (target, cost) = self.zh_target(id as usize);
                    let Some(kind) = slip(typed.as_bytes(), target.as_bytes()) else {
                        continue;
                    };
                    if kind == Slip::Missing && j == n && target.starts_with(typed) {
                        continue;
                    }
                    let by_kind = match kind {
                        Slip::Near => p.zh_near,
                        Slip::Swap => p.zh_swap,
                        Slip::Double => p.zh_double,
                        Slip::Extra => p.zh_extra,
                        Slip::Missing => p.zh_missing,
                    };
                    // The only unreadable spot: everything before `i` and after `j` reads as
                    // whole syllables, so the missing key closes the one gap in the input.
                    let bound = if kind == Slip::Missing
                        && p.zh_bound != 0.0
                        && !readable
                        && self.stable_sides(whole, i, j, n, p.zh_ctx)
                        // Next to English the gap may be an English word itself ("ui").
                        && (p.zh_ctx <= 0.0 || self.find_word(typed).is_none())
                    {
                        p.zh_bound
                    } else {
                        0.0
                    };
                    let c = p.zh_scale * cost + p.zh_typo + by_kind + extra + bound + abbr;
                    if !c.is_finite() {
                        continue;
                    }
                    if let Some(e) = out[start..].iter_mut().find(|e| e.2 == id) {
                        e.1 = e.1.min(c);
                    } else {
                        out.push((j, c, id, kind));
                    }
                }
            }
        }
    }

    /// Whether the letters around `[i, j)` read as whole syllables: all of them with
    /// `ctx` 0, else at least `ctx` letters on each side unless that side is the edge.
    fn stable_sides(&self, whole: &[u128], i: usize, j: usize, n: usize, ctx: f32) -> bool {
        if ctx <= 0.0 {
            return (i == 0 || whole[0] >> i & 1 == 1) && (j == n || whole[j] >> n & 1 == 1);
        }
        let c = (ctx as usize).clamp(1, 12);
        let left =
            i == 0 || (i >= c && (i.saturating_sub(12)..=i - c).any(|a| whole[a] >> i & 1 == 1));
        let right = j == n || (j + c..=n.min(j + 12)).any(|b| whole[j] >> b & 1 == 1);
        left && right
    }

    /// Up to `k` different splits that contain English, best first. With Chinese typo
    /// correction on, splits that only correct pinyin are offered too.
    pub fn splits(&self, input: &str, k: usize) -> Vec<Split> {
        let n = input.len();
        if n == 0
            || n > self.params.max_len.clamp(1.0, 120.0) as usize
            || k == 0
            || !input.bytes().all(|b| b.is_ascii_lowercase())
        {
            return Vec::new();
        }
        let p = self.params;
        let correcting = p.zh_typo > 0.0 && self.zh_len() > 0;
        let max_fixes = p.zh_fixes.clamp(0.0, 8.0) as u8;
        let whole = if correcting {
            self.whole_syllables(input)
        } else {
            Vec::new()
        };
        // Different slips can lead to the same letters, so keep a few more paths and drop
        // repeated readings at the end.
        let width = if correcting {
            k + 2 + p.zh_width.clamp(0.0, 32.0) as usize
        } else {
            k
        };
        // State per position: [all pinyin so far, pinyin after some English, last token
        // English, all pinyin so far with at least one correction].
        let mut dp: Vec<[Vec<Cell>; 4]> = vec![Default::default(); n + 1];
        dp[0][0].push(Cell {
            cost: 0.0,
            english: 0.0,
            sig: 0,
            back: (0, 0, 0),
            len: 0,
            kind: Kind::Pinyin,
            fixes: 0,
        });
        let (mut zh, mut en, mut hashes) = (Vec::new(), Vec::new(), Vec::new());
        let (mut zfix, mut fixes) = (Vec::new(), Vec::<Fix>::new());
        for i in 0..n {
            if dp[i].iter().all(|c| c.is_empty()) {
                continue;
            }
            zh.clear();
            en.clear();
            zfix.clear();
            self.chinese_tokens(input, i, &mut zh);
            self.english_tokens(input, i, &mut hashes, &mut en);
            if correcting {
                self.chinese_fixes(input, i, &whole, &mut hashes, &mut zfix);
            }
            // Register this position's corrections once; cells refer to them by index.
            let first_fix = fixes.len();
            for &(j, _, id, slip) in &zfix {
                if fixes.len() < u16::MAX as usize {
                    fixes.push(Fix {
                        start: i,
                        end: j,
                        code: self.zh_target(id as usize).0.to_string(),
                        slip,
                    });
                }
            }
            let (done, rest) = dp.split_at_mut(i + 1);
            for (state, cells) in done[i].iter().enumerate() {
                for (rank, from) in cells.iter().enumerate() {
                    let back = (i as u8, state as u8, rank as u8);
                    let switch = if state == 2 { p.switch } else { 0.0 };
                    let to = match state {
                        0 => 0,
                        3 => 3,
                        _ => 1,
                    };
                    for &(j, step) in &zh {
                        let cell = Cell {
                            cost: from.cost + step + switch,
                            english: from.english + switch,
                            sig: from.sig,
                            back,
                            len: (j - i) as u8,
                            kind: Kind::Pinyin,
                            fixes: from.fixes,
                        };
                        keep(&mut rest[j - i - 1][to], cell, width);
                    }
                    if from.fixes < max_fixes {
                        let to = if matches!(state, 0 | 3) { 3 } else { 1 };
                        for (f, &(j, step, id, _)) in zfix.iter().enumerate() {
                            let idx = first_fix + f;
                            if idx >= fixes.len() {
                                break;
                            }
                            let cell = Cell {
                                cost: from.cost + step + switch,
                                english: from.english + switch,
                                sig: fnv(&[
                                    &from.sig.to_le_bytes(),
                                    &[i as u8, j as u8, b'z'],
                                    &id.to_le_bytes(),
                                ]),
                                back,
                                len: (j - i) as u8,
                                kind: Kind::Fix(idx as u16),
                                fixes: from.fixes + 1,
                            };
                            keep(&mut rest[j - i - 1][to], cell, width);
                        }
                    }
                    let switch = if state != 2 && i > 0 { p.switch } else { 0.0 };
                    for &(j, step, kind) in &en {
                        let id = match kind {
                            Kind::Word(id, _) => id,
                            _ => u32::MAX,
                        };
                        let cell = Cell {
                            cost: from.cost + step + switch,
                            english: from.english + step + switch,
                            sig: fnv(&[
                                &from.sig.to_le_bytes(),
                                &[i as u8, j as u8],
                                &id.to_le_bytes(),
                            ]),
                            back,
                            len: (j - i) as u8,
                            kind,
                            fixes: from.fixes,
                        };
                        keep(&mut rest[j - i - 1][2], cell, width);
                    }
                }
            }
        }
        let pinyin = dp[n][0].first().map_or(f32::INFINITY, |c| c.cost);
        let keep_fix = if p.zh_keep.is_finite() {
            p.zh_keep
        } else {
            -p.margin
        };
        let mut ends: Vec<(usize, usize, Cell)> = (1..4)
            .flat_map(|st| dp[n][st].iter().enumerate().map(move |(r, c)| (st, r, *c)))
            // A reading that only corrects pinyin must clearly beat the typed letters: the
            // host already converts those, so a close call is left to it.
            .filter(|(st, _, c)| c.cost - pinyin < if *st == 3 { keep_fix } else { p.secondary })
            .collect();
        ends.sort_by(|a, b| a.2.cost.total_cmp(&b.2.cost));
        let mut out: Vec<Split> = ends
            .into_iter()
            .map(|(state, rank, end)| {
                let mut tokens = Vec::new();
                let (mut pos, mut st, mut rank) = (n, state, rank);
                while pos > 0 {
                    let cell = dp[pos][st][rank];
                    tokens.push((pos - cell.len as usize, pos, cell.kind));
                    let back = cell.back;
                    (pos, st, rank) = (back.0 as usize, back.1 as usize, back.2 as usize);
                }
                tokens.reverse();
                let (pieces, corrected, fixed, used) = self.pieces(input, &tokens, &fixes);
                let margin = end.cost - pinyin;
                Split {
                    pieces,
                    margin,
                    english: end.english,
                    primary: margin < -p.margin,
                    corrected,
                    fixed,
                    fixes: used,
                }
            })
            .collect();
        if correcting {
            let mut seen = HashSet::new();
            out.retain(|s| {
                let reading: Vec<String> = (0..s.pieces.len())
                    .map(|i| match s.pieces[i] {
                        Piece::Pinyin(..) => format!("[{}]", s.code(input, i)),
                        Piece::English(ref w) => w.clone(),
                    })
                    .collect();
                seen.insert(reading.join(" "))
            });
            if p.zh_slots >= 1.0 {
                let mut left = p.zh_slots as usize;
                out.retain(|s| {
                    let only_fix = !s.fixes.is_empty()
                        && !s.pieces.iter().any(|x| matches!(x, Piece::English(_)));
                    if !only_fix {
                        return true;
                    }
                    if left == 0 {
                        return false;
                    }
                    left -= 1;
                    true
                });
            }
        }
        out.truncate(k);
        out
    }

    #[allow(clippy::type_complexity)]
    fn pieces(
        &self,
        input: &str,
        tokens: &[(usize, usize, Kind)],
        fixes: &[Fix],
    ) -> (Vec<Piece>, bool, Vec<(usize, String)>, Vec<Fix>) {
        let mut pieces = Vec::new();
        let mut corrected = false;
        let (mut fixed, mut used) = (Vec::new(), Vec::new());
        // The letters of the open pinyin chunk, and whether any of them were corrected.
        let (mut code, mut dirty) = (String::new(), false);
        let close = |pieces: &Vec<Piece>,
                     code: &mut String,
                     dirty: &mut bool,
                     fixed: &mut Vec<(usize, String)>| {
            if *dirty {
                fixed.push((pieces.len() - 1, std::mem::take(code)));
            }
            code.clear();
            *dirty = false;
        };
        for &(a, b, kind) in tokens {
            match kind {
                Kind::Word(id, fix) => {
                    if matches!(pieces.last(), Some(Piece::Pinyin(..))) {
                        close(&pieces, &mut code, &mut dirty, &mut fixed);
                    }
                    corrected |= fix;
                    pieces.push(Piece::English(self.word(id).0.to_string()));
                }
                Kind::Raw => {
                    if matches!(pieces.last(), Some(Piece::Pinyin(..))) {
                        close(&pieces, &mut code, &mut dirty, &mut fixed);
                    }
                    pieces.push(Piece::English(input[a..b].to_string()));
                }
                Kind::Pinyin | Kind::Fix(_) => {
                    if let Kind::Fix(f) = kind {
                        let fix = &fixes[f as usize];
                        code.push_str(&fix.code);
                        used.push(fix.clone());
                        dirty = true;
                    } else {
                        code.push_str(&input[a..b]);
                    }
                    if let Some(Piece::Pinyin(_, end)) = pieces.last_mut() {
                        *end = b;
                    } else {
                        pieces.push(Piece::Pinyin(a, b));
                    }
                }
            }
        }
        if matches!(pieces.last(), Some(Piece::Pinyin(..))) {
            close(&pieces, &mut code, &mut dirty, &mut fixed);
        }
        (pieces, corrected, fixed, used)
    }
}

/// Whether `input[i..j]` reads as whole syllables and at least one bare initial.
fn abbreviated(whole: &[u128], input: &str, i: usize, j: usize) -> bool {
    const INITIALS: [&str; 23] = [
        "zh", "ch", "sh", "b", "p", "m", "f", "d", "t", "n", "l", "g", "k", "h", "j", "q", "x",
        "r", "z", "c", "s", "y", "w",
    ];
    let b = input.as_bytes();
    // reach[x]: 0 unreachable, 1 by whole syllables only, 2 with an initial.
    let mut reach = [0u8; 11];
    reach[0] = 1;
    for x in i..j {
        let r = reach[x - i];
        if r == 0 {
            continue;
        }
        for y in x + 1..=j {
            if whole[x] >> y & 1 == 1 {
                let t = &mut reach[y - i];
                *t = (*t).max(r);
            }
        }
        for ini in INITIALS {
            let e = x + ini.len();
            if e <= j && &b[x..e] == ini.as_bytes() {
                reach[e - i] = 2;
            }
        }
    }
    reach[j - i] == 2
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg() -> Segmenter {
        let rows = [
            ("check", 5000u64),
            ("test", 8000),
            ("run", 16000),
            ("the", 4_000_000),
            ("Python", 5),
            ("python", 3),
            ("women", 9000),
            ("data", 13000),
            ("configuration", 800),
            ("herd", 500),
            ("I", 600_000),
            ("think", 30_000),
        ];
        let pinyin = [
            ("bang'wo", 50_000u64),
            ("yi'xia", 200_000),
            ("yong", 300_000),
            ("xie", 100_000),
            ("ge", 900_000),
            ("jiao'ben", 20_000),
            ("wo'men", 1_500_000),
            ("qu", 500_000),
            ("chi'fan", 80_000),
            ("zhe'ge", 1_700_000),
            ("you", 1_000_000),
            ("wen'ti", 400_000),
            ("wo", 2_000_000),
            ("chi", 200_000),
            ("fan", 200_000),
            ("zai", 900_000),
        ];
        Segmenter::new(rows, pinyin, Params::default())
    }

    fn english(s: &Split) -> Vec<&str> {
        s.pieces
            .iter()
            .filter_map(|p| {
                if let Piece::English(w) = p {
                    Some(w.as_str())
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn splits_mixed_and_keeps_pinyin() {
        let s = seg().split("bangwocheckyixia").unwrap();
        assert_eq!(
            s.pieces,
            vec![
                Piece::Pinyin(0, 6),
                Piece::English("check".into()),
                Piece::Pinyin(11, 16)
            ]
        );
        assert!(s.primary);
        assert_eq!(
            english(&seg().split("yongpythonxiegejiaoben").unwrap()),
            ["Python"]
        );
        // `women` is valid pinyin, so the English reading may only be a fallback.
        assert!(!seg().split("womenquchifan").is_some_and(|s| s.primary));
    }

    #[test]
    fn corrects_typos_but_leaves_abbreviations_to_pinyin() {
        let s = seg().split("zhegeconfigrationyouwenti").unwrap();
        assert_eq!(english(&s), ["configuration"]);
        assert!(s.corrected && s.primary);
        // Initials must stay with the host's own pinyin candidates.
        for keys in ["wxjf", "womjf"] {
            assert!(!seg().split(keys).is_some_and(|s| s.primary), "{keys}");
        }
        // The typed "i" must not be swallowed by correcting "ithink" to "think".
        assert_eq!(
            english(&seg().split("ithinkwomen").unwrap())[..2],
            ["I", "think"]
        );
        assert_eq!(osa(b"recieve", b"receive"), 1);
        assert_eq!(osa(b"funciton", b"function"), 1);
    }

    fn typo_seg(spec: &str) -> Segmenter {
        let mut rows = vec![("Joan", 900u64), ("API", 4000), ("ini", 300)];
        rows.extend([("python", 3), ("check", 5000)]);
        let pinyin = [
            ("xie", 100_000),
            ("ge", 900_000),
            ("jiao'ben", 20_000),
            ("jiao", 90_000),
            ("ben", 80_000),
            ("ce", 60_000),
            ("yi'xia", 200_000),
            ("zhe'ge", 1_700_000),
            ("yong", 300_000),
            ("hai'shi", 300_000),
            ("you'dian", 100_000),
            ("wo", 2_000_000),
            ("ai", 300_000),
            ("ni", 900_000),
            ("wo'ai'ni", 50_000),
        ];
        let params = Params::default().parse(spec).unwrap();
        Segmenter::new(rows, pinyin, params)
    }

    #[test]
    fn classifies_one_key_slips() {
        assert_eq!(slip(b"joao", b"jiao"), Some(Slip::Near));
        assert_eq!(slip(b"hasihi", b"haishi"), Some(Slip::Swap));
        assert_eq!(slip(b"woaiini", b"woaini"), Some(Slip::Double));
        assert_eq!(slip(b"jiaoben", b"jiaben"), Some(Slip::Extra));
        assert_eq!(slip(b"jaoben", b"jiaoben"), Some(Slip::Missing));
        // Far keys and two edits are not one slip.
        assert_eq!(slip(b"jpao", b"jiao"), None);
        assert_eq!(slip(b"jxao", b"jiao"), None);
        assert_eq!(slip(b"jaobn", b"jiaoben"), None);
    }

    #[test]
    fn chinese_typo_path_is_off_by_default() {
        let s = typo_seg("");
        for keys in ["xiegejoaobence", "hasihiyoudian", "woaiini"] {
            let splits = s.splits(keys, 3);
            assert!(splits.iter().all(|x| x.fixed.is_empty()), "{keys}");
            assert!(!lua_lines(&splits).contains(":x"), "{keys}");
        }
    }

    #[test]
    fn chinese_typo_path_fixes_only_unreadable_windows() {
        let s = typo_seg("zh_typo=12,zh_real=4");
        let fixed = |keys: &str| -> Vec<String> {
            let splits = s.splits(keys, 3);
            splits
                .iter()
                .flat_map(|x| x.fixed.iter().map(|(_, code)| code.clone()))
                .collect()
        };
        assert!(fixed("xiegejoaobence")
            .iter()
            .any(|c| c.contains("jiaoben")));
        assert!(fixed("hasihiyoudian").iter().any(|c| c.contains("haishi")));
        // A field with the fixed code appears only on the corrected chunk.
        let lines = lua_lines(&s.splits("xiegejoaobence", 3));
        assert!(lines.lines().any(|l| l.contains("jiaoben")), "{lines}");
        // Clean pinyin gets no corrected reading at all.
        for keys in ["xiegejiaobence", "haishiyoudian", "woaini", "jiaoben"] {
            assert!(fixed(keys).is_empty(), "{keys}: {:?}", fixed(keys));
        }
    }

    /// R3 data: small pinyin table with real-word neighbours (xue/xie), an abbreviation
    /// case (shu'ju'ku) and a rare word for the target-cost asymmetry.
    fn r3_seg(spec: &str) -> Segmenter {
        let rows = vec![("python", 3u64), ("check", 5000), ("ui", 5000)];
        let pinyin = [
            ("dui", 600_000u64),
            ("xie", 100_000u64),
            ("xue", 90_000),
            ("pin'yin", 60_000),
            ("pin", 30_000),
            ("ying", 40_000),
            ("shu'ju", 300_000),
            ("shu'ju'ku", 40_000),
            ("shu", 200_000),
            ("ming'cheng", 50_000),
            ("cheng", 90_000),
            ("jiao'ben", 20_000),
            ("ce", 60_000),
            ("ban'ben", 80_000),
            ("zhong", 900_000),
            ("ke'yong", 70_000),
            ("wo", 2_000_000),
            ("de", 5_000_000),
            ("mian", 200_000),
            ("nian", 3),
        ];
        Segmenter::new(rows, pinyin, Params::default().parse(spec).unwrap())
    }

    fn windows(s: &Segmenter, input: &str) -> Vec<(usize, usize, String, Slip)> {
        let whole = s.whole_syllables(input);
        let (mut hashes, mut out, mut all) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..input.len() {
            out.clear();
            s.chinese_fixes(input, i, &whole, &mut hashes, &mut out);
            all.extend(
                out.iter()
                    .map(|&(j, _, id, k)| (i, j, s.zh_keys[id as usize].0.to_string(), k)),
            );
        }
        all
    }

    fn has(w: &[(usize, usize, String, Slip)], i: usize, j: usize, code: &str) -> bool {
        w.iter().any(|x| x.0 == i && x.1 == j && x.2 == code)
    }

    #[test]
    fn r3_which_legal_syllables_chinese_fixes_may_fix() {
        // Class 2: "pinying" reads as pin'ying but is not a pinyin word. Fixed only when
        // zh_real is finite.
        assert!(!has(
            &windows(&r3_seg("zh_typo=12"), "pinying"),
            0,
            7,
            "pinyin"
        ));
        assert!(has(
            &windows(&r3_seg("zh_typo=12,zh_real=4"), "pinying"),
            0,
            7,
            "pinyin"
        ));
        // Class 3: "xue" is a word itself, so zh_key(typed) blocks the fix to "xie" even with
        // zh_real finite; only the R3 switch zh_word opens it.
        assert!(!has(
            &windows(&r3_seg("zh_typo=12,zh_real=4"), "xue"),
            0,
            3,
            "xie"
        ));
        assert!(has(
            &windows(&r3_seg("zh_typo=12,zh_real=4,zh_word=0"), "xue"),
            0,
            3,
            "xie"
        ));
        // The protection only covers words cheaper than zh_target_max: a rarer typed word is
        // no longer a target, so it can be "fixed" into a commoner neighbour.
        assert!(!has(
            &windows(&r3_seg("zh_typo=12,zh_real=4"), "nian"),
            0,
            4,
            "mian"
        ));
        let w = windows(&r3_seg("zh_typo=12,zh_real=4,zh_target_max=11"), "nian");
        assert!(r3_seg("zh_typo=12,zh_target_max=11")
            .zh_key("nian")
            .is_none());
        assert!(has(&w, 0, 4, "mian"), "{w:?}");
        // Windows are not aligned to syllables: inside "pinying" a window may start mid-way.
        assert!(windows(&r3_seg("zh_typo=12,zh_real=4"), "pinying")
            .iter()
            .any(|x| x.0 == 1));
        // A missing key at the very end that completes the typed letters is left to the host,
        // the same slip one syllable earlier is offered.
        let s = r3_seg("zh_typo=12");
        assert!(!has(&windows(&s, "jiaobe"), 0, 6, "jiaoben"));
        assert!(has(&windows(&s, "jiaobece"), 0, 6, "jiaoben"));
        // A lone initial used as an abbreviation is unreadable, so an "extra key" fix may
        // swallow it: shu-j-ku (shujuku abbreviated) becomes shuju, dropping the k of ku.
        let w = windows(&s, "shujkumcheng");
        assert!(w.contains(&(0, 6, "shuju".into(), Slip::Extra)), "{w:?}");
    }

    #[test]
    fn r3_switches_are_inert_by_default() {
        let a = r3_seg("zh_typo=12,zh_real=4");
        let b = r3_seg("zh_typo=12,zh_real=4,zh_bound=0,zh_width=0");
        for keys in [
            "bnbenzhongkeyong",
            "pinyingce",
            "shujkumcheng",
            "xuede",
            "wopython",
        ] {
            assert_eq!(
                lua_lines(&a.splits(keys, 3)),
                lua_lines(&b.splits(keys, 3)),
                "{keys}"
            );
        }
        // With Chinese correction off none of them builds an index or changes output.
        let off = r3_seg("zh_bound=-6,zh_keep=4,zh_word=0,zh_width=8");
        assert!(off.zh_keys.is_empty() && off.zh_deletes.is_empty());
        let plain = r3_seg("");
        for keys in ["bnbenzhongkeyong", "pinyingce", "wopython"] {
            assert_eq!(
                lua_lines(&off.splits(keys, 3)),
                lua_lines(&plain.splits(keys, 3))
            );
        }
    }

    #[test]
    fn r3_bound_applies_only_to_the_one_unreadable_gap() {
        // "bnbenzhongkeyong": everything after "bn" reads, so the missing a (banben) gets
        // zh_bound; with a second unreadable spot later it does not.
        let cost = |spec: &str, keys: &str| -> Option<f32> {
            let s = r3_seg(spec);
            let whole = s.whole_syllables(keys);
            let (mut h, mut out) = (Vec::new(), Vec::new());
            s.chinese_fixes(keys, 0, &whole, &mut h, &mut out);
            out.iter()
                .find(|x| &*s.zh_keys[x.2 as usize].0 == "banben")
                .map(|x| x.1)
        };
        let base = cost("zh_typo=12", "bnbenzhongkeyong").unwrap();
        let bound = cost("zh_typo=12,zh_bound=-6", "bnbenzhongkeyong").unwrap();
        assert!((base - bound - 6.0).abs() < 1e-4);
        let far = cost("zh_typo=12,zh_bound=-6", "bnbenzhongkyong").unwrap();
        assert!((far - base).abs() < 1e-4);
        // The corrected reading now becomes the first split.
        let s = r3_seg("zh_typo=12,zh_bound=-6");
        let top = s.split("bnbenzhongkeyong").unwrap();
        assert_eq!(
            top.fixed.first().map(|f| f.1.as_str()),
            Some("banbenzhongkeyong")
        );
    }

    #[test]
    fn r3_context_requires_the_full_minimum_on_either_side() {
        let s = r3_seg("zh_typo=12");
        let left = s.whole_syllables("abnbenwo");
        assert!(s.stable_sides(&left, 1, 6, 8, 1.0));
        assert!(!s.stable_sides(&left, 1, 6, 8, 2.0));
        assert!(!s.stable_sides(&s.whole_syllables("wobnbena"), 2, 7, 8, 2.0));
    }

    #[test]
    fn r3_local_bound_needs_readable_sides_and_skips_english_gaps() {
        // A missing key at `i` with only `zh_ctx` readable letters on each side.
        let cost = |spec: &str, keys: &str, i: usize, code: &str| -> Option<f32> {
            let s = r3_seg(spec);
            let whole = s.whole_syllables(keys);
            let (mut h, mut out) = (Vec::new(), Vec::new());
            s.chinese_fixes(keys, i, &whole, &mut h, &mut out);
            out.iter()
                .find(|x| &*s.zh_keys[x.2 as usize].0 == code)
                .map(|x| x.1)
        };
        // "python wo bnben zhong": the whole input is not pinyin, but the
        // letters next to the gap are, so only the local version applies.
        let keys = "pythonwobnbenzhong";
        let base = cost("zh_typo=12", keys, 8, "banben").unwrap();
        let global = cost("zh_typo=12,zh_bound=-6", keys, 8, "banben").unwrap();
        let local = cost("zh_typo=12,zh_bound=-6,zh_ctx=2", keys, 8, "banben").unwrap();
        assert!((global - base).abs() < 1e-4);
        assert!((base - local - 6.0).abs() < 1e-4);
        // "wouide": the gap "ui" is an English word, so no bonus for "dui".
        let base = cost("zh_typo=12", "wouide", 2, "dui").unwrap();
        let local = cost("zh_typo=12,zh_bound=-6,zh_ctx=2", "wouide", 2, "dui").unwrap();
        assert!((local - base).abs() < 1e-4);
    }

    #[test]
    fn r3_slots_cap_readings_that_only_correct_pinyin() {
        let only_fix = |s: &Split| {
            !s.fixes.is_empty() && !s.pieces.iter().any(|x| matches!(x, Piece::English(_)))
        };
        for keys in ["bnbenzhongkeyong", "wouide", "pinyingxie"] {
            let all = r3_seg("zh_typo=12,zh_real=0,zh_keep=40").splits(keys, 3);
            let capped = r3_seg("zh_typo=12,zh_real=0,zh_keep=40,zh_slots=1").splits(keys, 3);
            assert!(capped.iter().filter(|s| only_fix(s)).count() <= 1, "{keys}");
            // Readings with English are never dropped by the cap.
            let english = |v: &[Split]| v.iter().filter(|s| !only_fix(s)).count();
            assert!(
                english(&capped) >= english(&all).min(capped.len()),
                "{keys}"
            );
        }
    }

    #[test]
    fn personal_terms_generalise_and_set_casing() {
        let mut s = seg();
        s.add_terms([("herdr", 2), ("Qivora", 2)]);
        for (keys, want) in [
            ("wozaiyongherdr", "herdr"),
            ("bangwoqivorayixia", "Qivora"),
            ("zhegeqivroayouwenti", "Qivora"),
        ] {
            assert_eq!(english(&s.split(keys).unwrap()), [want], "{keys}");
        }
        assert!(!s.split("womenquchifan").is_some_and(|s| s.primary));
    }
}
