//! Microphone and speaker access.
//!
//! The libraries are opened at run time, so Hikari builds and starts without
//! audio development packages and works on whatever the system has:
//! `libpulse-simple` (PulseAudio, or PipeWire's PulseAudio server) first, then
//! ALSA's `libasound`.

use libloading::Library;
use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::sync::Arc;

/// Samples per second for the microphone; every speech model here expects it.
pub const MIC_RATE: u32 = 16_000;

/// A source of mono samples.
pub trait Capture: Send {
    /// Fill `buf` with the next samples, blocking until they arrive.
    fn read(&mut self, buf: &mut [f32]) -> Result<(), String>;
}

/// A stream of mono samples to a speaker.
pub trait Playback: Send {
    /// Queue `samples`, blocking while the device buffer is full.
    fn write(&mut self, samples: &[f32]) -> Result<(), String>;
    /// Wait until everything written has been heard.
    fn drain(&mut self) -> Result<(), String>;
    /// Drop whatever is queued and not yet heard.
    fn flush(&mut self);
}

/// Opens streams on whichever sound system is available.
pub trait Output: Send + Sync {
    fn open(&self, rate: u32) -> Result<Box<dyn Playback>, String>;
    fn describe(&self) -> String;
}

/// The sound system in use.
#[derive(Clone)]
pub enum Backend {
    Pulse(Arc<Pulse>),
    Alsa(Arc<Alsa>),
}

impl Backend {
    /// Open the first sound system that loads.
    pub fn open() -> Result<Self, String> {
        let pulse_err = match Pulse::load() {
            Ok(p) => return Ok(Backend::Pulse(Arc::new(p))),
            Err(e) => e,
        };
        match Alsa::load() {
            Ok(a) => Ok(Backend::Alsa(Arc::new(a))),
            Err(alsa_err) => Err(format!("no sound system could be opened ({pulse_err}; {alsa_err})")),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Backend::Pulse(_) => "PulseAudio",
            Backend::Alsa(_) => "ALSA",
        }
    }

    /// Open the microphone: `auto` or a device name.
    pub fn capture(&self, device: &str) -> Result<Box<dyn Capture>, String> {
        let device = (!is_auto(device)).then_some(device);
        match self {
            Backend::Pulse(p) => Ok(Box::new(PulseStream::open(p.clone(), Direction::Record, device, MIC_RATE)?)),
            Backend::Alsa(a) => Ok(Box::new(AlsaStream::open(a.clone(), Direction::Record, device, MIC_RATE)?)),
        }
    }

    /// An [`Output`] for the speaker: `auto` or a device name.
    pub fn output(&self, device: &str) -> Box<dyn Output> {
        Box::new(Speaker { backend: self.clone(), device: (!is_auto(device)).then(|| device.to_string()) })
    }
}

fn is_auto(device: &str) -> bool {
    device.is_empty() || device.eq_ignore_ascii_case("auto") || device.eq_ignore_ascii_case("default")
}

struct Speaker {
    backend: Backend,
    device: Option<String>,
}

impl Output for Speaker {
    fn open(&self, rate: u32) -> Result<Box<dyn Playback>, String> {
        let device = self.device.as_deref();
        match &self.backend {
            Backend::Pulse(p) => Ok(Box::new(PulseStream::open(p.clone(), Direction::Play, device, rate)?)),
            Backend::Alsa(a) => Ok(Box::new(AlsaStream::open(a.clone(), Direction::Play, device, rate)?)),
        }
    }

    fn describe(&self) -> String {
        format!("{} {}", self.backend.name(), self.device.as_deref().unwrap_or("default output"))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    Play,
    Record,
}

fn to_i16(samples: &[f32], out: &mut Vec<i16>) {
    out.clear();
    out.extend(samples.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16));
}

fn from_i16(samples: &[i16], out: &mut [f32]) {
    for (o, s) in out.iter_mut().zip(samples) {
        *o = *s as f32 / 32768.0;
    }
}

fn c_string(s: &str) -> Result<CString, String> {
    CString::new(s).map_err(|_| format!("bad device name {s:?}"))
}

// ---------------------------------------------------------------------------
// PulseAudio (simple API)

#[repr(C)]
struct PaSampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}

#[repr(C)]
struct PaBufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}

const PA_SAMPLE_S16LE: c_int = 3;
const PA_STREAM_PLAYBACK: c_int = 1;
const PA_STREAM_RECORD: c_int = 2;

