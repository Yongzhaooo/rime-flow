//! Keeps recordings as test material, only when the user asked for it with `--keep`.
//!
//! One authenticated record contains both the audio and its transcript. Plaintext is
//! produced only by an explicit export to a new directory, never in the archive.
use crate::vault::Vault;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const HEADER: &str = "file\tseconds\toutcome\trecognized\tspoken\n";
type Pending = (u64, Vec<f32>, String, String);

pub struct Recording {
    pub id: u64,
    samples: Vec<f32>,
    recognized: String,
    spoken: String,
    outcome: String,
}

pub struct Keeper {
    directory: PathBuf,
    vault: OnceLock<Vault>,
    /// The candidate on screen, until the user accepts or rejects it.
    waiting: Mutex<Option<Pending>>,
}

impl Keeper {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            vault: OnceLock::new(),
            waiting: Mutex::default(),
        }
    }

    pub fn offer(&self, id: u64, samples: Vec<f32>, recognized: &str, displayed: &str) {
        *self.waiting.lock().unwrap() =
            Some((id, samples, recognized.to_owned(), displayed.to_owned()));
    }

    pub fn settle(&self, id: u64, outcome: &str, sent: &str) -> Option<Recording> {
        let (_, samples, recognized, displayed) = self
            .waiting
            .lock()
            .unwrap()
            .take_if(|(offered, ..)| *offered == id)?;
        Some(Recording {
            id,
            samples,
            recognized,
            outcome: outcome.to_owned(),
            spoken: if sent == displayed {
                String::new()
            } else {
                sent.to_owned()
            },
        })
    }

    pub fn save(&self, record: Recording) -> io::Result<()> {
        let Recording {
            id,
            samples,
            recognized,
            spoken,
            outcome,
        } = record;
        let mut directory = DirBuilder::new();
        directory.recursive(true);
        #[cfg(unix)]
        directory.mode(0o700);
        directory.create(&self.directory)?;
        if self.vault.get().is_none() {
            let _ = self.vault.set(Vault::load(&self.directory, true)?);
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?;
        let stem = format!("{}-{}-{id}", now.as_nanos(), std::process::id());
        let seconds = samples.len() as f32 / 16_000.0;
        let line = format!("{stem}.wav\t{seconds:.1}\t{outcome}\t{recognized}\t{spoken}\n");
        let mut record = wav(&samples, line.len());
        record.extend_from_slice(line.as_bytes());
        let encrypted = self.vault.get().unwrap().seal(record)?;
        let tmp = self.directory.join(format!("{stem}.tmp"));
        write_private(&tmp, &encrypted)?;
        std::fs::rename(&tmp, self.directory.join(format!("{stem}.rfv"))).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }
}

/// Export never writes through an existing path, and never touches old WAV/TSV files.
pub fn export(source: &Path, target: &Path) -> io::Result<()> {
    let vault = Vault::load(source, false)?;
    export_with(&vault, source, target)
}

fn export_with(vault: &Vault, source: &Path, target: &Path) -> io::Result<()> {
    let mut records = Vec::new();
    for entry in source.read_dir()? {
        let entry = entry?;
        if entry.file_type()?.is_file() && entry.path().extension().is_some_and(|ext| ext == "rfv")
        {
            records.push(entry.path());
        }
    }
    if records.is_empty() {
        return Err(io::ErrorKind::NotFound.into());
    }
    records.sort();
    #[cfg(unix)]
    DirBuilder::new().mode(0o700).create(target)?;
    #[cfg(windows)]
    std::fs::create_dir(target)?;
    let mut list = private(&target.join("recordings.tsv"))?;
    list.write_all(HEADER.as_bytes())?;
    for path in records {
        let record = vault.open(std::fs::read(&path)?)?;
        let size = record.get(40..44).ok_or(io::ErrorKind::InvalidData)?;
        let length = u32::from_le_bytes(size.try_into().unwrap()) as usize;
        let line = record
            .get(44 + length..)
            .ok_or(io::ErrorKind::InvalidData)?;
        let name = path.with_extension("wav");
        let name = name
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(io::ErrorKind::InvalidData)?;
        if line.split(|&b| b == b'\t').next() != Some(name.as_bytes()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        private(&target.join(name))?.write_all(&record[..44 + length])?;
        list.write_all(line)?;
    }
    Ok(())
}

/// Write a new owner-only file to disk. A failed write, such as on a full disk, leaves no file.
pub fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = private(path)?;
    let written = file.write_all(data).and_then(|()| file.sync_all());
    drop(file); // Windows cannot remove an open file
    written.inspect_err(|_| {
        let _ = std::fs::remove_file(path);
    })
}

/// The Windows profile directory supplies the ACL; on Unix request owner-only files.
fn private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    options.mode(0o600);
    options.open(path)
}

