//! The microphone as 16 kHz mono frames. Open only while a session records: dropping it closes
//! the device. PulseAudio on Linux, an AudioToolbox queue on macOS, WASAPI in shared mode on Windows.
use crate::tail::FRAME;

fn to_f32(bytes: &[u8], frame: &mut [f32; FRAME]) {
    for (sample, b) in frame.iter_mut().zip(bytes.as_chunks::<2>().0) {
        *sample = f32::from(i16::from_le_bytes(*b)) / 32768.0;
    }
}

#[cfg(all(unix, not(any(target_os = "android", target_os = "macos"))))]
pub struct Mic(libpulse_simple_binding::Simple);

#[cfg(all(unix, not(any(target_os = "android", target_os = "macos"))))]
impl Mic {
    pub fn open() -> Result<Self, String> {
        use libpulse_binding::{def::BufferAttr, sample, stream::Direction};
        let spec = sample::Spec {
            format: sample::Format::S16le,
            channels: 1,
            rate: 16_000,
        };
        let latency = BufferAttr {
            maxlength: u32::MAX,
            tlength: u32::MAX,
            prebuf: u32::MAX,
            minreq: u32::MAX,
            fragsize: (FRAME * 2) as u32,
        };
        libpulse_simple_binding::Simple::new(
            None,
            "Rime Flow",
            Direction::Record,
            None,
            "speech input",
            &spec,
            None,
            Some(&latency),
        )
        .map(Self)
        .map_err(|e| e.to_string().unwrap_or_else(|| "no microphone".into()))
    }

    pub fn read(&mut self, frame: &mut [f32; FRAME]) -> Result<(), String> {
        let mut buffer = [0u8; FRAME * 2];
        self.0
            .read(&mut buffer)
            .map_err(|e| e.to_string().unwrap_or_else(|| "recording failed".into()))?;
        to_f32(&buffer, frame);
        Ok(())
    }
}

/// Initializing a WASAPI client with format conversion takes about a second, longer than people
/// wait before they speak. So the client is set up once, kept initialized but stopped between
/// sessions, and only started while a session records: Windows reports the microphone in use
/// only while the stream runs. A change of the default microphone sets it up again.
#[cfg(windows)]
struct Prepared {
    device: String,
    client: wasapi::AudioClient,
    capture: wasapi::AudioCaptureClient,
    event: wasapi::Handle,
}

// COM objects created in the multithreaded apartment may be used from any thread in it, and
// every thread that touches them joins it first.
#[cfg(windows)]
unsafe impl Send for Prepared {}

#[cfg(windows)]
static PREPARED: std::sync::Mutex<Option<Prepared>> = std::sync::Mutex::new(None);

#[cfg(windows)]
fn fail(what: &'static str) -> impl Fn(Box<dyn std::error::Error>) -> String {
    move |e| format!("{what}: {e}")
}

#[cfg(windows)]
fn default_device() -> Result<(wasapi::Device, String), String> {
    let _ = wasapi::initialize_mta();
    let device =
        wasapi::get_default_device(&wasapi::Direction::Capture).map_err(fail("no microphone"))?;
    let id = device.get_id().map_err(fail("no microphone"))?;
    Ok((device, id))
}

#[cfg(windows)]
fn set_up(device: wasapi::Device, id: String) -> Result<Prepared, String> {
    use wasapi::{Direction, SampleType, ShareMode, WaveFormat};
    let mut client = device.get_iaudioclient().map_err(fail("no microphone"))?;
    // The audio engine converts whatever the device delivers to 16 kHz mono 16-bit.
    let format = WaveFormat::new(16, 16, &SampleType::Int, 16_000, 1, None);
    let (period, _) = client.get_periods().map_err(fail("microphone"))?;
    client
        .initialize_client(
            &format,
            period,
            &Direction::Capture,
            &ShareMode::Shared,
            true,
        )
        .map_err(fail("microphone"))?;
    let event = client.set_get_eventhandle().map_err(fail("microphone"))?;
    let capture = client
        .get_audiocaptureclient()
        .map_err(fail("microphone"))?;
    Ok(Prepared {
        device: id,
        client,
        capture,
        event,
    })
}

/// Sets the microphone up ahead of the first session. Failure is reported by that session.
#[cfg(windows)]
pub fn prepare() {
    if let Ok((device, id)) = default_device() {
        let mut slot = PREPARED.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_none_or(|p| p.device != id) {
            *slot = set_up(device, id).ok();
        }
    }
}

#[cfg(not(windows))]
pub fn prepare() {}

