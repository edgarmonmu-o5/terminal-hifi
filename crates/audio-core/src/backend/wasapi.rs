//! WASAPI para Windows. Salida compartida con conversión automática de PCM o modo exclusivo
//! con soporte para:
//! - Temporización dual: **`EventsExclusive`** (mínima latencia) y **`PollingExclusive`**
//!   (máxima compatibilidad con DACs USB).
//! - **Control de volumen por hardware del DAC** (`IAudioEndpointVolume` cuando el endpoint
//!   declara `ENDPOINT_HARDWARE_SUPPORT_VOLUME`), manteniendo los samples PCM 100% intactos.
//! - Selección por `device_id` exacto o subcadena del nombre legible.
//! - Detección lock-free de desconexión en caliente (`device_lost`), vaciado inmediato en `seek`
//!   (`flush_ring`) y tap lock-free para espectro FFT de 64 bandas.
//!
//! Todos los objetos COM del flujo se crean y destruyen dentro del hilo `thfi-render` (MTA).
//! El bucle en tiempo real no realiza asignaciones en el heap, no adquiere locks y no escribe logs.

use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use wasapi::{
    AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED, AUDCLNT_E_UNSUPPORTED_FORMAT,
    AudioClient, AudioRenderClient, Device, DeviceEnumerator, Direction, Handle, SampleType,
    StreamMode, WasapiError, WaveFormat,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{ENDPOINT_HARDWARE_SUPPORT_VOLUME, IMMDevice};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::Interface;

use crate::backend::{
    AudioBackend, DeviceInfo, OutputStream, RenderSource, SharedState, StreamRequest,
};
use crate::error::{AudioError, Result};
use crate::format::{
    ContainerFormat, NegotiatedFormat, candidate_containers_for_format, pack_into,
};
use crate::meter::MeterAccumulator;
use crate::signal_path::WasapiTimingMode;
use crate::spectrum::push_fft_tap_rt;

/// Nombre de tarea MMCSS `"Pro Audio\0"` en UTF-16LE para elevar la prioridad del hilo de audio.
const PRO_AUDIO_TASK_UTF16: &[u16] = &[
    b'P' as u16,
    b'r' as u16,
    b'o' as u16,
    b' ' as u16,
    b'A' as u16,
    b'u' as u16,
    b'd' as u16,
    b'i' as u16,
    b'o' as u16,
    0,
];

/// Nombre de tarea MMCSS `"Audio\0"` en UTF-16LE para el hilo decodificador (`thfi-decode`).
const AUDIO_TASK_UTF16: &[u16] = &[
    b'A' as u16,
    b'u' as u16,
    b'd' as u16,
    b'i' as u16,
    b'o' as u16,
    0,
];

const THREAD_INFO_POWER_THROTTLING: u32 = 4;
const THREAD_POWER_THROTTLING_CURRENT_VERSION: u32 = 1;
const THREAD_POWER_THROTTLING_EXECUTION_SPEED: u32 = 0x1;

#[repr(C)]
struct ThreadPowerThrottlingState {
    version: u32,
    control_mask: u32,
    state_mask: u32,
}

#[link(name = "avrt")]
unsafe extern "system" {
    fn AvSetMmThreadCharacteristicsW(task_name: *const u16, task_index: *mut u32) -> *mut c_void;
    fn AvRevertMmThreadCharacteristics(avrt_handle: *mut c_void) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThread() -> *mut c_void;
    fn SetThreadInformation(
        thread: *mut c_void,
        info_class: u32,
        info: *const c_void,
        info_size: u32,
    ) -> i32;
}

/// Guardia RAII para registrar y revertir la prioridad MMCSS del hilo actual.
struct MmcssGuard {
    handle: *mut c_void,
}

impl MmcssGuard {
    fn register_task(task_utf16: &[u16]) -> Option<Self> {
        let mut task_index: u32 = 0;
        // SAFETY: `task_utf16` es una cadena UTF-16 válida terminada en nulo
        // y `task_index` apunta a un `u32` válido en la pila.
        let handle = unsafe { AvSetMmThreadCharacteristicsW(task_utf16.as_ptr(), &mut task_index) };
        if handle.is_null() {
            None
        } else {
            Some(Self { handle })
        }
    }

    fn register_pro_audio() -> Option<Self> {
        Self::register_task(PRO_AUDIO_TASK_UTF16)
    }
}

/// Desactiva el estrangulamiento EcoQoS (`ThreadPowerThrottling`) para el hilo actual en Windows 10/11.
fn disable_thread_power_throttling() {
    let state = ThreadPowerThrottlingState {
        version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        control_mask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        state_mask: 0,
    };
    // SAFETY: `GetCurrentThread()` devuelve el pseudo-handle del hilo actual y `state` es válido.
    unsafe {
        let _ = SetThreadInformation(
            GetCurrentThread(),
            THREAD_INFO_POWER_THROTTLING,
            (&raw const state).cast::<c_void>(),
            std::mem::size_of::<ThreadPowerThrottlingState>() as u32,
        );
    }
}

/// Guardia RAII de QoS multimedia para `thfi-decode` en Windows (inmune a Ahorro de Energía).
pub struct DecodeThreadQoSGuard {
    _mmcss: Option<MmcssGuard>,
}

impl DecodeThreadQoSGuard {
    pub fn register() -> Self {
        disable_thread_power_throttling();
        let mmcss = MmcssGuard::register_task(AUDIO_TASK_UTF16);
        Self { _mmcss: mmcss }
    }
}

impl Drop for MmcssGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: `self.handle` fue devuelto por `AvSetMmThreadCharacteristicsW` en este hilo.
            unsafe {
                AvRevertMmThreadCharacteristics(self.handle);
            }
        }
    }
}

