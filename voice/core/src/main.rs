//! Protocol, one message per line, fields separated by tabs:
//!
//! in:  `start ID`, `stop ID` (key released), `cancel ID`,
//!      `accept ID TEXT`, `reject ID` (what became of a `final`; only matters with `--keep`)
//! out: `ready`, `recording ID`, `partial ID TEXT`, `editable ID 0|1` (before `final` if
//!      normalization crossed the original 20-code-point boundary; 0 English only, 1 all words),
//!      `final ID TEXT`,
//!      `choices ID PIECE...` (the same text in pieces; replacements follow each after U+001F),
//!      `error ID REASON` (ID 0 is the process itself), `save_error ID REASON` (decision stands)
//!
//! A cancelled ID gets no further `partial` or `final`. Closing stdin ends the process. The
//! microphone is open only between `start` and the end of that utterance.
mod asr;
mod bpe;
mod clean;
mod diag;
mod enhance;
mod keep;
mod mic;
mod names;
mod revise;
mod tail;
mod terms;
mod vault;

use asr::{Asr, Options};
use enhance::{Mode, Split};
use keep::Keeper;
use mic::Mic;
use revise::{Lexicon, Piece};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use tail::{Tail, FRAME};

/// A key that never comes up must not record for ever.
const MAX_SECONDS: usize = 300;

fn say(kind: &str, id: u64, text: &str) {
    let mut out = std::io::stdout().lock();
    let sent = writeln!(out, "{kind}\t{id}\t{text}").and_then(|()| out.flush());
    if sent.is_err() {
        std::process::exit(0); // the frontend is gone
    }
}

#[derive(Default)]
struct Flags {
    released: AtomicBool,
    released_at: OnceLock<Instant>,
    cancelled: AtomicBool,
}

struct Session {
    id: u64,
    flags: Arc<Flags>,
    audio: Receiver<Chunk>,
}

/// Audio for recognition and, when that was cleaned and recordings are kept, the microphone's
/// own: a saved recording can then be replayed with any other cleanup.
struct Chunk {
    heard: Vec<f32>,
    raw: Option<Vec<f32>>,
}

fn record(
    id: u64,
    flags: &Flags,
    audio: &Sender<Chunk>,
    enhance: Mode,
    keep_raw: bool,
) -> Result<(), String> {
    let asked = Instant::now();
    let mut source = Mic::open()?;
    let mut frame = [0f32; FRAME];
    let mut tail = Tail::default();
    let mut first = None;
    let mut frames = 0u64;
    let mut split = Split::new(enhance);
    for n in 0..MAX_SECONDS * 50 {
        source.read(&mut frame)?;
        if flags.cancelled.load(Relaxed) {
            return Ok(());
        }
        if n == 0 {
            first = Some(Instant::now());
            say("recording", id, "");
        }
        frames += 1;
        let (heard, detector) = split.split(&frame);
        // The end of speech is found on cleaned audio, so steady noise does not hold it open.
        tail.push(&detector);
        let raw = (keep_raw && enhance == Mode::Denoise).then(|| frame.to_vec());
        let chunk = Chunk {
            heard: heard.into_owned(),
            raw,
        };
        if audio.send(chunk).is_err() || (flags.released.load(Relaxed) && tail.finished()) {
            break;
        }
    }
    // Audio the device dropped shows as wall time the frames do not cover; speech before
    // `open_ms` was never heard.
    if let Some(first) = first {
        diag::note(
            "audio",
            &[
                ("open_ms", first.duration_since(asked).as_millis() as u64),
                ("wall_ms", first.elapsed().as_millis() as u64 + 20),
                ("frames_ms", frames * 20),
            ],
        );
    }
    Ok(())
}