type PaNew = unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    c_int,
    *const c_char,
    *const c_char,
    *const PaSampleSpec,
    *const c_void,
    *const PaBufferAttr,
    *mut c_int,
) -> *mut c_void;
type PaIo = unsafe extern "C" fn(*mut c_void, *mut c_void, usize, *mut c_int) -> c_int;
type PaWrite = unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int;
type PaOp = unsafe extern "C" fn(*mut c_void, *mut c_int) -> c_int;
type PaFree = unsafe extern "C" fn(*mut c_void);
type PaStrerror = unsafe extern "C" fn(c_int) -> *const c_char;

/// `libpulse-simple.so.0`, loaded.
pub struct Pulse {
    _lib: Library,
    new: PaNew,
    read: PaIo,
    write: PaWrite,
    drain: PaOp,
    flush: PaOp,
    free: PaFree,
    strerror: PaStrerror,
}

impl Pulse {
    fn load() -> Result<Self, String> {
        // SAFETY: loading a system library whose initialisers are side-effect free.
        let lib = unsafe { Library::new("libpulse-simple.so.0") }.map_err(|e| format!("PulseAudio: {e}"))?;
        // SAFETY: the symbol types match the PulseAudio simple API.
        unsafe {
            let new: PaNew = *lib.get(b"pa_simple_new\0").map_err(|e| e.to_string())?;
            let read: PaIo = *lib.get(b"pa_simple_read\0").map_err(|e| e.to_string())?;
            let write: PaWrite = *lib.get(b"pa_simple_write\0").map_err(|e| e.to_string())?;
            let drain: PaOp = *lib.get(b"pa_simple_drain\0").map_err(|e| e.to_string())?;
            let flush: PaOp = *lib.get(b"pa_simple_flush\0").map_err(|e| e.to_string())?;
            let free: PaFree = *lib.get(b"pa_simple_free\0").map_err(|e| e.to_string())?;
            let strerror: PaStrerror = *lib.get(b"pa_strerror\0").map_err(|e| e.to_string())?;
            let pulse = Pulse { _lib: lib, new, read, write, drain, flush, free, strerror };
            // The library loads even with no server; check one is reachable.
            let probe = PulseStream::open_raw(&pulse, Direction::Record, None, MIC_RATE)?;
            (pulse.free)(probe);
            Ok(pulse)
        }
    }

    fn error(&self, code: c_int) -> String {
        // SAFETY: pa_strerror returns a static string or null.
        let p = unsafe { (self.strerror)(code) };
        if p.is_null() {
            format!("PulseAudio error {code}")
        } else {
            // SAFETY: non-null, NUL-terminated, static.
            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
        }
    }
}

struct PulseStream {
    pulse: Arc<Pulse>,
    handle: *mut c_void,
    scratch: Vec<i16>,
}

// SAFETY: a pa_simple handle may be used from any one thread at a time.
unsafe impl Send for PulseStream {}

impl PulseStream {
    fn open_raw(pulse: &Pulse, dir: Direction, device: Option<&str>, rate: u32) -> Result<*mut c_void, String> {
        let spec = PaSampleSpec { format: PA_SAMPLE_S16LE, rate, channels: 1 };
        let bytes_per_ms = rate * 2 / 1000;
        // Small buffers keep the wake word quick and let speech stop at once.
        let attr = PaBufferAttr {
            maxlength: u32::MAX,
            tlength: bytes_per_ms * 120,
            prebuf: u32::MAX,
            minreq: u32::MAX,
            fragsize: bytes_per_ms * 32,
        };
        let device = device.map(c_string).transpose()?;
        let (kind, stream) = match dir {
            Direction::Play => (PA_STREAM_PLAYBACK, c"Speech"),
            Direction::Record => (PA_STREAM_RECORD, c"Listening"),
        };
        let mut err: c_int = 0;
        // SAFETY: every pointer is valid for the call; the strings are NUL-terminated.
        let handle = unsafe {
            (pulse.new)(
                std::ptr::null(),
                c"Hikari".as_ptr(),
                kind,
                device.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
                stream.as_ptr(),
                &spec,
                std::ptr::null(),
                &attr,
                &mut err,
            )
        };
        if handle.is_null() { Err(format!("PulseAudio: {}", pulse.error(err))) } else { Ok(handle) }
    }

    fn open(pulse: Arc<Pulse>, dir: Direction, device: Option<&str>, rate: u32) -> Result<Self, String> {
        let handle = Self::open_raw(&pulse, dir, device, rate)?;
        Ok(Self { pulse, handle, scratch: Vec::new() })
    }
}