fn init_com_mta() {
    // SAFETY: Inicialización estándar COM MTA por hilo; `RPC_E_CHANGED_MODE` es inocuo.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

/// Error ligero sin asignaciones usado dentro del bucle de tiempo real.
#[derive(Clone, Copy, Debug)]
enum RtLoopError {
    WaitEvent,
    QuerySpace,
    WriteDevice,
}

/// Backend WASAPI Exclusivo para Windows.
#[derive(Default)]
pub struct WasapiBackend;

impl WasapiBackend {
    /// Crea una nueva instancia del backend WASAPI Exclusivo.
    pub fn new() -> Self {
        Self
    }
    fn endpoints() -> Result<Vec<DeviceInfo>> {
        init_com_mta();

        let enumerator = DeviceEnumerator::new().map_err(map_wasapi_err)?;
        let default_id = enumerator
            .get_default_device(Direction::Render)
            .ok()
            .and_then(|d| d.get_id().ok());

        let collection = enumerator
            .get_device_collection(Direction::Render)
            .map_err(map_wasapi_err)?;
        let count = collection.get_nbr_devices().map_err(map_wasapi_err)?;

        let mut devices = Vec::with_capacity(count as usize);
        for idx in 0..count {
            let dev = collection
                .get_device_at_index(idx)
                .map_err(map_wasapi_err)?;
            let id = dev.get_id().map_err(map_wasapi_err)?;
            let name = dev
                .get_friendlyname()
                .unwrap_or_else(|_| String::from("Dispositivo sin nombre"));
            let is_default = default_id.as_deref() == Some(id.as_str());
            devices.push(DeviceInfo {
                id,
                name,
                is_default,
            });
        }

        Ok(devices)
    }
}

impl AudioBackend for WasapiBackend {
    fn name(&self) -> &'static str {
        "WASAPI Exclusivo"
    }

    fn list_devices(&self) -> Result<Vec<DeviceInfo>> {
        let endpoints = Self::endpoints();
        #[cfg(feature = "asio")]
        {
            // ASIO-only DACs can still work if the Windows Audio service
            // is stopped or the endpoint enumerator is unavailable.
            let mut asio = super::asio::windows::devices();
            if !asio.is_empty() {
                let mut devices = endpoints.unwrap_or_default();
                devices.append(&mut asio);
                return Ok(devices);
            }
        }
        endpoints
    }

    fn open(&mut self, req: &StreamRequest, src: RenderSource) -> Result<Box<dyn OutputStream>> {
        #[cfg(feature = "asio")]
        if let Some(id) = req.device.as_deref().and_then(|s| s.strip_prefix("asio:")) {
            return super::asio::windows::open(req, src, id);
        }
        let req_owned = req.clone();
        let shared = Arc::clone(&src.shared);
        let (tx, rx) = mpsc::sync_channel::<Result<(NegotiatedFormat, String)>>(1);

        let join = thread::Builder::new()
            .name("thfi-render".into())
            .spawn(move || render_thread_main(req_owned, src, tx))
            .map_err(AudioError::Io)?;

        match rx.recv() {
            Ok(Ok((negotiated, device_id))) => Ok(Box::new(WasapiStream {
                device_id,
                negotiated,
                shared,
                join: Some(join),
            })),
            Ok(Err(err)) => {
                let _ = join.join();
                Err(err)
            }
            Err(_) => {
                let _ = join.join();
                Err(AudioError::Backend(
                    "el hilo de render finalizó antes de completar la negociación".into(),
                ))
            }
        }
    }
}

/// Flujo activo de reproducción WASAPI Exclusivo.
pub struct WasapiStream {
    device_id: String,
    negotiated: NegotiatedFormat,
    shared: Arc<SharedState>,
    join: Option<JoinHandle<Result<()>>>,
}

impl OutputStream for WasapiStream {
    fn negotiated(&self) -> &NegotiatedFormat {
        &self.negotiated
    }

    fn is_finished(&self) -> bool {
        self.shared.finished.load(Ordering::Acquire)
    }

    fn endpoint_id(&self) -> Option<&str> {
        Some(&self.device_id)
    }

    fn hardware_volume(&self) -> Option<f32> {
        if !self.negotiated.hardware_volume_supported {
            return None;
        }
        get_endpoint_hw_volume(&self.device_id)
    }

    fn set_hardware_volume(&self, scalar: f32) -> Result<bool> {
        if !self.negotiated.hardware_volume_supported {
            return Ok(false);
        }
        set_endpoint_hw_volume(&self.device_id, scalar.clamp(0.0, 1.0))
    }