#[cfg(windows)]
pub struct Mic {
    prepared: Option<Prepared>,
    queue: std::collections::VecDeque<u8>,
}

#[cfg(windows)]
impl Mic {
    pub fn open() -> Result<Self, String> {
        let (device, id) = default_device()?;
        let ready = PREPARED.lock().unwrap_or_else(|e| e.into_inner()).take();
        let prepared = match ready {
            Some(p) if p.device == id => p,
            _ => set_up(device, id)?,
        };
        prepared.client.start_stream().map_err(fail("microphone"))?;
        Ok(Self {
            prepared: Some(prepared),
            queue: std::collections::VecDeque::with_capacity(FRAME * 8),
        })
    }

    pub fn read(&mut self, frame: &mut [f32; FRAME]) -> Result<(), String> {
        let prepared = self.prepared.as_ref().ok_or("microphone closed")?;
        while self.queue.len() < FRAME * 2 {
            prepared
                .event
                .wait_for_event(2000)
                .map_err(|_| "the microphone stopped delivering audio".to_string())?;
            // One event may stand for several packets.
            loop {
                let before = self.queue.len();
                prepared
                    .capture
                    .read_from_device_to_deque(2, &mut self.queue)
                    .map_err(|e| format!("recording failed: {e}"))?;
                if self.queue.len() == before {
                    break;
                }
            }
        }
        let bytes: Vec<u8> = self.queue.drain(..FRAME * 2).collect();
        to_f32(&bytes, frame);
        Ok(())
    }
}

#[cfg(windows)]
impl Drop for Mic {
    fn drop(&mut self) {
        let Some(prepared) = self.prepared.take() else {
            return;
        };
        let _ = wasapi::initialize_mta();
        // Stopped and emptied, so the next session starts with fresh audio. A client that
        // fails either is dropped and set up again next time.
        if prepared.client.stop_stream().is_ok() && prepared.client.reset_stream().is_ok() {
            *PREPARED.lock().unwrap_or_else(|e| e.into_inner()) = Some(prepared);
        }
    }
}

/// Byte chunks of whatever size the device delivers, regrouped into whole frames.
#[cfg(any(target_os = "macos", test))]
#[derive(Default)]
struct Frames(Vec<u8>);

#[cfg(any(target_os = "macos", test))]
impl Frames {
    fn push(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    fn take(&mut self, frame: &mut [f32; FRAME]) -> bool {
        if self.0.len() < FRAME * 2 {
            return false;
        }
        to_f32(&self.0[..FRAME * 2], frame);
        self.0.drain(..FRAME * 2);
        true
    }
}

/// An AudioToolbox input queue that asks for 16 kHz mono 16-bit samples, so that the system
/// converts from the device's own format. Its callback runs on the queue's own thread and only
/// copies the bytes out. Opening it is what asks the user for microphone access: only a process
/// whose app bundle declares `NSMicrophoneUsageDescription` may do that.
#[cfg(target_os = "macos")]
mod queue {
    use std::ffi::c_void;
    use std::sync::mpsc::Sender;

    #[repr(C)]
    pub struct Format {
        pub sample_rate: f64,
        pub format_id: u32,
        pub format_flags: u32,
        pub bytes_per_packet: u32,
        pub frames_per_packet: u32,
        pub bytes_per_frame: u32,
        pub channels_per_frame: u32,
        pub bits_per_channel: u32,
        pub reserved: u32,
    }

    #[repr(C)]
    pub struct Buffer {
        pub capacity: u32,
        pub data: *mut c_void,
        pub size: u32,
        pub user: *mut c_void,
        pub description_capacity: u32,
        pub descriptions: *mut c_void,
        pub description_count: u32,
    }

    pub type Queue = *mut c_void;
    pub type Callback =
        extern "C" fn(*mut c_void, Queue, *mut Buffer, *const c_void, u32, *const c_void);

    #[link(name = "AudioToolbox", kind = "framework")]
    extern "C" {
        pub fn AudioQueueNewInput(
            format: *const Format,
            callback: Callback,
            user: *mut c_void,
            run_loop: *const c_void,
            mode: *const c_void,
            flags: u32,
            queue: *mut Queue,
        ) -> i32;
        pub fn AudioQueueAllocateBuffer(queue: Queue, size: u32, buffer: *mut *mut Buffer) -> i32;
        pub fn AudioQueueEnqueueBuffer(
            queue: Queue,
            buffer: *mut Buffer,
            n: u32,
            d: *const c_void,
        ) -> i32;
        pub fn AudioQueueStart(queue: Queue, at: *const c_void) -> i32;
        pub fn AudioQueueDispose(queue: Queue, immediate: u8) -> i32;
    }