impl Capture for PulseStream {
    fn read(&mut self, buf: &mut [f32]) -> Result<(), String> {
        self.scratch.resize(buf.len(), 0);
        let mut err: c_int = 0;
        // SAFETY: scratch holds buf.len() i16 samples.
        let r = unsafe {
            (self.pulse.read)(self.handle, self.scratch.as_mut_ptr().cast(), self.scratch.len() * 2, &mut err)
        };
        if r < 0 {
            return Err(format!("microphone: {}", self.pulse.error(err)));
        }
        from_i16(&self.scratch, buf);
        Ok(())
    }
}

impl Playback for PulseStream {
    fn write(&mut self, samples: &[f32]) -> Result<(), String> {
        to_i16(samples, &mut self.scratch);
        let mut err: c_int = 0;
        // SAFETY: scratch holds the converted samples.
        let r =
            unsafe { (self.pulse.write)(self.handle, self.scratch.as_ptr().cast(), self.scratch.len() * 2, &mut err) };
        if r < 0 { Err(format!("speaker: {}", self.pulse.error(err))) } else { Ok(()) }
    }

    fn drain(&mut self) -> Result<(), String> {
        let mut err: c_int = 0;
        // SAFETY: valid handle.
        let r = unsafe { (self.pulse.drain)(self.handle, &mut err) };
        if r < 0 { Err(format!("speaker: {}", self.pulse.error(err))) } else { Ok(()) }
    }

    fn flush(&mut self) {
        let mut err: c_int = 0;
        // SAFETY: valid handle.
        unsafe { (self.pulse.flush)(self.handle, &mut err) };
    }
}

impl Drop for PulseStream {
    fn drop(&mut self) {
        // SAFETY: the handle came from pa_simple_new and is freed once.
        unsafe { (self.pulse.free)(self.handle) };
    }
}

// ---------------------------------------------------------------------------
// ALSA

const SND_PCM_STREAM_PLAYBACK: c_int = 0;
const SND_PCM_STREAM_CAPTURE: c_int = 1;
const SND_PCM_FORMAT_S16_LE: c_int = 2;
const SND_PCM_ACCESS_RW_INTERLEAVED: c_int = 3;

