//! Microphone capture via cpal, run by one process-lifetime audio thread.
//!
//! Why one thread: cpal's WASAPI backend creates a single global device enumerator (a COM object)
//! on whichever thread first touches audio, inside that thread's COM apartment. If that thread
//! exits, the apartment dies with it and later recordings fail with RPC_E_CHANGED_MODE ("Cannot
//! change thread mode after it is set"). So every cpal call (enumeration, device lookup, stream)
//! runs on `voxelle-audio`, which joins the multithreaded apartment before cpal runs and never
//! exits. (cpal then gets RPC_E_CHANGED_MODE from its own STA attempt, which it accepts.)
//!
//! On Windows, `voxelle-audio` also registers an `IMMNotificationClient` on `IMMDeviceEnumerator`
//! so plugging in or connecting headphones/mics/speakers pushes real OS hotplug events to the UI
//! and invalidates stale idle streams immediately.
//!
//! The stream can optionally stay open for a while after a recording ("keep the mic ready"), so the
//! next dictation starts instantly. Bluetooth headsets need this: opening their mic switches them to
//! the hands-free profile and they deliver no audio for ~0.5–3 s. Between recordings the callback
//! drops samples; nothing is buffered unless a recording is active.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample};

use super::{downmix_into, level_from_samples, AudioCapture, AudioError, CapturedAudio, InputDevice};

/// Hard cap on one recording so a stuck hotkey cannot grow memory without bound.
const MAX_RECORDING_SECS: u64 = 15 * 60;
/// How long callers wait for the audio thread to open/close a device.
const DEVICE_TIMEOUT: Duration = Duration::from_secs(6);
/// Debounce window for bursty OS device-change events (e.g. Bluetooth A2DP + HFP activation).
const HOTPLUG_DEBOUNCE: Duration = Duration::from_millis(180);
/// `u64` sentinel for "no audio callback yet".
const NO_AUDIO: u64 = u64::MAX;

/// State shared between the realtime callback, the audio thread, and `CpalCapture`.
struct Shared {
    buffer: Mutex<Vec<f32>>,
    /// True while a recording is active; the callback only buffers then.
    recording: AtomicBool,
    level_bits: AtomicU32,
    disconnected: AtomicBool,
    /// Set (under this lock) once the stream is gone, so `start` never reuses a closed stream.
    closed: Mutex<bool>,
    /// Reference point for the two `_ms` timestamps below.
    epoch: Instant,
    recording_started_ms: AtomicU64,
    first_audio_ms: AtomicU64,
}

/// Pre-allocate a few seconds of capture buffer off the realtime audio thread to avoid
/// reallocations (and potential xruns) during the start of normal dictations.
const PREALLOC_RECORDING_SECS: usize = 5;

impl Shared {
    fn new() -> Self {
        Self {
            buffer: Mutex::new(Vec::new()),
            recording: AtomicBool::new(false),
            level_bits: AtomicU32::new(0),
            disconnected: AtomicBool::new(false),
            closed: Mutex::new(false),
            epoch: Instant::now(),
            recording_started_ms: AtomicU64::new(0),
            first_audio_ms: AtomicU64::new(NO_AUDIO),
        }
    }

    fn now_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    fn begin_recording(&self, sample_rate: u32) {
        let mut buf = self.buffer.lock().unwrap();
        buf.clear();
        let target = (sample_rate as usize).saturating_mul(PREALLOC_RECORDING_SECS);
        let cap = buf.capacity();
        if cap < target {
            buf.reserve(target - cap);
        }
        drop(buf);
        self.first_audio_ms.store(NO_AUDIO, Ordering::SeqCst);
        self.recording_started_ms.store(self.now_ms(), Ordering::SeqCst);
        self.recording.store(true, Ordering::SeqCst);
    }
}

// ---------- the audio thread ----------

enum Cmd {
    List(mpsc::Sender<Result<Vec<InputDevice>, AudioError>>),
    /// Close any open stream, then open `device_id` (None = system default) recording into `shared`.
    Open {
        device_id: Option<String>,
        shared: Arc<Shared>,
        reply: mpsc::Sender<Result<(u32, Option<String>), AudioError>>,
    },
    /// A recording ended; close after this long without a new one (None = keep open).
    Idle(Option<Duration>),
    /// A recording started on the open stream; cancel any pending close.
    Busy,
    /// Close the open stream (if any); acknowledge once the device is released.
    Close(Option<mpsc::Sender<()>>),
    /// OS audio endpoint topology or default device changed.
    DeviceEvent,
    /// Register the callback invoked (debounced) when input devices change.
    SetNotify(Arc<dyn Fn() + Send + Sync>),
}

