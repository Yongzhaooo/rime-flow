//! Android JNI bridge for the offline Rime Flow voice engine.
//! The Kotlin frontend feeds 16 kHz mono PCM chunks and owns the microphone.
#![allow(non_snake_case)]

use jni::objects::{JClass, JShortArray, JString};
use jni::sys::{jboolean, jfloat, jint, jlong, jstring};
use jni::JNIEnv;
use rime_flow_voice::{
    all_words, clean, names, Asr, Lexicon, Options, Piece, Session as CoreSession,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

static ASR: OnceLock<Asr> = OnceLock::new();
static SESSION: Mutex<Option<Session>> = Mutex::new(None);
static LEXICON: OnceLock<Lexicon> = OnceLock::new();
/// The last result before cleanup, see [`all_words`].
static ALL_WORDS: AtomicBool = AtomicBool::new(false);
/// For the local diagnostic log: see [`clean::shrunk`].
static SHRUNK: AtomicBool = AtomicBool::new(false);

struct Session {
    core: CoreSession<'static>,
    partial: String,
}

fn get_string(env: &mut JNIEnv, s: &JString) -> Option<String> {
    env.get_string(s).ok().map(|s| s.into())
}

fn read_frame(env: &JNIEnv, samples: &JShortArray) -> Option<Vec<f32>> {
    let len = env.get_array_length(samples).ok()?;
    if len <= 0 {
        return None;
    }
    let mut pcm = vec![0i16; len as usize];
    env.get_short_array_region(samples, 0, &mut pcm).ok()?;
    Some(pcm.into_iter().map(|s| f32::from(s) / 32768.0).collect())
}

#[no_mangle]
pub extern "system" fn Java_org_fcitx_fcitx5_android_input_voice_NativeVoice_engineInit(
    mut env: JNIEnv,
    _class: JClass,
    model_dir: JString,
    rime_dir: JString,
    threads: jint,
    hotword_score: jfloat,
) -> jstring {
    let Some(model) = get_string(&mut env, &model_dir) else {
        return env
            .new_string("invalid model path")
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut());
    };
    if ASR.get().is_some() {
        return std::ptr::null_mut();
    }
    let options = Options {
        threads: threads.max(1),
        rime: get_string(&mut env, &rime_dir).map(PathBuf::from),
        hotword_score,
    };
    match Asr::load(&PathBuf::from(&model), &options) {
        Ok(asr) => {
            let _ = ASR.set(asr);
            std::ptr::null_mut()
        }
        Err(error) => {
            let message = env
                .new_string(error)
                .map(|s| s.into_raw())
                .unwrap_or(std::ptr::null_mut());
            message
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_org_fcitx_fcitx5_android_input_voice_NativeVoice_start(
    _env: JNIEnv,
    _class: JClass,
    _id: jlong,
) -> jboolean {
    let Some(asr) = ASR.get() else { return 0 };
    let mut slot = SESSION.lock().unwrap();
    *slot = Some(Session {
        core: CoreSession::start(asr),
        partial: String::new(),
    });
    1
}

#[no_mangle]
pub extern "system" fn Java_org_fcitx_fcitx5_android_input_voice_NativeVoice_accept(
    env: JNIEnv,
    _class: JClass,
    _id: jlong,
    samples: JShortArray,
) -> jstring {
    let mut slot = SESSION.lock().unwrap();
    let Some(session) = slot.as_mut() else {
        return std::ptr::null_mut();
    };
    let Some(frame) = read_frame(&env, &samples) else {
        return std::ptr::null_mut();
    };
    let text = match session.core.accept(&frame) {
        Ok(Some(text)) => text,
        _ => return std::ptr::null_mut(),
    };
    if text != session.partial {
        session.partial = text.clone();
        return env
            .new_string(text)
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut());
    }
    std::ptr::null_mut()
}

#[no_mangle]
pub extern "system" fn Java_org_fcitx_fcitx5_android_input_voice_NativeVoice_release(
    _env: JNIEnv,
    _class: JClass,
    _id: jlong,
) -> jboolean {
    let mut slot = SESSION.lock().unwrap();
    let Some(session) = slot.as_mut() else {
        return 1;
    };
    session.core.release().map(|_| 1).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_org_fcitx_fcitx5_android_input_voice_NativeVoice_afterRelease(
    env: JNIEnv,
    _class: JClass,
    _id: jlong,
    samples: JShortArray,
) -> jboolean {
    let mut slot = SESSION.lock().unwrap();
    let Some(session) = slot.as_mut() else {
        return 1;
    };
    let frame = read_frame(&env, &samples).unwrap_or_default();
    session
        .core
        .poll_tail(&frame)
        .map(|done| if done { 1 } else { 0 })
        .unwrap_or(1)
}

#[no_mangle]
pub extern "system" fn Java_org_fcitx_fcitx5_android_input_voice_NativeVoice_finish(
    env: JNIEnv,
    _class: JClass,
    _id: jlong,
) -> jstring {
    let Some(session) = SESSION.lock().unwrap().take() else {
        return std::ptr::null_mut();
    };
    let recognized = session.core.finish().unwrap_or_default();
    ALL_WORDS.store(all_words(&recognized), Relaxed);
    SHRUNK.store(clean::shrunk(&session.partial, &recognized), Relaxed);
    let text = names::write(
        &clean::candidate(&recognized),
        &ASR.get().map(|a| a.terms()).unwrap_or_default(),
    );
    env.new_string(text)
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_org_fcitx_fcitx5_android_input_voice_NativeVoice_cancel(
    _env: JNIEnv,
    _class: JClass,
    _id: jlong,
) {
    *SESSION.lock().unwrap() = None;
}

#[no_mangle]
pub extern "system" fn Java_org_fcitx_fcitx5_android_input_voice_NativeVoice_lastShrunk(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    SHRUNK.load(Relaxed).into()
}

/// Reads the dictionaries, which takes seconds on a phone. Call it off the recording thread.
/// The user's directory comes first, then the one bundled with the app.
#[no_mangle]
pub extern "system" fn Java_org_fcitx_fcitx5_android_input_voice_NativeVoice_loadLexicon(
    mut env: JNIEnv,
    _class: JClass,
    user_dir: JString,
    shared_dir: JString,
) {
    let directories = [&user_dir, &shared_dir].map(|d| get_string(&mut env, d));
    LEXICON.get_or_init(|| {
        let layers: Vec<_> = directories.iter().flatten().map(Path::new).collect();
        Lexicon::load_layered(&layers)
    });
}

/// The pieces of what [`finish`] returned, or null while the dictionaries are still loading.
/// See [`fields`].
#[no_mangle]
pub extern "system" fn Java_org_fcitx_fcitx5_android_input_voice_NativeVoice_choices(
    mut env: JNIEnv,
    _class: JClass,
    text: JString,
    all_words: jboolean,
) -> jstring {
    let (Some(lexicon), Some(text)) = (LEXICON.get(), get_string(&mut env, &text)) else {
        return std::ptr::null_mut();
    };
    let terms = ASR.get().map(|a| a.terms()).unwrap_or_default();
    env.new_string(fields(lexicon, &text, &terms, all_words != 0))
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_org_fcitx_fcitx5_android_input_voice_NativeVoice_lastAllWords(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    ALL_WORDS.load(Relaxed).into()
}

/// Pieces separated by tabs. Each is `1` or `0` for whether it can be picked, then its text and
/// its replacements, separated by U+001F. Empty when nothing can be picked.
fn fields(lexicon: &Lexicon, text: &str, terms: &[String], all_words: bool) -> String {
    let pieces = lexicon.revisions(text, terms, all_words);
    if !pieces.iter().any(|p| selectable(p, all_words)) {
        return String::new();
    }
    let fields: Vec<_> = pieces
        .iter()
        .map(|p| {
            let mark = if selectable(p, all_words) { '1' } else { '0' };
            format!("{mark}\u{1f}{}", p.to_field())
        })
        .collect();
    fields.join("\t")
}

/// The same rule as the desktop frontends: spaces and punctuation are passed over, and in a long
/// sentence so is everything without a letter.
fn selectable(piece: &Piece, all_words: bool) -> bool {
    if !all_words {
        return piece.text.bytes().any(|b| b.is_ascii_alphabetic());
    }
    let first = piece.text.chars().next();
    !piece.choices.is_empty() || first.is_some_and(char::is_alphanumeric)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words that can be picked, and the sentence the pieces add up to.
    fn picked(text: &str, all_words: bool) -> (Vec<String>, String) {
        let terms = ["commit".to_owned()];
        let fields = fields(&Lexicon::default(), text, &terms, all_words);
        let pieces: Vec<Vec<&str>> = fields
            .split('\t')
            .filter(|f| !f.is_empty())
            .map(|f| f.split('\u{1f}').collect())
            .collect();
        let words = pieces.iter().filter(|p| p[0] == "1");
        (
            words.map(|p| p[1..].join("/")).collect(),
            pieces.iter().map(|p| p[1]).collect(),
        )
    }

    #[test]
    fn short_sentences_offer_every_word() {
        let text = "看 2 个 comit。";
        let want = ["看", "2", "个", "comit/commit"].map(str::to_owned);
        assert_eq!(picked(text, true), (want.to_vec(), text.to_owned()));
    }

    #[test]
    fn long_sentences_offer_only_english() {
        let text = "看 2026 年的 comit，再看 .NET。";
        let want = ["comit/commit", ".NET"].map(str::to_owned);
        assert_eq!(picked(text, false), (want.to_vec(), text.to_owned()));
        assert_eq!(picked("看 2026 年的。", false), (vec![], String::new()));
        assert_eq!(picked("，。", true), (vec![], String::new()));
    }
}