    pub const LINEAR_PCM: u32 = u32::from_be_bytes(*b"lpcm");
    pub const SIGNED_PACKED: u32 = 0x4 | 0x8;

    pub extern "C" fn delivered(
        user: *mut c_void,
        queue: Queue,
        buffer: *mut Buffer,
        _start: *const c_void,
        _packets: u32,
        _descriptions: *const c_void,
    ) {
        // SAFETY: `user` is the sender Mic owns until the queue is disposed, and the queue hands
        // over a buffer it allocated, filled with `size` bytes.
        unsafe {
            let sender = &*user.cast::<Sender<Vec<u8>>>();
            let bytes =
                std::slice::from_raw_parts((*buffer).data.cast::<u8>(), (*buffer).size as usize);
            if sender.send(bytes.to_vec()).is_ok() {
                AudioQueueEnqueueBuffer(queue, buffer, 0, std::ptr::null());
            }
        }
    }
}

/// 20 ms each, 200 ms in all.
#[cfg(target_os = "macos")]
const BUFFERS: usize = 10;

#[cfg(target_os = "macos")]
pub struct Mic {
    queue: queue::Queue,
    sender: *mut std::sync::mpsc::Sender<Vec<u8>>,
    chunks: std::sync::mpsc::Receiver<Vec<u8>>,
    frames: Frames,
}

#[cfg(target_os = "macos")]
impl Mic {
    pub fn open() -> Result<Self, String> {
        use queue::*;
        let format = Format {
            sample_rate: 16_000.0,
            format_id: LINEAR_PCM,
            format_flags: SIGNED_PACKED,
            bytes_per_packet: 2,
            frames_per_packet: 1,
            bytes_per_frame: 2,
            channels_per_frame: 1,
            bits_per_channel: 16,
            reserved: 0,
        };
        let (tx, chunks) = std::sync::mpsc::channel();
        let sender = Box::into_raw(Box::new(tx));
        let mut mic = Self {
            queue: std::ptr::null_mut(),
            sender,
            chunks,
            frames: Frames::default(),
        };
        let fail = |what: &str, status: i32| format!("{what} failed ({status})");
        // SAFETY: the format and sender outlive the queue, which Drop disposes first.
        unsafe {
            let status = AudioQueueNewInput(
                &format,
                delivered,
                sender.cast(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                &mut mic.queue,
            );
            if status != 0 {
                return Err(fail("opening the microphone", status));
            }
            // Three 20 ms buffers keep the queue fed without adding latency.
            // Short buffers keep the last one small when the queue is disposed at the end; enough
            // of them ride out a busy moment on the callback thread.
            for _ in 0..BUFFERS {
                let mut buffer = std::ptr::null_mut();
                let status = AudioQueueAllocateBuffer(mic.queue, (FRAME * 2) as u32, &mut buffer);
                if status != 0 {
                    return Err(fail("allocating audio buffers", status));
                }
                AudioQueueEnqueueBuffer(mic.queue, buffer, 0, std::ptr::null());
            }
            let status = AudioQueueStart(mic.queue, std::ptr::null());
            if status != 0 {
                return Err(fail("starting the microphone", status));
            }
        }
        Ok(mic)
    }

    pub fn read(&mut self, frame: &mut [f32; FRAME]) -> Result<(), String> {
        while !self.frames.take(frame) {
            let chunk = self
                .chunks
                .recv_timeout(std::time::Duration::from_secs(2))
                .map_err(|_| "the microphone stopped delivering audio".to_string())?;
            self.frames.push(&chunk);
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
impl Drop for Mic {
    fn drop(&mut self) {
        // SAFETY: disposing immediately stops callbacks before the sender is freed.
        unsafe {
            if !self.queue.is_null() {
                queue::AudioQueueDispose(self.queue, 1);
            }
            drop(Box::from_raw(self.sender));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uneven_chunks_become_whole_frames() {
        let mut frames = Frames::default();
        let mut frame = [0f32; FRAME];
        let sample = (-16384i16).to_le_bytes();
        let bytes: Vec<u8> = sample.iter().copied().cycle().take(FRAME * 3).collect();
        frames.push(&bytes[..100]);
        assert!(!frames.take(&mut frame));
        frames.push(&bytes[100..]);
        assert!(frames.take(&mut frame));
        assert!(frame.iter().all(|&s| s == -0.5));
        assert!(
            !frames.take(&mut frame),
            "half a frame is kept for the next chunk"
        );
        assert_eq!(frames.0.len(), FRAME);
    }
}