struct OpenStreamState {
    stream: cpal::Stream,
    shared: Arc<Shared>,
    requested_id: Option<String>,
    resolved_id: Option<String>,
}

fn service() -> &'static mpsc::Sender<Cmd> {
    static SERVICE: OnceLock<mpsc::Sender<Cmd>> = OnceLock::new();
    SERVICE.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        let event_tx = tx.clone();
        std::thread::Builder::new()
            .name("voxelle-audio".into())
            .spawn(move || run_service(rx, event_tx))
            .expect("spawn audio thread");
        tx
    })
}

/// Register a callback invoked (debounced) whenever OS audio devices connect, disconnect, or
/// change default. Starts the audio thread if it is not already running.
pub fn watch_device_changes(on_change: impl Fn() + Send + Sync + 'static) {
    let _ = service().send(Cmd::SetNotify(Arc::new(on_change)));
}

/// Send a command and wait for its reply.
fn request<T>(make: impl FnOnce(mpsc::Sender<T>) -> Cmd) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    service().send(make(tx)).ok()?;
    rx.recv_timeout(DEVICE_TIMEOUT).ok()
}

#[cfg(windows)]
mod win_hotplug {
    use std::sync::mpsc::Sender;

    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{
        eAll, eCapture, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl,
        MMDeviceEnumerator, DEVICE_STATE, EDataFlow, ERole,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
    };
    use windows_core::{implement, Result as WinResult, PCWSTR};

    use super::Cmd;

    pub fn join_mta() {
        // SAFETY: called once at the start of the audio thread, before any COM use on it.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_err() {
            eprintln!("[voxelle] audio thread: CoInitializeEx failed ({hr:?})");
        }
    }

    #[implement(IMMNotificationClient)]
    struct Notifier {
        tx: Sender<Cmd>,
    }

    impl IMMNotificationClient_Impl for Notifier_Impl {
        fn OnDeviceStateChanged(&self, _device_id: &PCWSTR, _new_state: DEVICE_STATE) -> WinResult<()> {
            let _ = self.tx.send(Cmd::DeviceEvent);
            Ok(())
        }

        fn OnDeviceAdded(&self, _device_id: &PCWSTR) -> WinResult<()> {
            let _ = self.tx.send(Cmd::DeviceEvent);
            Ok(())
        }

        fn OnDeviceRemoved(&self, _device_id: &PCWSTR) -> WinResult<()> {
            let _ = self.tx.send(Cmd::DeviceEvent);
            Ok(())
        }

        fn OnDefaultDeviceChanged(
            &self,
            flow: EDataFlow,
            _role: ERole,
            _default_device_id: &PCWSTR,
        ) -> WinResult<()> {
            if flow == eCapture || flow == eAll {
                let _ = self.tx.send(Cmd::DeviceEvent);
            }
            Ok(())
        }

        fn OnPropertyValueChanged(&self, _device_id: &PCWSTR, _key: &PROPERTYKEY) -> WinResult<()> {
            Ok(())
        }
    }

    pub struct Watcher {
        enumerator: IMMDeviceEnumerator,
        client: IMMNotificationClient,
    }

    impl Watcher {
        pub fn start(tx: Sender<Cmd>) -> Option<Self> {
            // SAFETY: COM is initialized on the audio thread (join_mta).
            unsafe {
                let enumerator: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                        .map_err(|e| eprintln!("[voxelle] MMDeviceEnumerator failed: {e}"))
                        .ok()?;
                let client: IMMNotificationClient = Notifier { tx }.into();
                if let Err(e) = enumerator.RegisterEndpointNotificationCallback(&client) {
                    eprintln!("[voxelle] RegisterEndpointNotificationCallback failed: {e}");
                    return None;
                }
                Some(Self { enumerator, client })
            }
        }
    }

    impl Drop for Watcher {
        fn drop(&mut self) {
            unsafe {
                let _ = self.enumerator.UnregisterEndpointNotificationCallback(&self.client);
            }
        }
    }
}

fn close_current(current: &mut Option<OpenStreamState>) {
    if let Some(open) = current.take() {
        *open.shared.closed.lock().unwrap() = true;
        drop(open.stream); // releases the device
    }
}