fn recognize(asr: &Asr, session: &Session, keeper: Option<&Keeper>, lexicon: &Lexicon) {
    let cancelled = || session.flags.cancelled.load(Relaxed);
    let mut utterance = asr.start();
    let mut shown = String::new();
    let mut heard = Vec::new();
    let mut length = 0;
    while let Ok(first) = session.audio.recv() {
        if cancelled() {
            return;
        }
        // Catch up in one step when audio piled up, for example while the model was loading.
        let mut samples = Vec::new();
        for chunk in std::iter::once(first).chain(session.audio.try_iter()) {
            if keeper.is_some() {
                heard.extend_from_slice(chunk.raw.as_deref().unwrap_or(&chunk.heard));
            }
            samples.extend(chunk.heard);
        }
        length += samples.len();
        if utterance.accept(&samples) {
            let text = utterance.text();
            if text != shown && !cancelled() {
                say("partial", session.id, &text);
                shown = text;
            }
        }
    }
    if let Some(recognized) = utterance.finish(cancelled).filter(|_| !cancelled()) {
        let terms = asr.terms();
        let text = names::write(&clean::candidate(&recognized), &terms);
        // Before the answer goes out, because the user's choice may come back at once. Keep the
        // raw recognition separate so automatic cleanup is not recorded as a user correction.
        if let Some(keeper) = keeper.filter(|_| !recognized.is_empty()) {
            keeper.offer(session.id, heard, &recognized, &text);
        }
        let all_words = revise::all_words(&recognized);
        if all_words != text.chars().nth(20).is_none() {
            say("editable", session.id, if all_words { "1" } else { "0" });
        }
        say("final", session.id, &text);
        let wait = session.flags.released_at.get().map(Instant::elapsed);
        diag::note(
            "final",
            &[
                ("audio_ms", length as u64 / 16),
                ("wait_ms", wait.unwrap_or_default().as_millis() as u64),
                ("empty", text.is_empty().into()),
                // The last step dropped words the preview had already shown.
                ("shrunk", clean::shrunk(&shown, &recognized).into()),
            ],
        );
        // Not worth holding the sentence back for.
        if !cancelled() {
            let pieces = lexicon.revisions(&text, &terms, all_words);
            if !pieces.is_empty() && !cancelled() {
                let pieces: Vec<_> = pieces.iter().map(Piece::to_field).collect();
                say("choices", session.id, &pieces.join("\t"));
            }
        }
    }
}

