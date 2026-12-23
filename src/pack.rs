//! The segmenter's word lists as one read-only file (`segment.bin`) that is used in place.
//!
//! An iOS keyboard is killed at about 77 MB of memory, and the lists take over 40 MB once they are
//! parsed. Pages of a mapped file do not count towards that limit. The file is optional: without
//! it, or when it was made from other lists or parameters, the lists are parsed as before.
//! `mixed-query <data-directory> --pack <file>` writes it.
use std::{fs, io, ops::Deref, ops::Range, path::Path};

/// A whole file: mapped on Apple systems, read into memory elsewhere, where an installer must be
/// able to replace the file while the input method is running.
pub(crate) enum Bytes {
    Owned(Vec<u8>),
    #[cfg(target_vendor = "apple")]
    Mapped(memmap2::Mmap),
}

impl Bytes {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        #[cfg(target_vendor = "apple")]
        {
            // SAFETY: the file is part of the signed app. Like Rime's own dictionaries, a copy in
            // the user directory must be replaced as a whole, not rewritten in place.
            let map = unsafe { memmap2::Mmap::map(&fs::File::open(path)?)? };
            Ok(Self::Mapped(map))
        }
        #[cfg(not(target_vendor = "apple"))]
        fs::read(path).map(Self::Owned)
    }
}

impl Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Self::Owned(v) => v,
            #[cfg(target_vendor = "apple")]
            Self::Mapped(m) => m,
        }
    }
}

const MAGIC: &[u8; 8] = b"RFSEG\0\0\x01";

/// What the lists were built from. A file with another origin is not used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Origin {
    /// Sizes of `english.tsv` and `pinyin.tsv`.
    pub sources: [u64; 2],
    /// Bits of the parameters that decide what the lists contain.
    pub params: [u32; 3],
}

impl Origin {
    fn bytes(&self) -> Vec<u8> {
        let sources = self.sources.iter().flat_map(|v| v.to_le_bytes());
        sources
            .chain(self.params.iter().flat_map(|v| v.to_le_bytes()))
            .collect()
    }
}

/// Strings are stored as `count + 1` offsets into the section that follows; a `Slots` section is
/// an open-addressing hash table of `id + 1`.
#[derive(Clone, Copy)]
pub(crate) enum Section {
    Keys,
    KeyText,
    Words,
    WordText,
    WordCost,
    WordSlots,
    Pinyin,
    PinyinText,
    PinyinCost,
    PinyinSlots,
    Deletes,
    DeleteIds,
    Letters,
    ZhKeys,
    ZhText,
    ZhCost,
    ZhDeletes,
    ZhDeleteIds,
}
const SECTIONS: usize = Section::ZhDeleteIds as usize + 1;
const HEAD: usize = MAGIC.len() + 28 + 4 + 16 * SECTIONS;

pub(crate) struct Writer {
    head: Vec<u8>,
    body: Vec<u8>,
    sections: usize,
}