fn next_timeout(a: Option<Instant>, b: Option<Instant>) -> Option<Instant> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (x, y) => x.or(y),
    }
}

/// If an idle-kept stream is open and no longer matches what a fresh `start()` would pick (e.g.
/// default input device changed to newly connected headphones, or a missing preferred headset came
/// back), close it so the next dictation uses the new device.
fn invalidate_stale_idle(current: &mut Option<OpenStreamState>) {
    let Some(open) = current.as_ref() else { return };
    let is_idle = {
        let _guard = open.shared.closed.lock().unwrap();
        !open.shared.recording.load(Ordering::SeqCst)
    };
    if !is_idle {
        return;
    }
    let stale = if open.shared.disconnected.load(Ordering::SeqCst) {
        true
    } else if let Some(req) = open.requested_id.as_deref() {
        if open.resolved_id.as_deref() != Some(req) {
            pick_device(Some(req)).is_ok()
        } else {
            pick_device(Some(req)).is_err()
        }
    } else {
        let current_default = cpal::default_host()
            .default_input_device()
            .and_then(|d| d.id().ok())
            .map(|id| id.to_string());
        current_default.is_some() && current_default != open.resolved_id
    };
    if stale {
        // Re-check idleness while holding `closed` so a concurrent `reuse()` starting a new
        // recording during `pick_device` is never torn down mid-dictation.
        let still_idle = {
            let mut closed = open.shared.closed.lock().unwrap();
            let idle = !open.shared.recording.load(Ordering::SeqCst);
            if idle {
                *closed = true;
            }
            idle
        };
        if still_idle {
            close_current(current);
        }
    }
}

