//! Use the same Lua runtime as the host: Weasel's embedded 5.4 or system 5.5.
use super::rank::{Model, Ranker};
use super::segment::{lua_lines, Segmenter};
use super::Mixed;
use std::{cell::RefCell, ffi::c_void, os::raw::c_int, path::Path};
#[cfg(windows)]
#[path = "windows_dpapi.rs"]
mod windows_dpapi;

type State = *mut c_void;
#[cfg_attr(windows, link(name = "rime", kind = "raw-dylib"))]
#[cfg_attr(target_os = "linux", link(name = "lua5.5"))]
#[cfg_attr(
    all(target_os = "macos", feature = "squirrel"),
    link(name = "rime-lua", kind = "dylib")
)]
extern "C" {
    fn lua_tolstring(l: State, index: c_int, len: *mut usize) -> *const u8;
    fn lua_pushlstring(l: State, s: *const u8, len: usize) -> *const u8;
    fn lua_pushcclosure(l: State, func: unsafe extern "C" fn(State) -> c_int, n: c_int);
    fn lua_newuserdatauv(l: State, len: usize, nuvalue: c_int) -> *mut c_void;
    fn luaL_testudata(l: State, idx: c_int, tname: *const u8) -> *mut c_void;
    fn luaL_newmetatable(l: State, tname: *const u8) -> c_int;
    fn lua_setfield(l: State, idx: c_int, k: *const u8);
    fn lua_setmetatable(l: State, idx: c_int) -> c_int;
}
// The Lua module caches one closure per VM. Its typed upvalue owns the decoder.
// A process-global Rust static would leak the entire lexicon on DLL unload.
type Slot = *mut Mixed;
const NAME: &[u8] = b"rime_mixed_input.v1\0";
// lua_upvalueindex(1) follows LUA_REGISTRYINDEX, which changed in 5.5.
#[cfg(not(target_os = "linux"))]
const UPVALUE_ONE: c_int = -1_001_001;
#[cfg(target_os = "linux")]
const UPVALUE_ONE: c_int = -(c_int::MAX / 2 + 1001);
unsafe extern "C" fn release(l: State) -> c_int {
    let slot = luaL_testudata(l, 1, NAME.as_ptr()).cast::<Slot>();
    if !slot.is_null() {
        let ptr = slot.replace(std::ptr::null_mut());
        if !ptr.is_null() {
            drop(Box::from_raw(ptr));
        }
    }
    0
}
unsafe fn arg(l: State, index: c_int) -> Option<String> {
    let mut n = 0;
    let ptr = lua_tolstring(l, index, &mut n);
    if ptr.is_null() || n > 4096 {
        return None;
    }
    std::str::from_utf8(std::slice::from_raw_parts(ptr, n))
        .ok()
        .map(str::to_owned)
}
unsafe extern "C" fn query(l: State) -> c_int {
    let result = std::panic::catch_unwind(|| {
        let input = arg(l, 1)?;
        let slot = luaL_testudata(l, UPVALUE_ONE, NAME.as_ptr()).cast::<Slot>();
        (*slot.as_ref()?).as_ref()?.query(&input)
    });
    if let Ok(Some(out)) = result {
        lua_pushlstring(l, out.as_ptr(), out.len());
        1
    } else {
        0
    }
}
#[no_mangle]
unsafe extern "C" fn luaopen_rime_mixed_input(l: State) -> c_int {
    let slot = lua_newuserdatauv(l, std::mem::size_of::<Slot>(), 0).cast::<Slot>();
    slot.write(std::ptr::null_mut());
    luaL_newmetatable(l, NAME.as_ptr());
    lua_pushcclosure(l, release, 0);
    lua_setfield(l, -2, c"__gc".as_ptr().cast());
    lua_setmetatable(l, -2);
    let loaded = std::panic::catch_unwind(|| {
        let path = arg(l, 1)?;
        Mixed::load(Path::new(&path)).ok().map(Box::new)
    });
    if let Ok(Some(engine)) = loaded {
        slot.write(Box::into_raw(engine));
        lua_pushcclosure(l, query, 1);
        1
    } else {
        0
    }
}

// This export takes no path, purpose or ciphertext from Lua. Never return another
// application's data, even if its DPAPI blob is copied over the view file.
#[cfg(windows)]
fn voice_view() -> Option<String> {
    use std::io::Read;
    const MAX_VIEW: u64 = 1024 * 1024;
    let root = std::env::var_os("LOCALAPPDATA")?;
    let path = Path::new(&root).join(r"rime-flow\voice\view");
    let file = std::fs::File::open(path).ok()?;
    let mut blob = Vec::new();
    if file.take(MAX_VIEW + 1).read_to_end(&mut blob).ok()? > MAX_VIEW as usize {
        return None;
    }
    let bytes = windows_dpapi::unprotect(&blob, b"rime-flow-voice/view/v1").ok()?;
    let text = String::from_utf8(bytes).ok()?;
    view_is_valid(&text).then_some(text)
}