impl Writer {
    pub(crate) fn new(origin: Origin) -> Self {
        let mut head = MAGIC.to_vec();
        head.extend(origin.bytes());
        head.extend([0; 4]);
        Self {
            head,
            body: Vec::new(),
            sections: 0,
        }
    }
    fn section(&mut self, at: Section, bytes: impl IntoIterator<Item = u8>) {
        assert_eq!(at as usize, self.sections, "sections are written in order");
        self.sections += 1;
        let start = self.body.len();
        self.body.extend(bytes);
        for v in [HEAD + start, HEAD + self.body.len()] {
            self.head.extend((v as u64).to_le_bytes());
        }
        self.body.resize(self.body.len().next_multiple_of(8), 0);
    }
    /// Two sections: the offsets at `at`, then the text.
    pub(crate) fn strings(&mut self, at: Section, text: Section, rows: &[&str]) {
        let mut end = 0u32;
        let mut offsets = vec![0];
        offsets.extend(rows.iter().map(|s| {
            end += s.len() as u32;
            end
        }));
        self.numbers(at, offsets);
        self.section(text, rows.iter().flat_map(|s| s.bytes()));
    }
    pub(crate) fn numbers(&mut self, at: Section, rows: impl IntoIterator<Item = u32>) {
        self.section(at, rows.into_iter().flat_map(|v| v.to_le_bytes()));
    }
    pub(crate) fn costs(&mut self, at: Section, rows: impl IntoIterator<Item = f32>) {
        self.numbers(at, rows.into_iter().map(f32::to_bits));
    }
    pub(crate) fn slots(&mut self, at: Section, rows: &[&str]) {
        let mask = (rows.len() * 2).next_power_of_two() - 1;
        let mut slots = vec![0u32; mask + 1];
        for (id, key) in rows.iter().enumerate() {
            let mut i = slot(key, mask);
            while slots[i] != 0 {
                i = (i + 1) & mask;
            }
            slots[i] = id as u32 + 1;
        }
        self.numbers(at, slots);
    }
    /// Two sections: the sorted hashes at `at`, then their ids.
    pub(crate) fn index(&mut self, at: Section, ids: Section, rows: &[(u64, u32)]) {
        self.section(at, rows.iter().flat_map(|r| r.0.to_le_bytes()));
        self.numbers(ids, rows.iter().map(|r| r.1));
    }
    pub(crate) fn finish(mut self) -> Vec<u8> {
        assert_eq!(self.sections, SECTIONS);
        assert_eq!(self.head.len(), HEAD);
        self.head.extend(self.body);
        self.head
    }
}

fn slot(key: &str, mask: usize) -> usize {
    let h = super::segment::fnv(&[key.as_bytes()]);
    (h ^ (h >> 32)) as usize & mask
}

pub(crate) struct Packed {
    data: Bytes,
    at: [Range<usize>; SECTIONS],
}

impl Packed {
    /// `None` when `data` is not a complete file of this version and `origin`.
    pub(crate) fn new(data: Bytes, origin: Origin) -> Option<Self> {
        let own = MAGIC.len() + 28;
        if data.get(..MAGIC.len())? != MAGIC || data.get(MAGIC.len()..own)? != origin.bytes() {
            return None;
        }
        let number = |i: usize| -> Option<usize> {
            let at = own + 4 + i * 8;
            let v = u64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?);
            usize::try_from(v).ok()
        };
        let mut at = [const { 0..0 }; SECTIONS];
        for (i, range) in at.iter_mut().enumerate() {
            *range = number(i * 2)?..number(i * 2 + 1)?;
            data.get(range.clone())?;
        }
        Some(Self { data, at })
    }
    fn section(&self, s: Section) -> &[u8] {
        &self.data[self.at[s as usize].clone()]
    }
    /// How many 32-bit values a section holds.
    pub(crate) fn len(&self, s: Section) -> usize {
        self.at[s as usize].len() / 4
    }
    fn number(&self, s: Section, i: usize) -> u32 {
        u32::from_le_bytes(self.section(s)[i * 4..][..4].try_into().unwrap())
    }
    pub(crate) fn cost(&self, s: Section, i: usize) -> f32 {
        f32::from_bits(self.number(s, i))
    }
    pub(crate) fn string(&self, s: Section, text: Section, i: usize) -> &str {
        let range = self.number(s, i) as usize..self.number(s, i + 1) as usize;
        std::str::from_utf8(&self.section(text)[range]).unwrap_or_default()
    }
    pub(crate) fn find(
        &self,
        slots: Section,
        s: Section,
        text: Section,
        key: &str,
    ) -> Option<usize> {
        let mask = self.len(slots) - 1;
        let mut i = slot(key, mask);
        loop {
            let id = (self.number(slots, i) as usize).checked_sub(1)?;
            if self.string(s, text, id) == key {
                return Some(id);
            }
            i = (i + 1) & mask;
        }
    }
    /// Ids stored under hash `h`, in ascending order.
    pub(crate) fn listed(
        &self,
        s: Section,
        ids: Section,
        h: u64,
    ) -> impl Iterator<Item = u32> + '_ {
        let rows = self.section(s).as_chunks::<8>().0;
        let lo = rows.partition_point(|r| u64::from_le_bytes(*r) < h);
        rows[lo..]
            .iter()
            .take_while(move |r| u64::from_le_bytes(**r) == h)
            .enumerate()
            .map(move |(i, _)| self.number(ids, lo + i))
    }
}