fn serve(model: PathBuf, options: Options, keeper: Option<Keeper>, enhance: Mode) {
    diag::start();
    std::thread::spawn(mic::prepare);
    let (sessions, queue) = channel::<Session>();
    let storage = keeper.map(Arc::new);
    let keep_raw = storage.is_some();
    let offers = storage.clone();
    let lexicon = Arc::new(OnceLock::new());
    if let Some(rime) = options.rime.clone() {
        let slot = lexicon.clone();
        std::thread::spawn(move || {
            let _ = slot.set(Lexicon::load(&rime));
        });
    }
    std::thread::spawn(move || {
        let none = Lexicon::default(); // until the dictionaries are in
        let clock = Instant::now();
        let asr = Asr::load(&model, &options).unwrap_or_else(|reason| {
            diag::note("model_failed", &[]);
            say("error", 0, &reason);
            std::process::exit(1)
        });
        say("ready", 0, "");
        diag::note("ready", &[("load_ms", clock.elapsed().as_millis() as u64)]);
        queue.iter().for_each(|session| {
            recognize(
                &asr,
                &session,
                offers.as_deref(),
                lexicon.get().unwrap_or(&none),
            )
        });
    });
    // Keyring access and disk sync must not delay the next start/stop/cancel command.
    let writer = storage.clone().map(|keeper| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<keep::Recording>(1);
        std::thread::spawn(move || {
            for record in rx {
                let id = record.id;
                if keeper.save(record).is_err() {
                    diag::note("save_failed", &[]);
                    say("save_error", id, "录音保存失败");
                }
            }
        });
        tx
    });
    let mut current: Option<(u64, Arc<Flags>)> = None;
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let mut fields = line.splitn(3, '\t');
        let (Some(verb), Some(Ok(id))) = (fields.next(), fields.next().map(str::parse)) else {
            continue;
        };
        match verb {
            "start" => {
                if let Some((_, old)) = current.take() {
                    old.cancelled.store(true, Relaxed);
                }
                let flags = Arc::new(Flags::default());
                let (samples, audio) = channel();
                current = Some((id, flags.clone()));
                let session = Session {
                    id,
                    flags: flags.clone(),
                    audio,
                };
                if sessions.send(session).is_err() {
                    break;
                }
                std::thread::spawn(move || {
                    if let Err(reason) = record(id, &flags, &samples, enhance, keep_raw) {
                        if !flags.cancelled.swap(true, Relaxed) {
                            diag::note("microphone_failed", &[]);
                            say("error", id, &reason);
                        }
                    }
                });
            }
            "stop" | "cancel" => {
                if let Some((_, flags)) = current.as_ref().filter(|(now, _)| *now == id) {
                    let flag = if verb == "stop" {
                        let _ = flags.released_at.set(Instant::now());
                        &flags.released
                    } else {
                        &flags.cancelled
                    };
                    flag.store(true, Relaxed);
                }
            }
            "accept" | "reject" => {
                if let (Some(tx), Some(keeper)) = (&writer, storage.as_ref()) {
                    if let Some(record) = keeper.settle(id, verb, fields.next().unwrap_or("")) {
                        if tx.try_send(record).is_err() {
                            diag::note("save_busy", &[]);
                            say("save_error", id, "录音保存失败");
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// `--wav`: recognize files without a microphone, releasing the key `--early` ms before the end.
/// Prints the milliseconds spent after the last sample, the wait added by the tail, the text,
/// and its pieces with their replacements.
fn replay(
    model: PathBuf,
    options: &Options,
    files: &[PathBuf],
    early: usize,
    enhance: Mode,
) -> Result<(), String> {
    let asr = Asr::load(&model, options)?;
    let lexicon = options
        .rime
        .as_deref()
        .map(Lexicon::load)
        .unwrap_or_default();
    for path in files {
        let wave = sherpa_onnx::Wave::read(&path.to_string_lossy())
            .filter(|w| w.sample_rate() == 16_000)
            .ok_or_else(|| format!("{}: not a 16 kHz wav", path.display()))?;
        let samples = wave.samples();
        let mut split = Split::new(enhance);
        let release = samples.len().saturating_sub(early * 16);
        let (mut utterance, mut tail, mut waited) = (asr.start(), Tail::default(), 0);
        for n in 0.. {
            let start = n * FRAME;
            let mut padded = [0.0; FRAME];
            let frame = samples.get(start..start + FRAME).unwrap_or_else(|| {
                let rest = samples.get(start..).unwrap_or_default();
                padded[..rest.len()].copy_from_slice(rest);
                &padded
            });
            let (heard, detector) = split.split(frame);
            tail.push(&detector);
            utterance.accept(&heard);
            if start + FRAME > release {
                waited += 20;
                if tail.finished() {
                    break;
                }
            }
        }
        let clock = std::time::Instant::now();
        let recognized = utterance.finish(|| false).unwrap_or_default();
        let terms = asr.terms();
        let text = names::write(&clean::candidate(&recognized), &terms);
        let spent = clock.elapsed().as_millis();
        let pieces = lexicon.revisions(&text, &terms, revise::all_words(&recognized));
        let pieces: Vec<_> = pieces
            .iter()
            .map(|p| p.to_field().replace('\u{1f}', "/"))
            .collect();
        println!("{spent}\t{waited}\t{text}\t{}", pieces.join("|"));
    }
    Ok(())
}

const USAGE: &str = "rime-flow-voice --model DIR [--rime DIR] [--hotword-score N] \
                     [--threads N] [--keep DIR] [--early MS] [--enhance off|tail|denoise] \
                     [--wav FILE...]\n\
                     rime-flow-voice --export-recordings DIR NEW_DIR";

fn main() {
    let fail = |reason: String| -> ! {
        eprintln!("{reason}\n{USAGE}");
        std::process::exit(2)
    };
    let (mut model, mut files, mut early) = (None, Vec::new(), 0);
    let mut enhance = Mode::DEFAULT;
    let mut keeper = None;
    let mut options = Options {
        threads: 2,
        rime: None,
        hotword_score: 1.5,
    };
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().map(String::as_str) == Some("--export-recordings") {
        let paths: Vec<_> = args.skip(1).map(PathBuf::from).collect();
        let [source, target] = paths.as_slice() else {
            fail("expected DIR NEW_DIR".into())
        };
        if keep::export(source, target).is_err() {
            fail("Cannot export recordings: check keys, data and new output directory".into());
        }
        return;
    }
    while let Some(name) = args.next() {
        if name == "--wav" {
            files.extend(args.by_ref().map(PathBuf::from));
            break;
        }
        let Some(value) = args.next() else {
            fail(format!("{name} needs a value"))
        };
        let number = || {
            value
                .parse::<f32>()
                .unwrap_or_else(|_| fail(format!("{name}: not a number")))
        };
        match name.as_str() {
            "--model" => model = Some(PathBuf::from(value)),
            // Optional, like the typed input's list: without it speech still works.
            "--rime" => options.rime = Some(PathBuf::from(value)),
            "--keep" => keeper = Some(Keeper::new(PathBuf::from(value))),
            "--hotword-score" => options.hotword_score = number(),
            "--threads" => options.threads = number() as i32,
            "--early" => early = number() as usize,
            "--enhance" => {
                enhance = Mode::parse(&value)
                    .unwrap_or_else(|| fail(format!("{name}: off, tail or denoise")))
            }
            _ => fail(format!("unknown option {name}")),
        }
    }
    let Some(model) = model else {
        fail("--model is required".into())
    };
    if files.is_empty() {
        serve(model, options, keeper, enhance);
    } else if let Err(reason) = replay(model, &options, &files, early, enhance) {
        fail(reason);
    }
}