#[cfg(windows)]
#[no_mangle]
unsafe extern "C" fn luaopen_rime_mixed_voice(l: State) -> c_int {
    if let Ok(Some(view)) = std::panic::catch_unwind(voice_view) {
        lua_pushlstring(l, view.as_ptr(), view.len());
        1
    } else {
        0
    }
}

/// macOS: the voice agent (voice/macos) answers on a socket of the current user. Lua gets a
/// function that sends one request line and returns the answer, or nothing when the agent is not
/// there or misbehaves; then the key goes to the application as usual.
#[cfg(target_os = "macos")]
mod voice_agent {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::Duration;

    /// Longer than the agent's own wait for a sentence after release.
    const TIMEOUT: Duration = Duration::from_secs(4);
    const MAX_ANSWER: usize = 64 * 1024;
    static STREAM: Mutex<Option<BufReader<UnixStream>>> = Mutex::new(None);

    extern "C" {
        fn getuid() -> u32;
    }

    fn connect() -> Option<BufReader<UnixStream>> {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        let path = home.join("Library/Application Support/rime-flow/voice/agent.sock");
        // Talk only to a socket the user owns in a directory nobody else can enter.
        let dir = std::fs::metadata(path.parent()?).ok()?;
        // SAFETY: getuid cannot fail.
        let uid = unsafe { getuid() };
        if dir.uid() != uid
            || dir.mode() & 0o077 != 0
            || std::fs::metadata(&path).ok()?.uid() != uid
        {
            return None;
        }
        let stream = UnixStream::connect(path).ok()?;
        stream.set_read_timeout(Some(TIMEOUT)).ok()?;
        stream.set_write_timeout(Some(TIMEOUT)).ok()?;
        Some(BufReader::new(stream))
    }

    fn exchange(stream: &mut BufReader<UnixStream>, request: &str) -> Option<String> {
        stream
            .get_mut()
            .write_all(format!("{request}\n").as_bytes())
            .ok()?;
        let mut answer = String::new();
        loop {
            let before = answer.len();
            if stream.read_line(&mut answer).ok()? == 0 || answer.len() > MAX_ANSWER {
                return None;
            }
            let line = &answer[before..];
            if (before == 0 && line == "pass\n") || line == "end\n" {
                break;
            }
        }
        (answer == "pass\n" || super::view_is_valid(&answer)).then_some(answer)
    }

    pub fn ask(request: &str) -> Option<String> {
        if request.len() > 256 || request.contains('\n') {
            return None;
        }
        let mut slot = STREAM.lock().unwrap_or_else(|e| e.into_inner());
        // One reconnect: the agent may have restarted since the last key.
        for _ in 0..2 {
            if slot.is_none() {
                *slot = connect();
            }
            let stream = slot.as_mut()?;
            if let Some(answer) = exchange(stream, request) {
                return Some(answer);
            }
            *slot = None;
        }
        None
    }
}

/// `rime-flow-voice 1`, id, show|commit|clear, cursor, preedit, candidates..., `end`.
#[cfg(any(windows, target_os = "macos"))]
fn view_is_valid(text: &str) -> bool {
    let check = || {
        let mut lines = text
            .strip_prefix("rime-flow-voice 1\n")?
            .strip_suffix("\nend\n")?
            .split('\n');
        lines.next()?.parse::<u64>().ok()?;
        if !matches!(lines.next()?, "show" | "commit" | "clear") {
            return None;
        }
        lines.next()?.parse::<i32>().ok()?;
        lines.next()?;
        Some(())
    };
    check().is_some()
}

#[cfg(target_os = "macos")]
unsafe extern "C" fn voice_ask(l: State) -> c_int {
    let answer = std::panic::catch_unwind(|| voice_agent::ask(&arg(l, 1)?));
    if let Ok(Some(answer)) = answer {
        lua_pushlstring(l, answer.as_ptr(), answer.len());
        1
    } else {
        0
    }
}

/// On macOS the module is the function that asks the agent.
#[cfg(target_os = "macos")]
#[no_mangle]
unsafe extern "C" fn luaopen_rime_mixed_voice(l: State) -> c_int {
    lua_pushcclosure(l, voice_ask, 0);
    1
}

