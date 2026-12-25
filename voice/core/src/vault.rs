//! Local voice archives only. No UI, device or keyring access on the frame path.
use std::io;
use std::path::Path;

const PURPOSE: &[u8] = b"rime-flow/recording/v1";

#[cfg(windows)]
#[path = "../../../src/windows_dpapi.rs"]
mod dpapi;

#[cfg(windows)]
pub struct Vault;

#[cfg(windows)]
impl Vault {
    pub fn load(_: &Path, _: bool) -> io::Result<Self> {
        Ok(Self)
    }
    pub fn seal(&self, data: Vec<u8>) -> io::Result<Vec<u8>> {
        dpapi::protect(&data, PURPOSE)
    }
    pub fn open(&self, data: Vec<u8>) -> io::Result<Vec<u8>> {
        dpapi::unprotect(&data, PURPOSE)
    }
}

#[cfg(unix)]
pub use linux::Vault;

#[cfg(unix)]
mod linux {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};
    use ring::{
        aead,
        rand::{SecureRandom, SystemRandom},
    };
    use std::{
        fs,
        io::Write,
        process::{Command, Stdio},
    };
    use zeroize::Zeroizing;

    pub struct Vault(aead::LessSafeKey);

    fn unavailable() -> io::Error {
        io::Error::other("recording key unavailable or invalid")
    }

    fn random<const N: usize>() -> io::Result<[u8; N]> {
        let mut bytes = [0; N];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| unavailable())?;
        Ok(bytes)
    }

    /// Puts the base64 key in the desktop keyring; the secret goes through a pipe, never argv.
    #[cfg(not(target_os = "macos"))]
    fn store(id: &str, encoded: &str) -> io::Result<()> {
        let mut child = Command::new("secret-tool")
            .args([
                "store",
                "--label=Rime Flow recordings",
                "application",
                "rime-flow",
                "archive",
                id,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let written = child.stdin.take().unwrap().write_all(encoded.as_bytes());
        if !child.wait()?.success() || written.is_err() {
            return Err(unavailable());
        }
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    fn lookup(id: &str) -> io::Result<Zeroizing<Vec<u8>>> {
        let result = Command::new("secret-tool")
            .args(["lookup", "application", "rime-flow", "archive", id])
            .output()?;
        let mut secret = Zeroizing::new(result.stdout);
        if !result.status.success() {
            return Err(unavailable());
        }
        let end = secret.trim_ascii_end().len();
        secret.truncate(end);
        Ok(secret)
    }

    /// macOS: the login keychain, through `security`. Its interactive mode reads the command
    /// from stdin, so the secret stays out of argv; the item then trusts `/usr/bin/security`,
    /// which a rebuilt, re-signed app does not change.
    #[cfg(target_os = "macos")]
    const SECURITY: &str = "/usr/bin/security";
    #[cfg(target_os = "macos")]
    const SERVICE: &str = "rime-flow-recordings";

    #[cfg(target_os = "macos")]
    fn store(id: &str, encoded: &str) -> io::Result<()> {
        let mut child = Command::new(SECURITY)
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        // Both the id (hex) and the key (base64) are free of spaces and quotes.
        let line = Zeroizing::new(format!(
            "add-generic-password -s {SERVICE} -a {id} -l \"Rime Flow recordings\" -w {encoded}\n"
        ));
        let written = child.stdin.take().unwrap().write_all(line.as_bytes());
        if !child.wait()?.success() || written.is_err() {
            return Err(unavailable());
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn lookup(id: &str) -> io::Result<Zeroizing<Vec<u8>>> {
        let result = Command::new(SECURITY)
            .args(["find-generic-password", "-s", SERVICE, "-a", id, "-w"])
            .stderr(Stdio::null())
            .output()?;
        let mut secret = Zeroizing::new(result.stdout);
        if !result.status.success() {
            return Err(unavailable());
        }
        let end = secret.trim_ascii_end().len();
        secret.truncate(end);
        Ok(secret)
    }

    // A directory holds only an opaque identifier. Never replace an unavailable secret
    // with a new one: doing that would strand every previously saved utterance.
    fn key_id(directory: &Path, create: bool) -> io::Result<String> {
        let path = directory.join(".voice-key-id");
        if create && !path.try_exists()? {
            for entry in fs::read_dir(directory)? {
                if entry?.path().extension().is_some_and(|ext| ext == "rfv") {
                    return Err(unavailable());
                }
            }
            let id = format!("{:032x}", u128::from_le_bytes(random()?));
            let key = Zeroizing::new(random::<32>()?);
            let encoded = Zeroizing::new(STANDARD.encode(&key[..]));
            if store(&id, &encoded).is_err() || lookup(&id)?.as_slice() != encoded.as_bytes() {
                return Err(unavailable());
            }
            use std::os::unix::fs::OpenOptionsExt;
            let mut file = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&path)?;
            file.write_all(id.as_bytes())?;
            file.sync_all()?;
        }
        let id = fs::read_to_string(path)?;
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(unavailable());
        }
        Ok(id)
    }

    impl Vault {
        pub fn load(directory: &Path, create: bool) -> io::Result<Self> {
            let id = key_id(directory, create)?;
            let encoded = lookup(&id)?;
            let key = Zeroizing::new(
                STANDARD
                    .decode(encoded.as_slice())
                    .map_err(|_| unavailable())?,
            );
            Self::new(&key)
        }

        pub(super) fn new(bytes: &[u8]) -> io::Result<Self> {
            let key =
                aead::UnboundKey::new(&aead::AES_256_GCM, bytes).map_err(|_| unavailable())?;
            Ok(Self(aead::LessSafeKey::new(key)))
        }

        pub fn seal(&self, mut data: Vec<u8>) -> io::Result<Vec<u8>> {
            let nonce = random()?;
            self.0
                .seal_in_place_append_tag(
                    aead::Nonce::assume_unique_for_key(nonce),
                    aead::Aad::from(PURPOSE),
                    &mut data,
                )
                .map_err(|_| unavailable())?;
            data.extend_from_slice(&nonce);
            Ok(data)
        }

        pub fn open(&self, mut data: Vec<u8>) -> io::Result<Vec<u8>> {
            let offset = data
                .len()
                .checked_sub(aead::NONCE_LEN)
                .ok_or_else(unavailable)?;
            let nonce = aead::Nonce::try_assume_unique_for_key(&data[offset..])
                .map_err(|_| unavailable())?;
            let plain = self
                .0
                .open_in_place(nonce, aead::Aad::from(PURPOSE), &mut data[..offset])
                .map_err(|_| unavailable())?;
            let length = plain.len();
            data.truncate(length);
            Ok(data)
        }
    }
}

#[cfg(all(test, unix))]
impl Vault {
    pub fn ephemeral() -> Self {
        use ring::rand::{SecureRandom, SystemRandom};
        let mut bytes = [0; 32];
        SystemRandom::new().fill(&mut bytes).unwrap();
        Self::new(&bytes).unwrap()
    }
}
