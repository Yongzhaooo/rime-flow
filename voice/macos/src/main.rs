//! macOS voice agent. Run from "Rime Flow Voice.app" by launchd; see macos/README.md.
//!
//!   rime-flow-voice-macos --core PATH --model DIR [--rime DIR] [--keep DIR] [--socket PATH]
//!
//! It starts the speech core at once, so that the model is loaded before the first key, and
//! answers one client at a time on a socket that only the current user can open.
mod agent;
#[path = "../../windows/src/rime.rs"]
#[allow(dead_code)] // the file exchange is Windows' transport
mod rime;
#[path = "../../windows/src/session.rs"]
mod session;

use agent::{Agent, Core};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::Duration;

/// A request is a key name or `focus`; anything longer is not from the plugin.
const MAX_REQUEST: usize = 256;

struct Process {
    command: Command,
    child: Option<(Child, ChildStdin)>,
    lines: Option<Receiver<Option<String>>>,
}

impl Process {
    fn new(command: Command) -> Self {
        Self {
            command,
            child: None,
            lines: None,
        }
    }
}

impl Core for Process {
    fn ensure(&mut self) -> Result<(), String> {
        if let Some((child, _)) = &mut self.child {
            if child.try_wait().ok().flatten().is_none() {
                return Ok(());
            }
        }
        let mut child = self
            .command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("语音核心无法启动（{}）", e.kind()))?;
        let (stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(Some(line)).is_err() {
                    return;
                }
            }
            let _ = tx.send(None);
        });
        self.child = Some((child, stdin));
        self.lines = Some(rx);
        Ok(())
    }

    fn send(&mut self, line: &str) {
        if let Some((_, stdin)) = &mut self.child {
            let _ = writeln!(stdin, "{line}").and_then(|()| stdin.flush());
        }
    }

    fn recv(&mut self, timeout: Duration) -> Option<Option<String>> {
        let lines = self.lines.as_ref()?;
        let line = if timeout.is_zero() {
            lines.try_recv().ok()?
        } else {
            match lines.recv_timeout(timeout) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => return None,
                Err(RecvTimeoutError::Disconnected) => None,
            }
        };
        if line.is_none() {
            self.lines = None; // reported once; the next session starts a new core
        }
        Some(line)
    }
}

extern "C" {
    fn getpeereid(socket: i32, uid: *mut u32, gid: *mut u32) -> i32;
    fn getuid() -> u32;
}

/// Only processes of the same user may drive the microphone.
fn same_user(stream: &UnixStream) -> bool {
    let (mut uid, mut gid) = (u32::MAX, u32::MAX);
    // SAFETY: plain out-parameters on a live socket.
    unsafe { getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) == 0 && uid == getuid() }
}

fn listen(path: &Path) -> std::io::Result<UnixListener> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    if UnixStream::connect(path).is_ok() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            "another agent is running",
        ));
    }
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

fn serve<C: Core>(agent: &mut Agent<C>, stream: UnixStream) {
    let Ok(mut out) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        match (&mut reader)
            .take(MAX_REQUEST as u64 + 1)
            .read_line(&mut line)
        {
            Ok(0) | Err(_) => break,
            Ok(n) if n > MAX_REQUEST => break,
            Ok(_) => {}
        }
        let answer = agent.handle(line.trim_end_matches(['\r', '\n']));
        if out.write_all(answer.as_bytes()).is_err() {
            break;
        }
    }
    // A plugin that went away cannot confirm anything.
    agent.handle("focus");
}

fn default_socket() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    home.join("Library/Application Support/rime-flow/voice/agent.sock")
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut core, mut model, mut rime, mut keep) = (None, None, None, None);
    let mut socket = default_socket();
    while let Some(flag) = args.next() {
        let value = args.next().map(PathBuf::from);
        match (flag.as_str(), value) {
            ("--core", Some(v)) => core = Some(v),
            ("--model", Some(v)) => model = Some(v),
            ("--rime", Some(v)) => rime = Some(v),
            ("--keep", Some(v)) => keep = Some(v),
            ("--socket", Some(v)) => socket = v,
            _ => {
                eprintln!("usage: rime-flow-voice-macos --core PATH --model DIR [--rime DIR] [--keep DIR] [--socket PATH]");
                std::process::exit(2);
            }
        }
    }
    let (Some(core), Some(model)) = (core, model) else {
        eprintln!("--core and --model are required");
        std::process::exit(2);
    };
    let mut command = Command::new(core);
    command.arg("--model").arg(model);
    if let Some(rime) = rime {
        command.arg("--rime").arg(rime);
    }
    // Saves every confirmed or rejected sentence with its audio, encrypted; see voice/README.md.
    if let Some(keep) = keep {
        command.arg("--keep").arg(keep);
    }
    let mut process = Process::new(command);
    if let Err(reason) = process.ensure() {
        eprintln!("{reason}");
    }
    let listener = listen(&socket).unwrap_or_else(|e| {
        eprintln!("cannot listen on {}: {e}", socket.display());
        std::process::exit(1);
    });
    let mut agent = Agent::new(process);
    for stream in listener.incoming().flatten() {
        if same_user(&stream) {
            serve(&mut agent, stream);
        }
    }
}