// Route B prototype: one Segmenter per VM, owned by the closure's upvalue like `Mixed`.
const SPLIT_NAME: &[u8] = b"rime_mixed_split.v1\0";
unsafe extern "C" fn release_split(l: State) -> c_int {
    let slot = luaL_testudata(l, 1, SPLIT_NAME.as_ptr()).cast::<*mut Segmenter>();
    if !slot.is_null() {
        let ptr = slot.replace(std::ptr::null_mut());
        if !ptr.is_null() {
            drop(Box::from_raw(ptr));
        }
    }
    0
}
unsafe extern "C" fn split(l: State) -> c_int {
    let result = std::panic::catch_unwind(|| {
        let input = arg(l, 1)?;
        let slot = luaL_testudata(l, UPVALUE_ONE, SPLIT_NAME.as_ptr()).cast::<*mut Segmenter>();
        let s = (*slot.as_ref()?).as_ref()?.splits(&input, 3);
        // Same text as the Linux test layer; `P:a:b:code` appears only when segment.params
        // turns Chinese typo correction on.
        let out = lua_lines(&s);
        (!out.is_empty()).then_some(out)
    });
    if let Ok(Some(out)) = result {
        lua_pushlstring(l, out.as_ptr(), out.len());
        1
    } else {
        0
    }
}
#[no_mangle]
unsafe extern "C" fn luaopen_rime_mixed_split(l: State) -> c_int {
    let slot =
        lua_newuserdatauv(l, std::mem::size_of::<*mut Segmenter>(), 0).cast::<*mut Segmenter>();
    slot.write(std::ptr::null_mut());
    luaL_newmetatable(l, SPLIT_NAME.as_ptr());
    lua_pushcclosure(l, release_split, 0);
    lua_setfield(l, -2, c"__gc".as_ptr().cast());
    lua_setmetatable(l, -2);
    let loaded = std::panic::catch_unwind(|| {
        let dir = arg(l, 1)?;
        // Defaults unless an optional segment.params sits next to the lexicons.
        super::load_host_segmenter(Path::new(&dir))
            .ok()
            .map(Box::new)
    });
    if let Ok(Some(seg)) = loaded {
        slot.write(Box::into_raw(seg));
        lua_pushcclosure(l, split, 1);
        1
    } else {
        0
    }
}

// Sentence model: scores whole sentences given one per line. One model per VM, like `Mixed`.
const RANK_NAME: &[u8] = b"rime_mixed_rank.v1\0";
type Rank = (Model, RefCell<Ranker>);
unsafe extern "C" fn release_rank(l: State) -> c_int {
    let slot = luaL_testudata(l, 1, RANK_NAME.as_ptr()).cast::<*mut Rank>();
    if !slot.is_null() {
        let ptr = slot.replace(std::ptr::null_mut());
        if !ptr.is_null() {
            drop(Box::from_raw(ptr));
        }
    }
    0
}
unsafe extern "C" fn rank(l: State) -> c_int {
    let result = std::panic::catch_unwind(|| {
        let lines = arg(l, 1)?;
        let slot = luaL_testudata(l, UPVALUE_ONE, RANK_NAME.as_ptr()).cast::<*mut Rank>();
        let (model, ranker) = (*slot.as_ref()?).as_ref()?;
        let texts: Vec<&str> = lines.lines().collect();
        let scores = ranker.try_borrow_mut().ok()?.score(model, "", &texts);
        let out: Vec<String> = scores.iter().map(|s| format!("{s:.4}")).collect();
        Some(out.join("\n"))
    });
    if let Ok(Some(out)) = result {
        lua_pushlstring(l, out.as_ptr(), out.len());
        1
    } else {
        0
    }
}
#[no_mangle]
unsafe extern "C" fn luaopen_rime_mixed_rank(l: State) -> c_int {
    let slot = lua_newuserdatauv(l, std::mem::size_of::<*mut Rank>(), 0).cast::<*mut Rank>();
    slot.write(std::ptr::null_mut());
    luaL_newmetatable(l, RANK_NAME.as_ptr());
    lua_pushcclosure(l, release_rank, 0);
    lua_setfield(l, -2, c"__gc".as_ptr().cast());
    lua_setmetatable(l, -2);
    let loaded = std::panic::catch_unwind(|| {
        let model = Model::open(Path::new(&arg(l, 1)?)).ok()?;
        Some(Box::new((model, RefCell::new(Ranker::new()))))
    });
    if let Ok(Some(model)) = loaded {
        slot.write(Box::into_raw(model));
        lua_pushcclosure(l, rank, 1);
        1
    } else {
        0
    }
}