fn wav(samples: &[f32], metadata: usize) -> Vec<u8> {
    let size = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + size as usize + metadata + 28); // GCM tag and nonce
    out.extend(b"RIFF");
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1, 0, 1, 0]); // PCM, one channel
    out.extend(16_000u32.to_le_bytes());
    out.extend(32_000u32.to_le_bytes());
    out.extend([2, 0, 16, 0]); // two bytes per sample
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    for sample in samples {
        out.extend(((sample * 32768.0) as i16).to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn missing_or_invalid_key_id_never_replaces_the_key_or_writes_plaintext() {
        let dir = std::env::temp_dir().join(format!("keep-locked-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let old = dir.join("old.rfv");
        let data = Vault::ephemeral().seal(b"old recording".to_vec()).unwrap();
        std::fs::write(&old, &data).unwrap();
        let key = dir.join(".voice-key-id");
        for invalid in [false, true] {
            if invalid {
                std::fs::write(&key, b"corrupt").unwrap();
            }
            // Neither case requires a real keyring. Reopening must not mint a replacement key.
            let keeper = Keeper::new(dir.clone());
            keeper.offer(1, vec![0.25], "synthetic transcript", "sample");
            let record = keeper.settle(1, "accept", "sample").unwrap();
            assert!(keeper.save(record).is_err());
            assert!(export(&dir, &dir.join("export")).is_err());
            assert_eq!(std::fs::read(&old).unwrap(), data);
            assert_eq!(dir.read_dir().unwrap().count(), 1 + usize::from(invalid));
            if invalid {
                assert_eq!(std::fs::read(&key).unwrap(), b"corrupt");
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Runs `full_disk_child` again in a process that cannot write to any file, with a stand-in
    /// for `secret-tool`, then checks that the directory is as usable as before.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_disk_leaves_nothing_behind() {
        use std::process::Command;
        let root = std::env::temp_dir().join(format!("keep-full-{}", std::process::id()));
        let (bin, archive) = (root.join("bin"), root.join("archive"));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir(&archive).unwrap();
        let tool = bin.join("secret-tool");
        // The vault reads a new key back, so the stand-in must return what it was given. It keeps
        // the key as a symlink target, because the limit below stops it writing to a file too.
        let script = "#!/bin/sh\nif [ \"$1\" = lookup ]; then exec readlink \"$0.key\"; fi\n\
                      read -r key || :\nexec ln -sfn \"$key\" \"$0.key\"\n";
        std::fs::write(&tool, script).unwrap();
        std::fs::set_permissions(&tool, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .unwrap();
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        let run = |setup: &str, expected: &str| {
            let out = Command::new("sh")
                .args(["-c", &format!("{setup} exec \"$0\" \"$@\"")])
                .arg(std::env::current_exe().unwrap())
                .args(["--exact", "keep::tests::full_disk_child", "--ignored"])
                .env("PATH", &path)
                .env("KEEP_TEST_ARCHIVE", &archive)
                .env("KEEP_TEST_EXPECTED", expected)
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "{text}");
            assert!(text.contains("1 passed"), "{text}");
        };
        let files = || archive.read_dir().unwrap().count();
        // With SIGXFSZ ignored, a write over the limit is an ordinary error.
        let full = "trap '' XFSZ; ulimit -f 0;";
        run(full, "fail"); // the key identifier
        assert_eq!(files(), 0);
        run("", "save"); // recording works again: identifier and one record
        assert_eq!(files(), 2);
        run(full, "fail"); // the record
        assert_eq!(files(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "started by a_full_disk_leaves_nothing_behind"]
    fn full_disk_child() {
        let Some(archive) = std::env::var_os("KEEP_TEST_ARCHIVE") else {
            return;
        };
        let keeper = Keeper::new(archive.into());
        keeper.offer(1, vec![0.5], "hi", "hi");
        let saved = keeper.save(keeper.settle(1, "accept", "hi").unwrap());
        let expected = std::env::var("KEEP_TEST_EXPECTED").unwrap();
        if expected == "save" {
            assert!(saved.is_ok(), "{saved:?}");
        } else {
            // Any other error, such as a missing key, would not have reached the disk.
            let error = saved.unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::FileTooLarge, "{error:?}");
        }
    }

    #[test]
    fn writes_only_the_settled_result() {
        let directory = std::env::temp_dir().join(format!("keep-test-{}", std::process::id()));
        let keeper = Keeper::new(directory.clone());
        keeper.offer(7, vec![0.5, -1.0], "嗯，你好 hi", "你好 hi");
        assert!(keeper.settle(6, "accept", "").is_none());
        assert!(!directory.exists());
        #[cfg(unix)]
        assert!(keeper.vault.set(Vault::ephemeral()).is_ok());
        keeper
            .save(keeper.settle(7, "accept", "你好 hi").unwrap())
            .unwrap();
        assert!(keeper.settle(7, "reject", "").is_none());
        let path = directory
            .read_dir()
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(path.extension().unwrap(), "rfv");
        let data = std::fs::read(&path).unwrap();
        assert!(!data.windows(4).any(|s| s == b"RIFF"));
        assert!(!data.windows("你好".len()).any(|s| s == "你好".as_bytes()));
        let exported = directory.join("out");
        let vault = keeper.vault.get().unwrap();
        export_with(vault, &directory, &exported).unwrap();
        assert!(export_with(vault, &directory, &exported).is_err());
        let list = std::fs::read_to_string(exported.join("recordings.tsv")).unwrap();
        let line = list.strip_prefix(HEADER).unwrap();
        let (name, rest) = line.split_once('\t').unwrap();
        assert_eq!(rest, "0.0\taccept\t嗯，你好 hi\t\n");
        let audio = std::fs::read(exported.join(name)).unwrap();
        assert_eq!(audio[40..], [4, 0, 0, 0, 0, 0x40, 0, 0x80]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| p.metadata().unwrap().permissions().mode() & 0o777;
            assert_eq!(
                (mode(&directory), mode(&exported.join(name))),
                (0o700, 0o600)
            );
        }
        #[cfg(unix)]
        assert!(Vault::ephemeral().open(data.clone()).is_err());
        let mut damaged = data;
        damaged[0] ^= 1;
        std::fs::write(&path, damaged).unwrap();
        let invalid = directory.join("damaged");
        assert!(export_with(vault, &directory, &invalid).is_err());
        assert!(!invalid.join(name).exists());
        std::fs::remove_dir_all(directory).unwrap();
    }
}