    fn stop(mut self: Box<Self>) -> Result<()> {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(handle) = self.join.take() {
            match handle.join() {
                Ok(res) => res,
                Err(_) => Err(AudioError::StreamFailed(
                    "pánico en el hilo de salida WASAPI".into(),
                )),
            }
        } else {
            Ok(())
        }
    }
}

impl Drop for WasapiStream {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

/// Punto de entrada del hilo `thfi-render`.
fn render_thread_main(
    req: StreamRequest,
    mut src: RenderSource,
    ready_tx: mpsc::SyncSender<Result<(NegotiatedFormat, String)>>,
) -> Result<()> {
    init_com_mta();

    let _mmcss = match MmcssGuard::register_pro_audio() {
        Some(g) => Some(g),
        None => {
            log::warn!(
                "no se pudo registrar el hilo de audio en MMCSS ('Pro Audio'); se continúa con prioridad normal"
            );
            None
        }
    };

    let setup = match setup_wasapi_client(&req) {
        Ok(s) => s,
        Err(err) => {
            src.shared.finished.store(true, Ordering::Release);
            let _ = ready_tx.send(Err(err));
            return Ok(());
        }
    };

    let negotiated = setup.negotiated.clone();
    let device_id = setup.device_id;
    // Shared events can wake several times per buffer. Drain a whole
    // endpoint buffer after EOF instead of assuming two exclusive periods.
    let shared_mode = !negotiated.exclusive;
    let container = negotiated.container;
    let channels = negotiated.channels as usize;
    let buf_frames = setup.buffer_frames as usize;
    let blockalign = setup.blockalign;
    let timing_mode = negotiated.timing_mode;
    let poll_sleep = Duration::from_millis(
        (250 * u64::from(setup.buffer_frames) / u64::from(negotiated.sample_rate).max(1)).max(4),
    );

    // Preasignación estricta antes de entrar al bucle en tiempo real.
    let mut samples = vec![0i32; buf_frames * channels];
    let mut bytes = vec![0u8; buf_frames * blockalign];
    let mut meter = MeterAccumulator::new(negotiated.sample_rate, negotiated.channels);

    let audio_client = setup.audio_client;
    let render_client = setup.render_client;
    let h_event = setup.h_event;

    if ready_tx.send(Ok((negotiated, device_id))).is_err() {
        src.shared.finished.store(true, Ordering::Release);
        return Ok(());
    }

    // Pre-llenado inicial del buffer del dispositivo antes de arrancar el reloj del DAC.
    let initial_frames = match audio_client.get_available_space_in_frames() {
        Ok(f) => f,
        Err(e) => {
            src.shared.device_lost.store(true, Ordering::Release);
            src.shared.finished.store(true, Ordering::Release);
            return Err(AudioError::StreamFailed(format!(
                "error al consultar espacio inicial del buffer: {e}"
            )));
        }
    };

    let prefill_frames = match timing_mode {
        WasapiTimingMode::Events => initial_frames,
        // En PollingExclusive llenamos el 50% para evitar envolver el cursor cíclico a 0.
        WasapiTimingMode::Polling => (initial_frames / 2).max(1),
    };

    if let Err(err) = fill_and_write(
        prefill_frames,
        buf_frames,
        channels,
        blockalign,
        container,
        &mut samples,
        &mut bytes,
        &mut meter,
        &mut src,
        &render_client,
    ) {
        src.shared.device_lost.store(true, Ordering::Release);
        src.shared.finished.store(true, Ordering::Release);
        return Err(rt_err_to_audio_err(err));
    }

    if let Err(e) = audio_client.start_stream() {
        src.shared.device_lost.store(true, Ordering::Release);
        src.shared.finished.store(true, Ordering::Release);
        return Err(AudioError::StreamFailed(format!(
            "no se pudo iniciar el flujo WASAPI: {e}"
        )));
    }

    // Bucle de tiempo real: prohibidas asignaciones de heap, locks y logs.
    let mut drain_periods: u32 = 0;
    let mut shared_drain = 0usize;
    let mut stalled_polls: u32 = 0;
    let mut loop_error: Option<RtLoopError> = None;

    loop {
        if src.shared.stop.load(Ordering::Acquire) {
            break;
        }

        if timing_mode == WasapiTimingMode::Polling {
            thread::sleep(poll_sleep);
            if src.shared.stop.load(Ordering::Acquire) {
                break;
            }
        }

        let step = run_rt_iteration(|| {
            match timing_mode {
                WasapiTimingMode::Events => {
                    if let Some(ev) = &h_event
                        && ev.wait_for_event(2000).is_err()
                    {
                        return Err(RtLoopError::WaitEvent);
                    }
                    if src.shared.stop.load(Ordering::Acquire) {
                        return Ok(true);
                    }
                    let avail = audio_client
                        .get_available_space_in_frames()
                        .map_err(|_| RtLoopError::QuerySpace)?;
                    if drain_periods > 0 {
                        shared_drain += avail as usize;
                    }
                    fill_and_write(
                        avail,
                        buf_frames,
                        channels,
                        blockalign,
                        container,
                        &mut samples,
                        &mut bytes,
                        &mut meter,
                        &mut src,
                        &render_client,
                    )?;
                }
                WasapiTimingMode::Polling => {
                    let raw_avail = audio_client
                        .get_available_space_in_frames()
                        .map_err(|_| RtLoopError::QuerySpace)?;
                    // Margen de guarda en buffers cíclicos WaveRT potencia de 2: nunca llenar
                    // al 100% (`padding == buffer_frames`) para evitar que `write_ptr % N == play_ptr % N`
                    // congele `GetCurrentPadding` en controladores Realtek HDA.
                    let poll_guard = ((buf_frames as u32) / 8)
                        .max(64)
                        .min((buf_frames as u32) / 2);
                    let to_write = raw_avail.saturating_sub(poll_guard);
                    if to_write > 0 {
                        stalled_polls = 0;
                        fill_and_write(
                            to_write,
                            buf_frames,
                            channels,
                            blockalign,
                            container,
                            &mut samples,
                            &mut bytes,
                            &mut meter,
                            &mut src,
                            &render_client,
                        )?;
                    } else if raw_avail > 0
                        || src.shared.paused.load(Ordering::Relaxed)
                        || src.shared.eos.load(Ordering::Acquire)
                    {
                        stalled_polls = 0;
                    } else {
                        stalled_polls = stalled_polls.saturating_add(1);
                        if stalled_polls > 100 {
                            return Err(RtLoopError::QuerySpace);
                        }
                    }
                }
            }

            if src.shared.eos.load(Ordering::Acquire) && src.samples.is_empty() {
                drain_periods = drain_periods.saturating_add(1);
                let target_drain = match timing_mode {
                    WasapiTimingMode::Events => 2,
                    WasapiTimingMode::Polling => 6,
                };
                let drained = if shared_mode {
                    shared_drain >= buf_frames
                } else {
                    drain_periods >= target_drain
                };
                if drained {
                    return Ok(true);
                }
            } else {
                drain_periods = 0;
                shared_drain = 0;
            }

            Ok(false)
        });

        match step {
            Ok(true) => break,
            Ok(false) => {}
            Err(err) => {
                src.shared.device_lost.store(true, Ordering::Release);
                loop_error = Some(err);
                break;
            }
        }
    }

    let _ = audio_client.stop_stream();
    src.shared.finished.store(true, Ordering::Release);

    if let Some(err) = loop_error {
        let audio_err = rt_err_to_audio_err(err);
        log::error!("{audio_err}");
        Err(audio_err)
    } else {
        Ok(())
    }
}

#[inline]
fn run_rt_iteration<F, T>(f: F) -> T
where
    F: FnOnce() -> T,
{
    #[cfg(feature = "rt-alloc-check")]
    {
        assert_no_alloc::assert_no_alloc(f)
    }
    #[cfg(not(feature = "rt-alloc-check"))]
    {
        f()
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn fill_and_write(
    avail_frames: u32,
    max_frames: usize,
    channels: usize,
    blockalign: usize,
    container: ContainerFormat,
    samples: &mut [i32],
    bytes: &mut [u8],
    meter: &mut MeterAccumulator,
    src: &mut RenderSource,
    render_client: &AudioRenderClient,
) -> std::result::Result<(), RtLoopError> {
    let frames = (avail_frames as usize).min(max_frames);
    if frames == 0 {
        return Ok(());
    }
    let n_samples = frames * channels;
    let consumed = src.fill(&mut samples[..n_samples], channels);
    meter.process(&samples[..n_samples], &mut src.meter);

    if let Some(fft_tap) = &mut src.fft_tap {
        push_fft_tap_rt(&samples[..n_samples], channels, fft_tap);
    }

    let n_bytes = frames * blockalign;
    pack_into(&samples[..n_samples], &mut bytes[..n_bytes], container);

    render_client
        .write_to_device(&bytes[..n_bytes], None)
        .map_err(|_| RtLoopError::WriteDevice)?;
    src.shared
        .frames_played
        .fetch_add(consumed as u64, Ordering::Release);
    Ok(())
}

struct WasapiSetup {
    device_id: String,
    audio_client: AudioClient,
    render_client: AudioRenderClient,
    h_event: Option<Handle>,
    buffer_frames: u32,
    blockalign: usize,
    negotiated: NegotiatedFormat,
}

fn setup_wasapi_client(req: &StreamRequest) -> Result<WasapiSetup> {
    let enumerator = DeviceEnumerator::new().map_err(map_wasapi_err)?;
    let device = select_device(&enumerator, req.device.as_deref())?;
    let device_id = device.get_id().map_err(map_wasapi_err)?;
    let device_name = device
        .get_friendlyname()
        .unwrap_or_else(|_| String::from("Dispositivo de salida"));
    if req.shared_mode {
        return setup_shared(req, &device, device_id, device_name);
    }
    let hw_vol_supported = query_endpoint_hardware_volume_support(&device);

    let mut audio_client = device.get_iaudioclient().map_err(map_wasapi_err)?;

    let candidates = candidate_containers_for_format(req.format);
    let mut chosen: Option<(WaveFormat, ContainerFormat, u32, bool)> = None;

    // 1) Intentar siempre la frecuencia exacta del archivo primero.
    for &(container, bit_perfect) in &candidates {
        let desired = WaveFormat::new(
            container.store_bits() as usize,
            container.valid_bits() as usize,
            SampleType::Int,
            req.format.sample_rate as usize,
            req.format.channels as usize,
            None,
        );
        if let Ok(accepted) = audio_client.is_supported_exclusive_with_quirks(&desired) {
            chosen = Some((accepted, container, req.format.sample_rate, bit_perfect));
            break;
        }
    }

    // 2) Fallback opcional de frecuencia EN MODO EXCLUSIVO (solo si `allow_rate_fallback && !is_dop`).
    if chosen.is_none() && req.allow_rate_fallback && !req.format.is_dop {
        // Para fuentes <= 96 kHz (ej. DSD->PCM 88.2 kHz o FLAC 44.1 kHz) evitamos subir
        // innecesariamente a 192 kHz cuando 96/48 kHz cubren todo el ancho de banda útil.
        let fallback_rates: &[u32] = match (
            req.format.sample_rate.is_multiple_of(44_100),
            req.format.sample_rate <= 96_000,
        ) {
            (true, true) => &[176_400, 88_200, 44_100, 96_000, 48_000, 192_000],
            (true, false) => &[176_400, 88_200, 44_100, 192_000, 96_000, 48_000],
            (false, true) => &[96_000, 48_000, 192_000, 88_200, 44_100, 176_400],
            (false, false) => &[192_000, 96_000, 48_000, 176_400, 88_200, 44_100],
        };

        'outer: for &rate in fallback_rates {
            if rate == req.format.sample_rate {
                continue;
            }
            for &(container, _) in &candidates {
                let desired = WaveFormat::new(
                    container.store_bits() as usize,
                    container.valid_bits() as usize,
                    SampleType::Int,
                    rate as usize,
                    req.format.channels as usize,
                    None,
                );
                if let Ok(accepted) = audio_client.is_supported_exclusive_with_quirks(&desired) {
                    chosen = Some((accepted, container, rate, false));
                    break 'outer;
                }
            }
        }
    }

    let (wave_fmt, container, actual_rate, bit_perfect) =
        chosen.ok_or_else(|| AudioError::UnsupportedFormat {
            sample_rate: req.format.sample_rate,
            channels: req.format.channels,
            bits: req.format.bits_per_sample,
            reason: format!(
                "el dispositivo '{}' no acepta {} Hz{} en modo exclusivo",
                device_name,
                req.format.sample_rate,
                if req.format.is_dop {
                    " (DoP 24-bit)"
                } else {
                    ""
                }
            ),
        })?;

    let (def_period, _min_period) = audio_client.get_device_period().map_err(map_wasapi_err)?;
    let requested_hns = i64::from(req.buffer_ms.max(1)) * 10_000;
    let target_hns = def_period.max(requested_hns);
    let aligned_period = audio_client
        .calculate_aligned_period_near(target_hns, Some(128), &wave_fmt)
        .map_err(map_wasapi_err)?;

    let blockalign = wave_fmt.get_blockalign() as usize;
    let mut effective_timing = req.timing_mode;
    let mut h_event: Option<Handle> = None;
    let mut render_client: AudioRenderClient;
    let mut buffer_frames: u32;

    match req.timing_mode {
        WasapiTimingMode::Events => {
            let mode = StreamMode::EventsExclusive {
                period_hns: aligned_period,
            };
            audio_client
                .initialize_client(&wave_fmt, Direction::Render, mode, None)
                .map_err(|e| map_init_err(e, req, &device_name))?;
            h_event = Some(audio_client.set_get_eventhandle().map_err(map_wasapi_err)?);
            render_client = audio_client
                .get_audiorenderclient()
                .map_err(map_wasapi_err)?;
            buffer_frames = audio_client.get_buffer_size().map_err(map_wasapi_err)?;
        }
        WasapiTimingMode::Polling => {
            let poll_period = audio_client
                .calculate_aligned_period_near(def_period, Some(128), &wave_fmt)
                .map_err(map_wasapi_err)?;
            let mut active_poll_mode = StreamMode::PollingExclusive {
                buffer_duration_hns: poll_period * 4,
                period_hns: poll_period,
            };
            if let Err(err) =
                audio_client.initialize_client(&wave_fmt, Direction::Render, active_poll_mode, None)
            {
                if let WasapiError::Windows(ref werr) = err
                    && werr.code() == wasapi::AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED
                {
                    let frames = audio_client.get_buffer_size().map_err(map_wasapi_err)?;
                    let retry_buf =
                        wasapi::calculate_period_100ns(i64::from(frames), i64::from(actual_rate));
                    audio_client = device.get_iaudioclient().map_err(map_wasapi_err)?;
                    active_poll_mode = StreamMode::PollingExclusive {
                        buffer_duration_hns: retry_buf,
                        period_hns: poll_period,
                    };
                    audio_client
                        .initialize_client(&wave_fmt, Direction::Render, active_poll_mode, None)
                        .map_err(|e| map_init_err(e, req, &device_name))?;
                } else {
                    return Err(map_init_err(err, req, &device_name));
                }
            }

            // Sonda de avance DMA de 30 ms para detectar drivers WaveRT que congelan
            // `GetCurrentPadding` sin `AUDCLNT_STREAMFLAGS_EVENTCALLBACK`.
            buffer_frames = audio_client.get_buffer_size().map_err(map_wasapi_err)?;
            render_client = audio_client
                .get_audiorenderclient()
                .map_err(map_wasapi_err)?;

            let probe_frames = (buffer_frames / 4).max(1);
            let probe_silence = vec![0u8; probe_frames as usize * blockalign];
            let dma_advanced = if render_client.write_to_device(&probe_silence, None).is_ok() {
                let pad_written = audio_client.get_current_padding().unwrap_or(0);
                if pad_written > 0
                    && pad_written < buffer_frames
                    && audio_client.start_stream().is_ok()
                {
                    thread::sleep(Duration::from_millis(35));
                    let pad_after = audio_client.get_current_padding().unwrap_or(pad_written);
                    let _ = audio_client.stop_stream();
                    pad_after < pad_written
                } else {
                    let _ = audio_client.stop_stream();
                    false
                }
            } else {
                false
            };

            drop(render_client);
            audio_client = device.get_iaudioclient().map_err(map_wasapi_err)?;

            if dma_advanced {
                audio_client
                    .initialize_client(&wave_fmt, Direction::Render, active_poll_mode, None)
                    .map_err(|e| map_init_err(e, req, &device_name))?;
                render_client = audio_client
                    .get_audiorenderclient()
                    .map_err(map_wasapi_err)?;
                buffer_frames = audio_client.get_buffer_size().map_err(map_wasapi_err)?;
            } else {
                log::warn!(
                    "el controlador de '{}' no avanza el DMA en PollingExclusive; usando EventsExclusive automáticamente",
                    device_name
                );
                let fallback_mode = StreamMode::EventsExclusive {
                    period_hns: aligned_period,
                };
                audio_client
                    .initialize_client(&wave_fmt, Direction::Render, fallback_mode, None)
                    .map_err(|e| map_init_err(e, req, &device_name))?;
                h_event = Some(audio_client.set_get_eventhandle().map_err(map_wasapi_err)?);
                render_client = audio_client
                    .get_audiorenderclient()
                    .map_err(map_wasapi_err)?;
                buffer_frames = audio_client.get_buffer_size().map_err(map_wasapi_err)?;
                effective_timing = WasapiTimingMode::Events;
            }
        }
    }

    let negotiated = NegotiatedFormat {
        sample_rate: actual_rate,
        channels: req.format.channels,
        container,
        bit_perfect,
        exclusive: true,
        timing_mode: effective_timing,
        hardware_volume_supported: hw_vol_supported,
        buffer_frames,
        device_name,
    };

    Ok(WasapiSetup {
        device_id,
        audio_client,
        render_client,
        h_event,
        buffer_frames,
        blockalign,
        negotiated,
    })
}

// PCM only. Windows performs channel mapping for stereo headphones and
// hands-free endpoints. The decoder resamples to the current mix rate.
fn setup_shared(
    req: &StreamRequest,
    device: &Device,
    device_id: String,
    device_name: String,
) -> Result<WasapiSetup> {
    if req.format.is_dop {
        return Err(AudioError::Unsupported("DoP requiere modo exclusivo"));
    }
    let mut client = device.get_iaudioclient().map_err(map_wasapi_err)?;
    let mix = client.get_mixformat().map_err(map_wasapi_err)?;
    let rate = mix.get_samplespersec();
    let channels = req.format.channels;
    let wave = WaveFormat::new(
        32,
        32,
        SampleType::Int,
        rate as usize,
        channels as usize,
        None,
    );
    let mode = StreamMode::EventsShared {
        autoconvert: true,
        buffer_duration_hns: i64::from(req.buffer_ms.max(40)) * 10_000,
    };
    client
        .initialize_client(&wave, Direction::Render, mode, None)
        .map_err(map_wasapi_err)?;
    let event = client.set_get_eventhandle().map_err(map_wasapi_err)?;
    let frames = client.get_buffer_size().map_err(map_wasapi_err)?;
    let render_client = client.get_audiorenderclient().map_err(map_wasapi_err)?;
    Ok(WasapiSetup {
        device_id,
        audio_client: client,
        render_client,
        h_event: Some(event),
        buffer_frames: frames,
        blockalign: wave.get_blockalign() as usize,
        negotiated: NegotiatedFormat {
            sample_rate: rate,
            channels,
            container: ContainerFormat::S32,
            bit_perfect: false,
            exclusive: false,
            timing_mode: WasapiTimingMode::Events,
            hardware_volume_supported: false,
            buffer_frames: frames,
            device_name,
        },
    })
}

fn select_device(enumerator: &DeviceEnumerator, query: Option<&str>) -> Result<Device> {
    match query {
        None => enumerator
            .get_default_device(Direction::Render)
            .map_err(map_wasapi_err),
        Some(needle) => {
            // 1) Coincidencia exacta por `device_id`.
            if let Ok(exact) = enumerator.get_device(needle) {
                return Ok(exact);
            }

            // 2) Subcadena case-insensitive por nombre amigable.
            let needle_lower = needle.to_lowercase();
            let collection = enumerator
                .get_device_collection(Direction::Render)
                .map_err(map_wasapi_err)?;
            let count = collection.get_nbr_devices().map_err(map_wasapi_err)?;
            for idx in 0..count {
                let dev = collection
                    .get_device_at_index(idx)
                    .map_err(map_wasapi_err)?;
                if let Ok(name) = dev.get_friendlyname()
                    && name.to_lowercase().contains(&needle_lower)
                {
                    return Ok(dev);
                }
            }
            Err(AudioError::DeviceNotFound(needle.to_string()))
        }
    }
}

fn query_endpoint_hardware_volume_support(device: &Device) -> bool {
    let raw = device.as_raw();
    // SAFETY: `device.as_raw()` devuelve un puntero `IMMDevice*` vivo; `from_raw_borrowed`
    // lo toma prestado sin asumir propiedad ni liberar el objeto COM.
    unsafe {
        let Some(imm) = IMMDevice::from_raw_borrowed(&raw) else {
            return false;
        };
        let Ok(vol) = imm.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) else {
            return false;
        };
        vol.QueryHardwareSupport()
            .map(|mask| (mask & ENDPOINT_HARDWARE_SUPPORT_VOLUME) != 0)
            .unwrap_or(false)
    }
}

fn get_endpoint_hw_volume(device_id: &str) -> Option<f32> {
    init_com_mta();
    let enumerator = DeviceEnumerator::new().ok()?;
    let device = enumerator.get_device(device_id).ok()?;
    let raw = device.as_raw();
    // SAFETY: Préstamo seguro del puntero `IMMDevice*` vivo en este ámbito.
    unsafe {
        let imm = IMMDevice::from_raw_borrowed(&raw)?;
        let vol = imm
            .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
            .ok()?;
        vol.GetMasterVolumeLevelScalar()
            .ok()
            .map(|v| v.clamp(0.0, 1.0))
    }
}

fn set_endpoint_hw_volume(device_id: &str, scalar: f32) -> Result<bool> {
    init_com_mta();
    let enumerator = DeviceEnumerator::new().map_err(map_wasapi_err)?;
    let device = enumerator.get_device(device_id).map_err(map_wasapi_err)?;
    let raw = device.as_raw();
    // SAFETY: Préstamo seguro del puntero `IMMDevice*` vivo en este ámbito.
    unsafe {
        let Some(imm) = IMMDevice::from_raw_borrowed(&raw) else {
            return Ok(false);
        };
        let Ok(vol) = imm.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) else {
            return Ok(false);
        };
        let supported = vol
            .QueryHardwareSupport()
            .map(|mask| (mask & ENDPOINT_HARDWARE_SUPPORT_VOLUME) != 0)
            .unwrap_or(false);
        if !supported {
            return Ok(false);
        }
        vol.SetMasterVolumeLevelScalar(scalar.clamp(0.0, 1.0), std::ptr::null())
            .map_err(|e| AudioError::Backend(format!("IAudioEndpointVolume falló: {e}")))?;
        Ok(true)
    }
}