fn run_service(rx: mpsc::Receiver<Cmd>, event_tx: mpsc::Sender<Cmd>) {
    #[cfg(windows)]
    win_hotplug::join_mta();
    #[cfg(windows)]
    let _watcher = win_hotplug::Watcher::start(event_tx);
    #[cfg(not(windows))]
    let _ = event_tx;

    let mut current: Option<OpenStreamState> = None;
    let mut close_at: Option<Instant> = None;
    let mut notify_at: Option<Instant> = None;
    let mut notify_cb: Option<Arc<dyn Fn() + Send + Sync>> = None;

    loop {
        let deadline = next_timeout(close_at, notify_at);
        let cmd = match deadline {
            Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match cmd {
            Ok(Cmd::List(reply)) => {
                let _ = reply.send(list_devices());
            }
            Ok(Cmd::Open { device_id, shared, reply }) => {
                close_current(&mut current);
                close_at = None;
                match open_stream(device_id.as_deref(), &shared) {
                    Ok((stream, rate, resolved_id)) => {
                        let out_id = resolved_id.clone();
                        current = Some(OpenStreamState {
                            stream,
                            shared,
                            requested_id: device_id,
                            resolved_id,
                        });
                        let _ = reply.send(Ok((rate, out_id)));
                    }
                    Err(e) => {
                        let _ = reply.send(Err(e));
                    }
                }
            }
            Ok(Cmd::Idle(linger)) => close_at = linger.map(|d| Instant::now() + d),
            Ok(Cmd::Busy) => close_at = None,
            Ok(Cmd::Close(ack)) => {
                close_current(&mut current);
                close_at = None;
                if let Some(ack) = ack {
                    let _ = ack.send(());
                }
            }
            Ok(Cmd::DeviceEvent) => {
                notify_at = Some(Instant::now() + HOTPLUG_DEBOUNCE);
            }
            Ok(Cmd::SetNotify(cb)) => {
                notify_cb = Some(cb);
            }
            Err(RecvTimeoutError::Timeout) => {
                let now = Instant::now();
                if close_at.is_some_and(|at| now >= at) {
                    close_at = None;
                    let idle = current.as_ref().is_some_and(|open| {
                        let mut closed = open.shared.closed.lock().unwrap();
                        let idle = !open.shared.recording.load(Ordering::SeqCst);
                        if idle {
                            *closed = true;
                        }
                        idle
                    });
                    if idle {
                        close_current(&mut current);
                    }
                }
                if notify_at.is_some_and(|at| now >= at) {
                    notify_at = None;
                    invalidate_stale_idle(&mut current);
                    if let Some(cb) = notify_cb.as_ref() {
                        cb();
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    close_current(&mut current);
}

fn open_with_config(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    format: SampleFormat,
    shared: &Arc<Shared>,
) -> Result<cpal::Stream, AudioError> {
    let s = shared.clone();
    let stream = match format {
        SampleFormat::F32 => build_stream::<f32>(device, config, s),
        SampleFormat::I16 => build_stream::<i16>(device, config, s),
        SampleFormat::U16 => build_stream::<u16>(device, config, s),
        SampleFormat::I32 => build_stream::<i32>(device, config, s),
        SampleFormat::I8 => build_stream::<i8>(device, config, s),
        SampleFormat::U8 => build_stream::<u8>(device, config, s),
        SampleFormat::F64 => build_stream::<f64>(device, config, s),
        other => return Err(AudioError::Unavailable(format!("unsupported sample format {other}"))),
    }
    .map_err(map_err)?;
    shared.begin_recording(config.sample_rate); // before play(): the first callback already belongs to the recording
    if let Err(e) = stream.play() {
        shared.recording.store(false, Ordering::SeqCst);
        return Err(map_err(e));
    }
    Ok(stream)
}

fn open_device_stream(
    target_id: Option<&str>,
    shared: &Arc<Shared>,
) -> Result<(cpal::Stream, u32, Option<String>), AudioError> {
    let device = pick_device(target_id)?;
    let resolved_id = device.id().ok().map(|i| i.to_string());
    let default_err = match device.default_input_config() {
        Ok(supported) => {
            let config = supported.config();
            match open_with_config(&device, &config, supported.sample_format(), shared) {
                Ok(stream) => return Ok((stream, config.sample_rate, resolved_id)),
                Err(e) => e,
            }
        }
        Err(e) => map_err(e),
    };

    if let Ok(ranges) = device.supported_input_configs() {
        let mut candidates: Vec<_> = ranges.collect();
        candidates.sort_by_key(|r| {
            let fmt_rank = match r.sample_format() {
                SampleFormat::F32 => 0,
                SampleFormat::I16 => 1,
                _ => 2,
            };
            let rate_ok = (16_000..=48_000).contains(&r.max_sample_rate()) as u8;
            (fmt_rank, 1 - rate_ok, r.channels())
        });
        for range in candidates.into_iter().take(4) {
            let rate = range.max_sample_rate().clamp(range.min_sample_rate(), 48_000);
            let supported = range.with_sample_rate(rate);
            let config = supported.config();
            if let Ok(stream) = open_with_config(&device, &config, supported.sample_format(), shared) {
                return Ok((stream, config.sample_rate, resolved_id));
            }
        }
    }

    Err(default_err)
}

fn open_stream(
    device_id: Option<&str>,
    shared: &Arc<Shared>,
) -> Result<(cpal::Stream, u32, Option<String>), AudioError> {
    if let Some(id) = device_id {
        // If a saved device ID is missing/unplugged right now, fall back to default immediately
        // instead of burning 500 ms retrying a disconnected endpoint ID.
        if let Err(e) = pick_device(Some(id)) {
            eprintln!("[voxelle] requested device unavailable ({e}); using system default input");
            return open_stream(None, shared);
        }
    }

    // Bluetooth headsets often take 200-900 ms to activate the Hands-Free AG capture endpoint on
    // Windows, or Windows may momentarily have no default endpoint while switching devices.
    let delays_ms = [150u64, 350];
    let mut last_err = match open_device_stream(device_id, shared) {
        Ok(res) => return Ok(res),
        Err(e) => e,
    };

    for wait in delays_ms {
        if matches!(last_err, AudioError::PermissionDenied) {
            return Err(last_err);
        }
        eprintln!("[voxelle] audio stream init failed ({last_err}); retrying in {wait} ms...");
        std::thread::sleep(Duration::from_millis(wait));
        match open_device_stream(device_id, shared) {
            Ok(res) => return Ok(res),
            Err(e) => last_err = e,
        }
    }

    if device_id.is_some() {
        eprintln!("[voxelle] requested device failed ({last_err}); falling back to system default input");
        return open_stream(None, shared);
    }

    Err(last_err)
}

fn map_err(e: cpal::Error) -> AudioError {
    match e.kind() {
        ErrorKind::PermissionDenied => AudioError::PermissionDenied,
        ErrorKind::DeviceNotAvailable => AudioError::NoDevice(e.to_string()),
        _ => AudioError::Unavailable(e.to_string()),
    }
}

fn pick_device(device_id: Option<&str>) -> Result<cpal::Device, AudioError> {
    let host = cpal::default_host();
    match device_id {
        Some(id) => {
            if let Ok(parsed) = id.parse() {
                if let Some(dev) = host.device_by_id(&parsed) {
                    return Ok(dev);
                }
            }
            if let Ok(mut devices) = host.input_devices() {
                if let Some(dev) = devices.find(|d| d.id().ok().is_some_and(|did| did.to_string() == id)) {
                    return Ok(dev);
                }
            }
            Err(AudioError::NoDevice(format!("device not found: {id}")))
        }
        None => {
            let dev = host
                .default_input_device()
                .or_else(|| host.input_devices().ok().and_then(|mut ds| ds.next()))
                .ok_or_else(|| AudioError::NoDevice("no default microphone available".into()))?;
            // Resolve "the default" to the concrete endpoint. cpal opens its virtual default device
            // through ActivateAudioInterfaceAsync, which on the dev machine started failing with
            // RPC_E_CHANGED_MODE after a few recordings and then on every one; the concrete
            // endpoint goes through IMMDevice::Activate, which does not.
            Ok(dev
                .id()
                .ok()
                .and_then(|id| host.device_by_id(&id))
                .unwrap_or(dev))
        }
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    shared: Arc<Shared>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let max_samples = (config.sample_rate as u64 * MAX_RECORDING_SECS) as usize;
    let err_shared = shared.clone();
    let mut scratch: Vec<f32> = Vec::new();
    let mut mono: Vec<f32> = Vec::new();
    device.build_input_stream(
        config.clone(),
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            if !shared.recording.load(Ordering::Relaxed) {
                return; // between recordings: drop samples, keep nothing
            }
            scratch.clear();
            scratch.extend(data.iter().map(|s| s.to_sample::<f32>()));
            mono.clear();
            downmix_into(&scratch, channels, &mut mono);
            if !mono.is_empty() && shared.first_audio_ms.load(Ordering::Relaxed) == NO_AUDIO {
                shared.first_audio_ms.store(shared.now_ms(), Ordering::Relaxed);
            }
            shared
                .level_bits
                .store(level_from_samples(&mono).to_bits(), Ordering::Relaxed);
            // try_lock: never block the realtime callback for long.
            if let Ok(mut buf) = shared.buffer.try_lock() {
                let room = max_samples.saturating_sub(buf.len());
                buf.extend_from_slice(&mono[..mono.len().min(room)]);
            }
        },
        move |err: cpal::Error| {
            if matches!(
                err.kind(),
                ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated
            ) {
                err_shared.disconnected.store(true, Ordering::Relaxed);
            }
        },
        None,
    )
}

fn list_devices() -> Result<Vec<InputDevice>, AudioError> {
    let host = cpal::default_host();
    let default_id = host
        .default_input_device()
        .and_then(|d| d.id().ok())
        .map(|id| id.to_string());
    let devices = host.input_devices().map_err(map_err)?;
    let mut out: Vec<InputDevice> = devices
        .filter_map(|d| {
            let id = d.id().ok()?.to_string();
            let name = d
                .description()
                .map(|desc| desc.name().to_string())
                .unwrap_or_else(|_| id.clone());
            Some(InputDevice {
                is_default: default_id.as_deref() == Some(id.as_str()),
                id,
                name,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    Ok(out)
}

// ---------- the AudioCapture handle ----------

struct Active {
    shared: Arc<Shared>,
    sample_rate: u32,
    requested_id: Option<String>,
    resolved_id: Option<String>,
}

pub struct CpalCapture {
    active: Option<Active>,
    /// How long to keep the stream open after a recording. Zero = release the mic immediately.
    keep_open: Duration,
}

impl Default for CpalCapture {
    fn default() -> Self {
        Self { active: None, keep_open: Duration::ZERO }
    }
}

impl CpalCapture {
    pub fn new() -> Self {
        Self::default()
    }

    /// Close the stream (if any) and wait for the device to be released.
    fn close(&mut self) {
        if self.active.take().is_some() {
            let _ = request(|ack| Cmd::Close(Some(ack)));
        }
    }

    /// Try to start a recording on the already-open stream for `device_id`.
    fn reuse(&mut self, device_id: Option<&str>) -> bool {
        let Some(active) = &self.active else { return false };
        if active.requested_id.as_deref() != device_id
            || active.shared.disconnected.load(Ordering::SeqCst)
        {
            return false;
        }
        // If we previously fell back from a requested device, don't reuse the fallback blindly.
        if device_id.is_some() && active.resolved_id.as_deref() != device_id {
            return false;
        }
        // Holding `closed` blocks the audio thread's idle-timeout / hotplug close until we claim it.
        let closed = active.shared.closed.lock().unwrap();
        if *closed || service().send(Cmd::Busy).is_err() {
            return false;
        }
        active.shared.begin_recording(active.sample_rate);
        true
    }

    fn open(&mut self, device_id: Option<&str>) -> Result<(), AudioError> {
        let shared = Arc::new(Shared::new());
        let reply = request(|reply| Cmd::Open {
            device_id: device_id.map(str::to_owned),
            shared: shared.clone(),
            reply,
        });
        match reply {
            Some(Ok((sample_rate, resolved_id))) => {
                self.active = Some(Active {
                    shared,
                    sample_rate,
                    requested_id: device_id.map(str::to_owned),
                    resolved_id,
                });
                Ok(())
            }
            Some(Err(e)) => Err(e),
            None => {
                // Queue a close so a late-opening device is released rather than left open.
                let _ = service().send(Cmd::Close(None));
                Err(AudioError::Unavailable("microphone did not start within 6 s".into()))
            }
        }
    }

    /// End the current recording and hand back its samples. The stream stays open per
    /// `keep_open` when `keep` is set, else the mic is released before returning.
    fn end_recording(&mut self, keep: bool) -> Option<(Vec<f32>, u32, bool)> {
        let active = self.active.as_ref()?;
        if !active.shared.recording.swap(false, Ordering::SeqCst) {
            return None;
        }
        let pcm = std::mem::take(&mut *active.shared.buffer.lock().unwrap());
        let disconnected = active.shared.disconnected.load(Ordering::SeqCst);
        let sample_rate = active.sample_rate;
        if keep && !self.keep_open.is_zero() && !disconnected {
            let linger = (self.keep_open != Duration::MAX).then_some(self.keep_open);
            if service().send(Cmd::Idle(linger)).is_err() {
                self.close();
            }
        } else {
            self.close();
        }
        Some((pcm, sample_rate, disconnected))
    }
}

impl AudioCapture for CpalCapture {
    fn list_input_devices(&self) -> Result<Vec<InputDevice>, AudioError> {
        request(Cmd::List).unwrap_or_else(|| Err(AudioError::Unavailable("audio thread did not respond".into())))
    }

    fn start(&mut self, device_id: Option<&str>) -> Result<(), AudioError> {
        if self.is_capturing() {
            return Err(AudioError::Unavailable("already recording".into()));
        }
        if self.reuse(device_id) {
            return Ok(());
        }
        self.close(); // different device, disconnected, or idle-closed
        self.open(device_id)
    }

    fn stop(&mut self) -> Result<CapturedAudio, AudioError> {
        let (pcm, sample_rate, disconnected) = self.end_recording(true).ok_or(AudioError::NotRecording)?;
        if pcm.is_empty() && disconnected {
            return Err(AudioError::Disconnected);
        }
        Ok(CapturedAudio { pcm, sample_rate })
    }

    fn abort(&mut self) {
        // Cancel/error: always release the mic, even with "keep ready" on.
        self.end_recording(false);
        self.close();
    }

    fn level(&self) -> f32 {
        self.active
            .as_ref()
            .filter(|a| a.shared.recording.load(Ordering::Relaxed))
            .map(|a| f32::from_bits(a.shared.level_bits.load(Ordering::Relaxed)))
            .unwrap_or(0.0)
    }

    fn is_capturing(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.shared.recording.load(Ordering::SeqCst))
    }

    fn disconnected(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.shared.disconnected.load(Ordering::Relaxed))
    }

    fn first_audio_ms(&self) -> Option<u64> {
        let s = &self.active.as_ref()?.shared;
        let first = s.first_audio_ms.load(Ordering::Relaxed);
        (first != NO_AUDIO).then(|| first.saturating_sub(s.recording_started_ms.load(Ordering::Relaxed)))
    }

    fn set_keep_open(&mut self, keep: Duration) {
        self.keep_open = keep;
        if keep.is_zero() && !self.is_capturing() {
            self.close(); // turning the option off releases an idle mic right away
        }
    }

    fn is_open(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| !*a.shared.closed.lock().unwrap())
    }
}

impl Drop for CpalCapture {
    fn drop(&mut self) {
        self.close(); // release the mic on app exit
    }
}
