//! Android JNI bridge for the offline Rime Flow voice engine.
//! The Kotlin frontend feeds 16 kHz mono PCM chunks and owns the microphone.
#![allow(non_snake_case)]

use jni::objects::{JClass, JShortArray, JString};
use jni::sys::{jboolean, jfloat, jint, jlong, jstring};
use jni::JNIEnv;
use rime_flow_voice::{clean, names, Asr, Options, Session as CoreSession};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

static ASR: OnceLock<Asr> = OnceLock::new();
static SESSION: Mutex<Option<Session>> = Mutex::new(None);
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