fn map_wasapi_err(err: WasapiError) -> AudioError {
    if let WasapiError::Windows(ref werr) = err {
        match werr.code() {
            AUDCLNT_E_DEVICE_IN_USE => return AudioError::DeviceInUse,
            AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED => return AudioError::ExclusiveNotAllowed,
            _ => {}
        }
    }
    AudioError::Backend(err.to_string())
}

fn map_init_err(err: WasapiError, req: &StreamRequest, device_name: &str) -> AudioError {
    if let WasapiError::Windows(ref werr) = err {
        match werr.code() {
            AUDCLNT_E_DEVICE_IN_USE => return AudioError::DeviceInUse,
            AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED => return AudioError::ExclusiveNotAllowed,
            AUDCLNT_E_UNSUPPORTED_FORMAT => {
                return AudioError::UnsupportedFormat {
                    sample_rate: req.format.sample_rate,
                    channels: req.format.channels,
                    bits: req.format.bits_per_sample,
                    reason: format!(
                        "IAudioClient::Initialize rechazó el formato en '{device_name}'"
                    ),
                };
            }
            _ => {}
        }
    }
    AudioError::Backend(err.to_string())
}

fn rt_err_to_audio_err(err: RtLoopError) -> AudioError {
    match err {
        RtLoopError::WaitEvent => AudioError::StreamFailed(
            "tiempo de espera agotado o dispositivo desconectado al esperar evento WASAPI".into(),
        ),
        RtLoopError::QuerySpace => AudioError::StreamFailed(
            "error al consultar los frames disponibles en el buffer WASAPI".into(),
        ),
        RtLoopError::WriteDevice => AudioError::StreamFailed(
            "error al escribir muestras en AudioRenderClient (posible desconexión)".into(),
        ),
    }
}

