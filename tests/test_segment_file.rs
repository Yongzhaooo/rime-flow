//! `segment.bin` stands in for the word lists it was made from, and only for those.
use rime_mixed_input::{load_host_segmenter, pack_lists, segment::Piece};
use std::{fs, path::PathBuf};

const ENGLISH: &str = "check\t5000\nmerge\t4000\nthe\t4000000\nserver\t900\nMySQL\t3000\n\
    configuration\t800\nI\t600000\nrun\t16000\nwomen\t9000\nvite\t11\n";
const PINYIN: &str = "bang'wo\t50000\nyi'xia\t200000\nwo'men\t1500000\nqu\t500000\nwo\t2000000\n\
    chi'fan\t80000\ngong'yuan\t90000\nshi'yong\t900000\ngou'jian\t200000\nzai\t900000\nde\t9000000\n\
    pao'bu\t60000\nhen\t2000000\nhao\t2000000\n";
const PARAMS: &str = include_str!("../data/segment.params");

const INPUTS: &[&str] = &[
    "bangwocheckyixia",
    "bangwochekcyixia",
    "womenquchifan",
    "womenqucihfan",
    "wozaigognyuanpaobu",
    "shiyongvitegoujian",
    "shiyongqivoragoujian",
    "mysqldeconfiguratoinhenhao",
    "iwomende",
    "mregeyixia",
    "zzzzzz",
];

struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("rime-flow-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        let dir = Self(dir);
        dir.write("english.tsv", ENGLISH);
        dir.write("pinyin.tsv", PINYIN);
        dir.write("segment.params", PARAMS);
        dir
    }
    fn write(&self, name: &str, text: impl AsRef<[u8]>) {
        fs::write(self.0.join(name), text).unwrap();
    }
    fn packed(self) -> Self {
        self.write("segment.bin", pack_lists(&self.0).unwrap());
        self
    }
    /// Everything the host sees: several splits per input with their cost, margin and slips.
    fn results(&self) -> Vec<String> {
        let seg = load_host_segmenter(&self.0).unwrap();
        INPUTS
            .iter()
            .map(|input| format!("{:?}", seg.splits(input, 4)))
            .collect()
    }
    fn first(&self, input: &str) -> Vec<Piece> {
        let seg = load_host_segmenter(&self.0).unwrap();
        seg.splits(input, 1).remove(0).pieces
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn english(word: &str) -> Vec<Piece> {
    vec![
        Piece::Pinyin(0, 6),
        Piece::English(word.into()),
        Piece::Pinyin(11, 16),
    ]
}

#[test]
fn same_results_as_the_lists() {
    let parsed = Dir::new("parsed");
    assert_eq!(parsed.first("bangwocheckyixia"), english("check"));
    assert_eq!(Dir::new("packed").packed().results(), parsed.results());
}

#[test]
fn same_results_with_personal_terms() {
    // A new word, a new spelling for a packed word, and a word one slip away from a packed one.
    let terms = "Qivora\tqivora\t5\nCheck\tcheck\t9\nmergo\tmergo\t3\n";
    let parsed = Dir::new("terms-parsed");
    let plain = parsed.results();
    parsed.write("terms.tsv", terms);
    let packed = Dir::new("terms-packed").packed();
    packed.write("terms.tsv", terms);
    assert_eq!(packed.first("bangwocheckyixia"), english("Check"));
    assert_eq!(packed.results(), parsed.results());
    assert_ne!(packed.results(), plain);
}

#[test]
fn the_file_is_used_while_the_lists_keep_their_size() {
    let dir = Dir::new("used").packed();
    dir.write("english.tsv", ENGLISH.replace("check", "zzzzz"));
    assert_eq!(dir.first("bangwocheckyixia"), english("check"));
}

#[test]
fn other_lists_or_parameters_are_parsed_again() {
    let dir = Dir::new("lists").packed();
    dir.write("english.tsv", ENGLISH.replace("check\t5000\n", ""));
    let expected = Dir::new("lists-parsed");
    expected.write("english.tsv", ENGLISH.replace("check\t5000\n", ""));
    assert_eq!(dir.results(), expected.results());

    let dir = Dir::new("params").packed();
    dir.write("segment.params", "correct_max_cost=1");
    let expected = Dir::new("params-parsed");
    let before = expected.results();
    expected.write("segment.params", "correct_max_cost=1");
    assert_eq!(dir.results(), expected.results());
    assert_ne!(dir.results(), before);
}

#[test]
fn a_damaged_file_is_ignored() {
    let expected = Dir::new("whole").results();
    let good = pack_lists(&Dir::new("source").0).unwrap();
    let mut other_version = good.clone();
    other_version[7] += 1;
    for (name, bytes) in [
        ("empty", &[][..]),
        ("head", &good[..60]),
        ("half", &good[..good.len() / 2]),
        ("version", &other_version),
    ] {
        let dir = Dir::new(name);
        dir.write("segment.bin", bytes);
        assert_eq!(dir.results(), expected, "{name}");
    }
}