type AlsaOpen = unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int, c_int) -> c_int;
type AlsaSetParams = unsafe extern "C" fn(*mut c_void, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int;
type AlsaReadi = unsafe extern "C" fn(*mut c_void, *mut c_void, c_ulong) -> c_long;
type AlsaWritei = unsafe extern "C" fn(*mut c_void, *const c_void, c_ulong) -> c_long;
type AlsaRecover = unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int;
type AlsaOp = unsafe extern "C" fn(*mut c_void) -> c_int;
type AlsaStrerror = unsafe extern "C" fn(c_int) -> *const c_char;

/// `libasound.so.2`, loaded.
pub struct Alsa {
    _lib: Library,
    open: AlsaOpen,
    set_params: AlsaSetParams,
    readi: AlsaReadi,
    writei: AlsaWritei,
    recover: AlsaRecover,
    drain: AlsaOp,
    drop_: AlsaOp,
    close: AlsaOp,
    strerror: AlsaStrerror,
}

impl Alsa {
    fn load() -> Result<Self, String> {
        // SAFETY: loading a system library.
        let lib = unsafe { Library::new("libasound.so.2") }.map_err(|e| format!("ALSA: {e}"))?;
        // SAFETY: the symbol types match alsa-lib's PCM API.
        unsafe {
            Ok(Alsa {
                open: *lib.get(b"snd_pcm_open\0").map_err(|e| e.to_string())?,
                set_params: *lib.get(b"snd_pcm_set_params\0").map_err(|e| e.to_string())?,
                readi: *lib.get(b"snd_pcm_readi\0").map_err(|e| e.to_string())?,
                writei: *lib.get(b"snd_pcm_writei\0").map_err(|e| e.to_string())?,
                recover: *lib.get(b"snd_pcm_recover\0").map_err(|e| e.to_string())?,
                drain: *lib.get(b"snd_pcm_drain\0").map_err(|e| e.to_string())?,
                drop_: *lib.get(b"snd_pcm_drop\0").map_err(|e| e.to_string())?,
                close: *lib.get(b"snd_pcm_close\0").map_err(|e| e.to_string())?,
                strerror: *lib.get(b"snd_strerror\0").map_err(|e| e.to_string())?,
                _lib: lib,
            })
        }
    }

    fn error(&self, code: c_int) -> String {
        // SAFETY: snd_strerror returns a static string.
        let p = unsafe { (self.strerror)(code) };
        if p.is_null() {
            format!("ALSA error {code}")
        } else {
            // SAFETY: non-null and NUL-terminated.
            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
        }
    }
}

struct AlsaStream {
    alsa: Arc<Alsa>,
    pcm: *mut c_void,
    scratch: Vec<i16>,
}

// SAFETY: a PCM handle may be used from any one thread at a time.
unsafe impl Send for AlsaStream {}

impl AlsaStream {
    fn open(alsa: Arc<Alsa>, dir: Direction, device: Option<&str>, rate: u32) -> Result<Self, String> {
        let name = c_string(device.unwrap_or("default"))?;
        let stream = if dir == Direction::Play { SND_PCM_STREAM_PLAYBACK } else { SND_PCM_STREAM_CAPTURE };
        let mut pcm = std::ptr::null_mut();
        // SAFETY: valid out-pointer and NUL-terminated name.
        let r = unsafe { (alsa.open)(&mut pcm, name.as_ptr(), stream, 0) };
        if r < 0 {
            return Err(format!("ALSA {}: {}", name.to_string_lossy(), alsa.error(r)));
        }
        let stream = Self { alsa, pcm, scratch: Vec::new() };
        // SAFETY: pcm is open. Soft resampling on; 100 ms latency.
        let r = unsafe {
            (stream.alsa.set_params)(
                stream.pcm,
                SND_PCM_FORMAT_S16_LE,
                SND_PCM_ACCESS_RW_INTERLEAVED,
                1,
                rate,
                1,
                100_000,
            )
        };
        if r < 0 {
            return Err(format!("ALSA: {}", stream.alsa.error(r)));
        }
        Ok(stream)
    }
}

impl Capture for AlsaStream {
    fn read(&mut self, buf: &mut [f32]) -> Result<(), String> {
        self.scratch.resize(buf.len(), 0);
        let mut done = 0;
        while done < buf.len() {
            // SAFETY: the pointer and count stay within scratch.
            let r = unsafe {
                (self.alsa.readi)(self.pcm, self.scratch[done..].as_mut_ptr().cast(), (buf.len() - done) as c_ulong)
            };
            if r < 0 {
                // SAFETY: pcm is open; recover handles overruns and suspends.
                let rr = unsafe { (self.alsa.recover)(self.pcm, r as c_int, 1) };
                if rr < 0 {
                    return Err(format!("microphone: {}", self.alsa.error(rr)));
                }
                continue;
            }
            done += r as usize;
        }
        from_i16(&self.scratch, buf);
        Ok(())
    }
}

impl Playback for AlsaStream {
    fn write(&mut self, samples: &[f32]) -> Result<(), String> {
        to_i16(samples, &mut self.scratch);
        let mut done = 0;
        while done < self.scratch.len() {
            // SAFETY: the pointer and count stay within scratch.
            let r = unsafe {
                (self.alsa.writei)(
                    self.pcm,
                    self.scratch[done..].as_ptr().cast(),
                    (self.scratch.len() - done) as c_ulong,
                )
            };
            if r < 0 {
                // SAFETY: pcm is open.
                let rr = unsafe { (self.alsa.recover)(self.pcm, r as c_int, 1) };
                if rr < 0 {
                    return Err(format!("speaker: {}", self.alsa.error(rr)));
                }
                continue;
            }
            done += r as usize;
        }
        Ok(())
    }

    fn drain(&mut self) -> Result<(), String> {
        // SAFETY: pcm is open.
        let r = unsafe { (self.alsa.drain)(self.pcm) };
        if r < 0 { Err(format!("speaker: {}", self.alsa.error(r))) } else { Ok(()) }
    }

    fn flush(&mut self) {
        // SAFETY: pcm is open.
        unsafe { (self.alsa.drop_)(self.pcm) };
    }
}

impl Drop for AlsaStream {
    fn drop(&mut self) {
        // SAFETY: pcm came from snd_pcm_open and is closed once.
        unsafe { (self.alsa.close)(self.pcm) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_conversion_round_trips() {
        let mut ints = Vec::new();
        to_i16(&[0.0, 0.5, -0.5, 2.0, -2.0], &mut ints);
        assert_eq!(ints, vec![0, 16383, -16383, 32767, -32767]);
        let mut back = [0.0; 5];
        from_i16(&ints, &mut back);
        assert!((back[1] - 0.5).abs() < 0.001);
        assert!((back[3] - 1.0).abs() < 0.001);
    }

    #[test]
    fn auto_names() {
        assert!(is_auto("auto") && is_auto("") && is_auto("Default"));
        assert!(!is_auto("hw:1,0"));
    }
}