/// The COM objects stay on this control worker, away from both render and UI.
/// Every write is addressed to a specific endpoint, even during hot-plug.
pub mod endpoint {
    use super::*;
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
    use wasapi::DeviceState;
    use windows::Win32::System::Com::CoUninitialize;

    #[derive(Clone, Debug)]
    pub struct Reading {
        pub id: String,
        pub level: Option<f32>,
        pub muted: bool,
        pub hardware: bool,
        pub fallback: bool,
    }

    enum Request {
        Select(Option<String>),
        Level(String, f32),
        Mute(String, bool),
        Exit,
    }
    pub struct Monitor {
        tx: Sender<Request>,
        rx: Receiver<(Option<String>, Option<Reading>)>,
        join: Option<JoinHandle<()>>,
    }
    fn volume(device: &Device) -> Option<IAudioEndpointVolume> {
        let raw = device.as_raw();
        // SAFETY: device outlives the borrowed pointer. Activate returns an owned interface.
        unsafe {
            IMMDevice::from_raw_borrowed(&raw)?
                .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
                .ok()
        }
    }
    fn read(devices: &DeviceEnumerator, target: Option<&str>) -> Option<Reading> {
        let selected = select_device(devices, target)
            .ok()
            .filter(|d| matches!(d.get_state(), Ok(DeviceState::Active)));
        let fallback = target.is_some() && selected.is_none();
        let device = selected.or_else(|| devices.get_default_device(Direction::Render).ok())?;
        let id = device.get_id().ok()?;
        let mut reading = Reading {
            id,
            level: None,
            muted: false,
            hardware: false,
            fallback,
        };
        if let Some(vol) = volume(&device) {
            // SAFETY: the interface is owned by this COM apartment.
            unsafe {
                reading.level = vol
                    .GetMasterVolumeLevelScalar()
                    .ok()
                    .map(|x| x.clamp(0., 1.));
                reading.muted = vol.GetMute().is_ok_and(|v| v.as_bool());
                reading.hardware = vol
                    .QueryHardwareSupport()
                    .is_ok_and(|m| m & ENDPOINT_HARDWARE_SUPPORT_VOLUME != 0);
            }
        }
        Some(reading)
    }
    impl Monitor {
        pub fn start(mut target: Option<String>) -> Option<Self> {
            let (tx, commands) = mpsc::channel();
            let (events, rx) = mpsc::channel();
            let join = thread::Builder::new()
                .name("thfi-endpoint".into())
                .spawn(move || {
                    // SAFETY: balanced initialization on a dedicated MTA thread.
                    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
                        return;
                    }
                    let mut devices = None;
                    loop {
                        if devices.is_none() {
                            devices = DeviceEnumerator::new().ok();
                        }
                        let reading = devices.as_ref().and_then(|d| read(d, target.as_deref()));
                        if reading.is_none() {
                            devices = None
                        }
                        if events.send((target.clone(), reading)).is_err() {
                            break;
                        }
                        match commands.recv_timeout(Duration::from_millis(180)) {
                            Ok(Request::Select(id)) => target = id,
                            Ok(Request::Level(id, x)) => {
                                if let Some(vol) = devices
                                    .as_ref()
                                    .and_then(|d| d.get_device(&id).ok())
                                    .as_ref()
                                    .and_then(volume)
                                {
                                    // SAFETY: synchronous COM call with an optional null context.
                                    let _ = unsafe {
                                        vol.SetMasterVolumeLevelScalar(
                                            x.clamp(0., 1.),
                                            std::ptr::null(),
                                        )
                                    };
                                }
                            }
                            Ok(Request::Mute(id, on)) => {
                                if let Some(vol) = devices
                                    .as_ref()
                                    .and_then(|d| d.get_device(&id).ok())
                                    .as_ref()
                                    .and_then(volume)
                                {
                                    let _ = unsafe { vol.SetMute(on, std::ptr::null()) };
                                }
                            }
                            Err(RecvTimeoutError::Timeout) => {}
                            _ => break,
                        }
                    }
                    drop(devices);
                    unsafe { CoUninitialize() }
                })
                .ok()?;
            Some(Self {
                tx,
                rx,
                join: Some(join),
            })
        }
        pub fn select(&self, id: Option<String>) {
            let _ = self.tx.send(Request::Select(id));
        }
        pub fn level(&self, id: &str, x: f32) {
            let _ = self.tx.send(Request::Level(id.into(), x));
        }
        pub fn mute(&self, id: &str, on: bool) {
            let _ = self.tx.send(Request::Mute(id.into(), on));
        }
        pub fn latest(&self, target: &Option<String>) -> Option<Option<Reading>> {
            self.rx
                .try_iter()
                .filter(|(id, _)| id == target)
                .map(|(_, v)| v)
                .last()
        }
    }
    impl Drop for Monitor {
        fn drop(&mut self) {
            let _ = self.tx.send(Request::Exit);
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }
    }
}
