//! Orquestación de alto nivel entre decodificador (con Gapless y precarga dual),
//! pipeline DSP opcional en 64 bits + C++17, ring buffer lock-free y backend de salida.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rtrb::{Consumer, Producer, RingBuffer};

use crate::backend::{
    AudioBackend, DeviceInfo, OutputStream, RenderSource, SharedState, StreamRequest,
    default_backend,
};
use crate::decoder::dsd::DsdPreference;
use crate::decoder::{
    CodecInfo, Decoder, DsdOutputMode, DualSourcePreloader, blend_soft_crossfade_i32,
    can_decimate_dsd_to_pcm, is_dsd_path, open_decoder_with_dsd_mode, peek_dsd_rate,
};
use crate::dsp::DspGainProcessor;
use crate::error::{AudioError, Result};
use crate::format::{NegotiatedFormat, StreamFormat};
use crate::metadata::{TrackMetadata, read_metadata};
use crate::meter::{MeterFrame, meter_channel};
use crate::replaygain::{ReplayGainMode, ReplayGainTags, compute_effective_gain, snap_preamp_db};
use crate::resampler::AudioResampler;
use crate::signal_path::{
    GaplessSupport, SignalPathInfo, SignalPathParams, VolumeControlMode, WasapiTimingMode,
};
use crate::spectrum::{SPECTRUM_BANDS, SpectrumAnalyzer, spectrum_channel};

/// Opciones de reproducción y configuración de calidad para [`Player::play_file`].
#[derive(Clone, Debug)]
pub struct PlaybackOptions {
    /// `device_id` exacto o subcadena del nombre del dispositivo (`None` = predeterminado).
    pub device: Option<String>,
    /// Duración objetivo del buffer del dispositivo en milisegundos (por defecto 20 ms).
    pub buffer_ms: u32,
    /// Modo Bit-Perfect estricto (`true` por defecto): puentea ReplayGain, volumen SW y remuestreo.
    pub bit_perfect: bool,
    /// Modo de temporización WASAPI Exclusivo (`Events` o `Polling`).
    pub wasapi_timing: WasapiTimingMode,
    /// Modo ReplayGain 2.0 (solo activo si `bit_perfect == false`).
    pub replay_gain_mode: ReplayGainMode,
    /// Preamplificador ReplayGain en dB (`[-15.0, +15.0]` en pasos de 0.5 dB).
    pub preamp_db: f32,
    /// Protección anti-clipping por True Peak.
    pub prevent_clipping: bool,
    /// Permite remuestreo Sinc en exclusivo si el DAC rechaza la frecuencia original.
    pub allow_resample_fallback: bool,
    /// Micro-crossfade de 35 ms para contenedores no gapless (solo si `bit_perfect == false`).
    pub soft_crossfade: bool,
    /// Estrategia de reproducción para archivos `.dsf` (DoP con fallback automático a C++ FIR PCM).
    pub dsd_preference: DsdPreference,
}

impl Default for PlaybackOptions {
    fn default() -> Self {
        Self {
            device: None,
            buffer_ms: 20,
            bit_perfect: true,
            wasapi_timing: WasapiTimingMode::Events,
            replay_gain_mode: ReplayGainMode::Off,
            preamp_db: 0.0,
            prevent_clipping: true,
            allow_resample_fallback: false,
            soft_crossfade: true,
            dsd_preference: DsdPreference::AutoDoPWithPcmFallback,
        }
    }
}

/// Parámetros DSP modificables en caliente desde la terminal / TUI.
#[derive(Clone, Copy, Debug)]
struct DspRuntimeParams {
    bit_perfect: bool,
    replay_gain_mode: ReplayGainMode,
    preamp_db: f32,
    prevent_clipping: bool,
    software_volume: f32,
    muted: bool,
    soft_crossfade: bool,
}

enum DecoderCommand {
    Seek(f64),
    PreloadNext(PathBuf),
    ClearNext,
    UpdateDsp(DspRuntimeParams),
    UpdateReplayGainTags(ReplayGainTags),
}

/// Instantánea de sesión compartida únicamente entre el hilo no-RT `thfi-decode` y la interfaz.
/// El hilo de tiempo real `thfi-render` jamás toca esta estructura.
#[derive(Clone, Debug)]
struct LiveSessionInfo {
    current_path: PathBuf,
    metadata: TrackMetadata,
    source_format: StreamFormat,
    codec_info: CodecInfo,
    total_frames: Option<u64>,
    signal_path: SignalPathInfo,
    volume_mode: VolumeControlMode,
    gapless_transitions: u64,
    pending_rate_switch: Option<PathBuf>,
}

/// Motor de reproducción que administra un [`AudioBackend`] y abre flujos por archivo/cola.
pub struct Player {
    backend: Box<dyn AudioBackend>,
    /// Caché ligera de `(device, dsd_rate)` donde el DAC rechazó DoP para evitar reintentos fallidos.
    dop_unsupported: Vec<(Option<String>, u32)>,
}

impl Player {
    /// Crea un reproductor usando el backend suministrado.
    pub fn new(backend: Box<dyn AudioBackend>) -> Self {
        Self {
            backend,
            dop_unsupported: Vec::new(),
        }
    }

    /// Crea un reproductor con el backend nativo de la plataforma actual.
    pub fn with_default_backend() -> Result<Self> {
        Ok(Self::new(default_backend()?))
    }

    /// Nombre descriptivo del backend activo.
    pub fn backend_name(&self) -> &'static str {
        self.backend.name()
    }

    /// Lista los dispositivos de salida disponibles en el backend actual.
    pub fn list_devices(&self) -> Result<Vec<DeviceInfo>> {
        self.backend.list_devices()
    }

    /// Abre un archivo, lee sus metadatos, negocia WASAPI Exclusivo (con fallback automático
    /// DSD→PCM si el DAC rechaza DoP) e inicia los hilos `thfi-decode` y `thfi-render`.
    pub fn play_file(&mut self, path: &Path, opts: &PlaybackOptions) -> Result<Playback> {
        let metadata = read_metadata(path);
        let is_dsd = is_dsd_path(path);
        let dsd_rate = if is_dsd { peek_dsd_rate(path) } else { None };

        let cached_no_dop = is_dsd
            && opts.dsd_preference == DsdPreference::AutoDoPWithPcmFallback
            && dsd_rate.is_some_and(|r| self.dop_unsupported.contains(&(opts.device.clone(), r)));

        if cached_no_dop {
            let mut fallback_opts = opts.clone();
            fallback_opts.allow_resample_fallback = true;
            return self.open_and_start(
                path,
                &fallback_opts,
                DsdOutputMode::Pcm {
                    target_rate: 88_200,
                },
                metadata,
            );
        }

        let initial_dsd_mode = match opts.dsd_preference {
            DsdPreference::AutoDoPWithPcmFallback | DsdPreference::DoPOnly => DsdOutputMode::DoP,
            DsdPreference::PcmOnly { target_rate } => DsdOutputMode::Pcm { target_rate },
        };

        let first_attempt = self.open_and_start(path, opts, initial_dsd_mode, metadata.clone());
        match first_attempt {
            Ok(pb) => Ok(pb),
            Err(AudioError::UnsupportedFormat { .. })
                if is_dsd
                    && opts.dsd_preference == DsdPreference::AutoDoPWithPcmFallback =>
            {
                if let Some(rate) = dsd_rate {
                    let key = (opts.device.clone(), rate);
                    if !self.dop_unsupported.contains(&key) {
                        if self.dop_unsupported.len() >= 8 {
                            self.dop_unsupported.remove(0);
                        }
                        self.dop_unsupported.push(key);
                    }
                }
                log::warn!(
                    "el DAC no aceptó DoP para '{}'; activando fallback automático DSD→PCM (FIR C++)",
                    path.display()
                );
                let mut fallback_opts = opts.clone();
                fallback_opts.allow_resample_fallback = true;
                self.open_and_start(
                    path,
                    &fallback_opts,
                    DsdOutputMode::Pcm {
                        target_rate: 88_200,
                    },
                    metadata,
                )
            }
            Err(err) => Err(err),
        }
    }

    fn open_and_start(
        &mut self,
        path: &Path,
        opts: &PlaybackOptions,
        mut dsd_mode: DsdOutputMode,
        metadata: TrackMetadata,
    ) -> Result<Playback> {
        let mut decoder = open_decoder_with_dsd_mode(path, dsd_mode)?;
        let mut src_fmt = decoder.format();
        let mut codec_info = decoder.codec_info();
        let mut total_frames = decoder.total_frames();

        let channels = (src_fmt.channels as usize).max(1);
        let allow_rate_fallback = opts.allow_resample_fallback || !opts.bit_perfect;

        // Colchón lock-free holgado (>= 1 s incluso a 192 kHz) para resistir ahorro de energía.
        let estimated_cap = (src_fmt.sample_rate as usize).max(192_000) * channels;
        let (prod, cons) = RingBuffer::<i32>::new(estimated_cap);
        let shared = Arc::new(SharedState::new());
        let (meter_prod, meter_cons) = meter_channel();
        let (fft_prod, fft_cons) = spectrum_channel();

        let req = StreamRequest {
            device: opts.device.clone(),
            format: src_fmt,
            buffer_ms: opts.buffer_ms,
            timing_mode: opts.wasapi_timing,
            allow_rate_fallback,
        };
        let render_src = RenderSource {
            samples: cons,
            meter: meter_prod,
            fft_tap: Some(fft_prod),
            shared: Arc::clone(&shared),
        };

        // Arrancamos pausado hasta que `thfi-decode` complete el pre-llenado real (`prefill_ready`).
        shared.paused.store(true, Ordering::Release);
        let stream = self.backend.open(&req, render_src)?;
        let negotiated = stream.negotiated().clone();

        // Optimización clave para `.dsf`: si el DAC negoció una frecuencia entera exacta de DSD
        // (ej. 44.1 kHz o 176.4 kHz en lugar de 88.2 kHz), decimamos directamente en el filtro
        // FIR C++ a la frecuencia nativa del DAC y eliminamos por completo el remuestreador.
        if matches!(dsd_mode, DsdOutputMode::Pcm { .. })
            && negotiated.sample_rate != src_fmt.sample_rate
            && let Some(dsd_rate) = codec_info.dsd_native_rate
            && can_decimate_dsd_to_pcm(dsd_rate, negotiated.sample_rate)
        {
            dsd_mode = DsdOutputMode::Pcm {
                target_rate: negotiated.sample_rate,
            };
            decoder = open_decoder_with_dsd_mode(path, dsd_mode)?;
            src_fmt = decoder.format();
            codec_info = decoder.codec_info();
            total_frames = decoder.total_frames();
        }

        let volume_mode = if opts.bit_perfect {
            if negotiated.hardware_volume_supported {
                VolumeControlMode::HardwareEndpoint
            } else {
                VolumeControlMode::LockedBitPerfect
            }
        } else {
            VolumeControlMode::SoftwareDsp
        };

        let initial_volume = match volume_mode {
            VolumeControlMode::HardwareEndpoint => stream.hardware_volume().unwrap_or(1.0),
            VolumeControlMode::LockedBitPerfect | VolumeControlMode::SoftwareDsp => 1.0,
        };

        let runtime_dsp = DspRuntimeParams {
            bit_perfect: opts.bit_perfect,
            replay_gain_mode: opts.replay_gain_mode,
            preamp_db: snap_preamp_db(opts.preamp_db),
            prevent_clipping: opts.prevent_clipping,
            software_volume: initial_volume,
            muted: false,
            soft_crossfade: opts.soft_crossfade,
        };

        let resampler_active = src_fmt.sample_rate != negotiated.sample_rate;
        let (rg_lin, rg_db) = compute_effective_gain(
            runtime_dsp.replay_gain_mode,
            runtime_dsp.preamp_db,
            runtime_dsp.prevent_clipping,
            &metadata.replay_gain,
            runtime_dsp.bit_perfect,
        );
        let replay_gain_active = !runtime_dsp.bit_perfect
            && runtime_dsp.replay_gain_mode != ReplayGainMode::Off
            && (rg_lin - 1.0).abs() > 1e-5;
        let sw_vol_active = !runtime_dsp.bit_perfect && (initial_volume - 1.0).abs() > 1e-5;
        let tpdf_active = resampler_active || replay_gain_active || sw_vol_active;

        let signal_path = build_signal_path(
            &codec_info,
            src_fmt,
            &negotiated,
            self.backend.name(),
            volume_mode,
            runtime_dsp.bit_perfect,
            resampler_active,
            replay_gain_active,
            rg_db,
            sw_vol_active,
            tpdf_active,
        );

        let live = Arc::new(Mutex::new(LiveSessionInfo {
            current_path: path.to_path_buf(),
            metadata,
            source_format: src_fmt,
            codec_info,
            total_frames,
            signal_path,
            volume_mode,
            gapless_transitions: 0,
            pending_rate_switch: None,
        }));

        let (cmd_tx, cmd_rx) = mpsc::channel();
        let decode_shared = Arc::clone(&shared);
        let decode_live = Arc::clone(&live);
        let decode_neg = negotiated.clone();
        let backend_name = self.backend.name();

        let decode_join = thread::Builder::new()
            .name("thfi-decode".into())
            .spawn(move || {
                decode_thread_main(
                    decoder,
                    prod,
                    decode_shared,
                    decode_live,
                    decode_neg,
                    backend_name,
                    runtime_dsp,
                    dsd_mode,
                    cmd_rx,
                )
            })
            .map_err(AudioError::Io)?;

        // Esperar hasta que el ring buffer alcance el umbral de pre-llenado real (o EOS / 350 ms).
        let start = Instant::now();
        while !shared.prefill_ready.load(Ordering::Acquire)
            && !shared.eos.load(Ordering::Acquire)
            && start.elapsed() < Duration::from_millis(350)
        {
            thread::sleep(Duration::from_millis(2));
        }
        shared.frames_played.store(0, Ordering::Release);
        shared.underruns.store(0, Ordering::Release);
        shared.paused.store(false, Ordering::Release);

        let spectrum = SpectrumAnalyzer::new(negotiated.sample_rate);

        Ok(Playback {
            stream: Some(stream),
            decode_join: Some(decode_join),
            shared,
            live,
            cmd_tx,
            meter: meter_cons,
            fft_cons,
            spectrum,
            dsp_params: runtime_dsp,
            volume: initial_volume,
            volume_mode,
            muted: false,
            output_sample_rate: negotiated.sample_rate,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn build_signal_path(
    codec_info: &CodecInfo,
    src_fmt: StreamFormat,
    negotiated: &NegotiatedFormat,
    backend_name: &str,
    volume_mode: VolumeControlMode,
    bit_perfect_requested: bool,
    resampler_active: bool,
    replay_gain_active: bool,
    applied_gain_db: f32,
    software_volume_active: bool,
    tpdf_dither_active: bool,
) -> SignalPathInfo {
    SignalPathInfo::build(SignalPathParams {
        source_codec: codec_info.codec_name.clone(),
        source_container: codec_info.container_name.clone(),
        source_sample_rate: src_fmt.sample_rate,
        source_bits: src_fmt.bits_per_sample,
        source_is_float: src_fmt.is_float,
        source_channels: src_fmt.channels,
        gapless_support: codec_info.gapless_support,
        is_dop: codec_info.is_dop,
        dsd_native_rate: codec_info.dsd_native_rate,
        dsd_to_pcm_active: codec_info.dsd_to_pcm_active,
        bit_perfect_requested,
        resampler_active,
        replay_gain_active,
        applied_gain_db,
        software_volume_active,
        tpdf_dither_active,
        output_backend: backend_name.to_string(),
        output_device_name: negotiated.device_name.clone(),
        output_sample_rate: negotiated.sample_rate,
        output_container: negotiated.container,
        exclusive_mode: negotiated.exclusive,
        timing_mode: negotiated.timing_mode,
        volume_mode,
    })
}

#[allow(clippy::too_many_arguments)]
fn decode_thread_main(
    mut decoder: Box<dyn Decoder>,
    mut prod: Producer<i32>,
    shared: Arc<SharedState>,
    live: Arc<Mutex<LiveSessionInfo>>,
    negotiated: NegotiatedFormat,
    backend_name: &'static str,
    mut dsp: DspRuntimeParams,
    dsd_mode: DsdOutputMode,
    cmd_rx: mpsc::Receiver<DecoderCommand>,
) -> Result<()> {
    // Registrar MMCSS `"Audio"` y desactivar EcoQoS en Windows para evitar caídas en ahorro de energía.
    let _qos_guard = crate::backend::register_decode_thread_qos();

    let out_channels = (negotiated.channels as usize).max(1);
    let out_rate = negotiated.sample_rate;
    let valid_bits = negotiated.container.valid_bits();

    let mut cur_fmt = decoder.format();
    let mut cur_codec = decoder.codec_info();
    let mut cur_rg = live
        .lock()
        .map(|l| l.metadata.replay_gain)
        .unwrap_or_default();

    let mut resampler = build_resampler_if_needed(cur_fmt.sample_rate, out_rate, out_channels)?;
    let mut gain_proc = DspGainProcessor::new();
    let mut preloader = DualSourcePreloader::new();

    let mut raw_buf: Vec<i32> = Vec::with_capacity(8192 * out_channels);
    let mut f64_buf: Vec<f64> = Vec::with_capacity(16_384 * out_channels);
    let mut out_buf: Vec<i32> = Vec::with_capacity(16_384 * out_channels);

    // Cola de 35 ms para micro-crossfade opcional en contenedores no gapless (solo en modo DSP).
    let crossfade_samples = ((out_rate as usize * 35) / 1000) * out_channels;
    let mut tail_cache: Vec<i32> = Vec::with_capacity(crossfade_samples);

    let ring_capacity = prod.buffer().capacity();
    let prefill_target = ((out_rate as usize * 120) / 1000)
        .max(negotiated.buffer_frames as usize * 2)
        * out_channels;
    let mut prefill_signaled = false;

    loop {
        if shared.stop.load(Ordering::Acquire) {
            return Ok(());
        }

        // Procesar comandos no-RT del hilo de control/UI.
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                DecoderCommand::Seek(target_secs) => {
                    if let Ok(actual_secs) = decoder.seek(target_secs) {
                        if let Some(rs) = resampler.as_mut() {
                            rs.reset();
                        }
                        tail_cache.clear();
                        shared.flush_ring.store(true, Ordering::Release);
                        shared.frames_played.store(0, Ordering::Release);
                        shared.set_base_position_secs(actual_secs);
                    }
                }
                DecoderCommand::PreloadNext(next_path) => {
                    preloader.preload_async(next_path, dsd_mode);
                }
                DecoderCommand::ClearNext => {
                    preloader.clear();
                }
                DecoderCommand::UpdateDsp(new_dsp) => {
                    dsp = new_dsp;
                    refresh_live_signal_path(
                        &live,
                        &cur_codec,
                        cur_fmt,
                        &negotiated,
                        backend_name,
                        &dsp,
                        &cur_rg,
                        resampler.is_some(),
                    );
                }
                DecoderCommand::UpdateReplayGainTags(tags) => {
                    cur_rg = tags;
                    if let Ok(mut guard) = live.lock() {
                        guard.metadata.replay_gain = tags;
                    }
                    refresh_live_signal_path(
                        &live,
                        &cur_codec,
                        cur_fmt,
                        &negotiated,
                        backend_name,
                        &dsp,
                        &cur_rg,
                        resampler.is_some(),
                    );
                }
            }
        }

        // En modo DSP mantenemos un buffer de ~200 ms: respuesta ágil a volumen/RG pero
        // holgado frente a la coalescencia de temporizadores de Windows en ahorro de energía.
        if !dsp.bit_perfect {
            let max_buffered = ((out_rate as usize / 5).max(negotiated.buffer_frames as usize * 4))
                * out_channels;
            let currently_buffered = ring_capacity.saturating_sub(prod.slots());
            if currently_buffered >= max_buffered {
                if !prefill_signaled {
                    shared.prefill_ready.store(true, Ordering::Release);
                    prefill_signaled = true;
                }
                thread::sleep(Duration::from_millis(4));
                continue;
            }
        }

        let frames = match decoder.read(&mut raw_buf) {
            Ok(0) => {
                // Vaciar cola del remuestreador antes de evaluar transición gapless.
                if let Some(rs) = resampler.as_mut() {
                    f64_buf.clear();
                    if rs.flush_to_f64(&mut f64_buf).is_ok() && !f64_buf.is_empty() {
                        let (total_gain, _) = compute_total_linear_gain(&dsp, &cur_rg);
                        out_buf.resize(f64_buf.len(), 0);
                        gain_proc.process_f64_to_i32(
                            &f64_buf,
                            &mut out_buf,
                            total_gain,
                            dsp.prevent_clipping,
                            valid_bits,
                        );
                        if !push_slice_blocking(&mut prod, &out_buf, out_channels, &shared) {
                            return Ok(());
                        }
                    }
                }

                // Intentar transición True Gapless sin reabrir WASAPI Exclusivo.
                let prev_gapless = cur_codec.gapless_support;
                match preloader.take_ready_or_load(dsd_mode) {
                    Ok(Some(mut next)) => {
                        let next_fmt = next.decoder.format();
                        let next_codec = next.decoder.codec_info();

                        let can_reuse_stream = if dsp.bit_perfect {
                            next_fmt.sample_rate == out_rate
                                && next_fmt.channels == negotiated.channels
                                && next_fmt.is_dop == cur_fmt.is_dop
                                && negotiated.container.valid_bits() >= next_fmt.bits_per_sample
                        } else {
                            !next_fmt.is_dop && !cur_fmt.is_dop
                        };

                        if !can_reuse_stream {
                            // Cambio físico de frecuencia o modo DoP en Bit-Perfect:
                            // dejamos que WASAPI drene la pista A y avisamos al controlador.
                            if let Ok(mut guard) = live.lock() {
                                guard.pending_rate_switch = Some(next.path);
                            }
                            shared.eos.store(true, Ordering::Release);
                            return Ok(());
                        }

                        // ¡Transición Gapless real en el mismo stream WASAPI!
                        decoder = next.decoder;
                        cur_fmt = next_fmt;
                        cur_codec = next_codec;
                        cur_rg = next.metadata.replay_gain;
                        resampler =
                            build_resampler_if_needed(cur_fmt.sample_rate, out_rate, out_channels)?;

                        let next_total_frames = decoder.total_frames();
                        let next_meta = next.metadata;
                        let next_path = next.path;

                        // Procesar y empujar `initial_pcm` de inmediato (0 ms de corte).
                        if !next.initial_pcm.is_empty() {
                            process_block(
                                &next.initial_pcm,
                                cur_fmt.channels as usize,
                                out_channels,
                                cur_fmt.is_dop,
                                &dsp,
                                &cur_rg,
                                valid_bits,
                                resampler.as_mut(),
                                &mut gain_proc,
                                &mut f64_buf,
                                &mut out_buf,
                            )?;

                            let needs_soft_fade = !dsp.bit_perfect
                                && dsp.soft_crossfade
                                && (prev_gapless == GaplessSupport::SoftCrossfadeFallback
                                    || cur_codec.gapless_support
                                        == GaplessSupport::SoftCrossfadeFallback);
                            if needs_soft_fade && !tail_cache.is_empty() {
                                blend_soft_crossfade_i32(&tail_cache, &mut out_buf, out_channels);
                            }
                            tail_cache.clear();

                            if !push_slice_blocking(&mut prod, &out_buf, out_channels, &shared) {
                                return Ok(());
                            }
                            next.initial_pcm.clear();
                        }

                        // Actualizar metadatos y contadores de posición para la nueva pista.
                        shared.frames_played.store(0, Ordering::Release);
                        shared.set_base_position_secs(0.0);

                        if let Ok(mut guard) = live.lock() {
                            guard.current_path = next_path;
                            guard.metadata = next_meta;
                            guard.source_format = cur_fmt;
                            guard.codec_info = cur_codec.clone();
                            guard.total_frames = next_total_frames;
                            guard.gapless_transitions =
                                guard.gapless_transitions.saturating_add(1);
                        }
                        refresh_live_signal_path(
                            &live,
                            &cur_codec,
                            cur_fmt,
                            &negotiated,
                            backend_name,
                            &dsp,
                            &cur_rg,
                            resampler.is_some(),
                        );
                        continue;
                    }
                    Ok(None) => {
                        shared.eos.store(true, Ordering::Release);
                        return Ok(());
                    }
                    Err(err) => {
                        log::warn!("no se pudo precargar la siguiente pista: {err}");
                        shared.eos.store(true, Ordering::Release);
                        return Ok(());
                    }
                }
            }
            Ok(n) => n,
            Err(err) => {
                shared.eos.store(true, Ordering::Release);
                return Err(err);
            }
        };

        let src_ch = (cur_fmt.channels as usize).max(1);
        let valid_slice = &raw_buf[..frames * src_ch];

        process_block(
            valid_slice,
            src_ch,
            out_channels,
            cur_fmt.is_dop,
            &dsp,
            &cur_rg,
            valid_bits,
            resampler.as_mut(),
            &mut gain_proc,
            &mut f64_buf,
            &mut out_buf,
        )?;

        if !dsp.bit_perfect
            && dsp.soft_crossfade
            && cur_codec.gapless_support == GaplessSupport::SoftCrossfadeFallback
            && crossfade_samples > 0
        {
            update_tail_cache(&mut tail_cache, &out_buf, crossfade_samples);
        }

        if !push_slice_blocking(&mut prod, &out_buf, out_channels, &shared) {
            return Ok(());
        }

        if !prefill_signaled && ring_capacity.saturating_sub(prod.slots()) >= prefill_target {
            shared.prefill_ready.store(true, Ordering::Release);
            prefill_signaled = true;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn process_block(
    src_slice: &[i32],
    src_ch: usize,
    out_ch: usize,
    is_dop: bool,
    dsp: &DspRuntimeParams,
    rg_tags: &ReplayGainTags,
    valid_bits: u16,
    resampler: Option<&mut AudioResampler>,
    gain_proc: &mut DspGainProcessor,
    f64_buf: &mut Vec<f64>,
    out_buf: &mut Vec<i32>,
) -> Result<()> {
    // Ruta 100% bit-exacta: Bit-Perfect o DoP sin remuestreo ni alteración de canales.
    if is_dop || (dsp.bit_perfect && resampler.is_none() && src_ch == out_ch) {
        out_buf.clear();
        out_buf.extend_from_slice(src_slice);
        return Ok(());
    }

    let adapted: std::borrow::Cow<'_, [i32]> = if src_ch == out_ch {
        std::borrow::Cow::Borrowed(src_slice)
    } else {
        std::borrow::Cow::Owned(adapt_channels_i32(src_slice, src_ch, out_ch))
    };

    let (total_gain, needs_gain) = compute_total_linear_gain(dsp, rg_tags);

    if let Some(rs) = resampler {
        f64_buf.clear();
        rs.process_i32_to_f64(&adapted, f64_buf)?;
        out_buf.resize(f64_buf.len(), 0);
        gain_proc.process_f64_to_i32(
            f64_buf,
            out_buf,
            total_gain,
            dsp.prevent_clipping,
            valid_bits,
        );
    } else {
        out_buf.clear();
        out_buf.extend_from_slice(&adapted);
        if needs_gain {
            gain_proc.process_i32_in_place(out_buf, total_gain, dsp.prevent_clipping, valid_bits);
        }
    }

    Ok(())
}

fn compute_total_linear_gain(dsp: &DspRuntimeParams, rg_tags: &ReplayGainTags) -> (f64, bool) {
    if dsp.bit_perfect {
        return (1.0, false);
    }
    if dsp.muted {
        return (0.0, true);
    }
    let (rg_lin, _) = compute_effective_gain(
        dsp.replay_gain_mode,
        dsp.preamp_db,
        dsp.prevent_clipping,
        rg_tags,
        false,
    );
    let total = rg_lin * f64::from(dsp.software_volume.clamp(0.0, 1.0));
    let active = (total - 1.0).abs() > 1e-6;
    (total, active)
}

#[allow(clippy::too_many_arguments)]
fn refresh_live_signal_path(
    live: &Arc<Mutex<LiveSessionInfo>>,
    codec_info: &CodecInfo,
    src_fmt: StreamFormat,
    negotiated: &NegotiatedFormat,
    backend_name: &'static str,
    dsp: &DspRuntimeParams,
    rg_tags: &ReplayGainTags,
    resampler_active: bool,
) {
    let (rg_lin, rg_db) = compute_effective_gain(
        dsp.replay_gain_mode,
        dsp.preamp_db,
        dsp.prevent_clipping,
        rg_tags,
        dsp.bit_perfect,
    );
    let replay_gain_active =
        !dsp.bit_perfect && dsp.replay_gain_mode != ReplayGainMode::Off && (rg_lin - 1.0).abs() > 1e-5;
    let sw_vol_active =
        !dsp.bit_perfect && (dsp.muted || (dsp.software_volume - 1.0).abs() > 1e-5);
    let tpdf_active = resampler_active || replay_gain_active || sw_vol_active;

    let volume_mode = if dsp.bit_perfect {
        if negotiated.hardware_volume_supported {
            VolumeControlMode::HardwareEndpoint
        } else {
            VolumeControlMode::LockedBitPerfect
        }
    } else {
        VolumeControlMode::SoftwareDsp
    };

    let sp = build_signal_path(
        codec_info,
        src_fmt,
        negotiated,
        backend_name,
        volume_mode,
        dsp.bit_perfect,
        resampler_active,
        replay_gain_active,
        rg_db,
        sw_vol_active,
        tpdf_active,
    );

    if let Ok(mut guard) = live.lock() {
        guard.volume_mode = volume_mode;
        guard.signal_path = sp;
    }
}

fn build_resampler_if_needed(
    src_rate: u32,
    out_rate: u32,
    channels: usize,
) -> Result<Option<AudioResampler>> {
    if src_rate == out_rate {
        Ok(None)
    } else {
        Ok(Some(AudioResampler::new(src_rate, out_rate, channels)?))
    }
}

fn adapt_channels_i32(input: &[i32], src_ch: usize, dst_ch: usize) -> Vec<i32> {
    let frames = input.len() / src_ch.max(1);
    let mut out = Vec::with_capacity(frames * dst_ch);
    for f in 0..frames {
        let base = f * src_ch;
        for c in 0..dst_ch {
            let s = if c < src_ch { input[base + c] } else { input[base] };
            out.push(s);
        }
    }
    out
}

fn push_slice_blocking(
    prod: &mut Producer<i32>,
    mut remaining: &[i32],
    channels: usize,
    shared: &SharedState,
) -> bool {
    while !remaining.is_empty() {
        if shared.stop.load(Ordering::Acquire) {
            return false;
        }
        let avail = prod.slots();
        let to_push = (avail.min(remaining.len()) / channels) * channels;
        if to_push == 0 {
            thread::sleep(Duration::from_millis(3));
            continue;
        }
        let _ = prod.push_entire_slice(&remaining[..to_push]);
        remaining = &remaining[to_push..];
    }
    true
}

fn update_tail_cache(cache: &mut Vec<i32>, block: &[i32], max_len: usize) {
    if block.len() >= max_len {
        cache.clear();
        cache.extend_from_slice(&block[block.len() - max_len..]);
    } else {
        let overflow = (cache.len() + block.len()).saturating_sub(max_len);
        if overflow > 0 {
            cache.drain(..overflow);
        }
        cache.extend_from_slice(block);
    }
}

/// Sesión activa de reproducción de un archivo (o secuencia Gapless sobre el mismo stream).
pub struct Playback {
    stream: Option<Box<dyn OutputStream>>,
    decode_join: Option<JoinHandle<Result<()>>>,
    shared: Arc<SharedState>,
    live: Arc<Mutex<LiveSessionInfo>>,
    cmd_tx: mpsc::Sender<DecoderCommand>,
    meter: Consumer<MeterFrame>,
    fft_cons: Consumer<f32>,
    spectrum: SpectrumAnalyzer,
    dsp_params: DspRuntimeParams,
    volume: f32,
    volume_mode: VolumeControlMode,
    muted: bool,
    output_sample_rate: u32,
}

impl Playback {
    /// Formato lógico del archivo actualmente sonando.
    pub fn source_format(&self) -> StreamFormat {
        self.live
            .lock()
            .map(|l| l.source_format)
            .unwrap_or(StreamFormat {
                sample_rate: self.output_sample_rate,
                channels: 2,
                bits_per_sample: 16,
                is_float: false,
                is_dop: false,
            })
    }

    /// Metadatos de la pista actualmente sonando (se actualizan solos tras una transición gapless).
    pub fn metadata(&self) -> TrackMetadata {
        self.live
            .lock()
            .map(|l| l.metadata.clone())
            .unwrap_or_default()
    }

    /// Auditoría de ruta de señal (`Signal Path`) en tiempo real.
    pub fn signal_path(&self) -> SignalPathInfo {
        self.live
            .lock()
            .expect("lock de sesión viva")
            .signal_path
            .clone()
    }

    /// Ruta del archivo que está sonando en este instante.
    pub fn current_path(&self) -> PathBuf {
        self.live
            .lock()
            .map(|l| l.current_path.clone())
            .unwrap_or_default()
    }

    /// Número de transiciones Gapless realizadas sin cerrar el dispositivo de salida.
    pub fn gapless_transitions(&self) -> u64 {
        self.live
            .lock()
            .map(|l| l.gapless_transitions)
            .unwrap_or(0)
    }

    /// Si la siguiente pista precargada requirió cambio físico de frecuencia en Bit-Perfect,
    /// devuelve su ruta para que el controlador reabra el stream exclusivo a la nueva frecuencia.
    pub fn take_pending_rate_switch_track(&mut self) -> Option<PathBuf> {
        self.live
            .lock()
            .ok()
            .and_then(|mut l| l.pending_rate_switch.take())
    }

    /// Formato efectivamente negociado con el dispositivo de salida.
    pub fn negotiated(&self) -> &NegotiatedFormat {
        self.stream
            .as_ref()
            .expect("el stream de salida siempre existe mientras Playback está vivo")
            .negotiated()
    }

    /// Acceso directo al extremo consumidor del canal lock-free del vúmetro.
    pub fn meter(&mut self) -> &mut Consumer<MeterFrame> {
        &mut self.meter
    }

    /// Drena todos los frames pendientes del canal del vúmetro y devuelve el más reciente.
    pub fn latest_meter(&mut self) -> Option<MeterFrame> {
        let mut latest = None;
        while let Ok(frame) = self.meter.pop() {
            latest = Some(frame);
        }
        latest
    }

    /// Drena el tap lock-free FFT y calcula las 64 bandas logarítmicas normalizadas `[0.0, 1.0]`.
    pub fn spectrum_bands(&mut self) -> [f32; SPECTRUM_BANDS] {
        let paused_or_finished = self.is_paused() || self.is_finished();
        self.spectrum
            .drain_and_compute(&mut self.fft_cons, paused_or_finished)
    }

    /// Posición actual estimada de reproducción en segundos.
    pub fn position_secs(&self) -> f64 {
        let base = self.shared.base_position_secs();
        let played = self.shared.frames_played.load(Ordering::Relaxed);
        base + (played as f64 / f64::from(self.output_sample_rate.max(1)))
    }

    /// Duración total estimada de la pista actual en segundos, si está disponible.
    pub fn duration_secs(&self) -> Option<f64> {
        let (total_frames, rate) = self
            .live
            .lock()
            .ok()
            .map(|l| (l.total_frames, l.source_format.sample_rate))?;
        total_frames.map(|f| f as f64 / f64::from(rate.max(1)))
    }

    /// Número acumulado de underruns ocurridos durante la reproducción.
    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }

    /// `true` si el dispositivo de hardware se desconectó o invalidó en caliente.
    pub fn device_lost(&self) -> bool {
        self.shared.device_lost.load(Ordering::Acquire)
    }

    /// Pausa la reproducción (enviando silencio sin soltar el modo exclusivo).
    pub fn pause(&self) {
        self.shared.paused.store(true, Ordering::Release);
    }

    /// Reanuda la reproducción tras una pausa.
    pub fn resume(&self) {
        self.shared.paused.store(false, Ordering::Release);
    }

    /// Alterna entre pausa y reproducción, devolviendo `true` si queda en pausa.
    pub fn toggle_pause(&self) -> bool {
        let was_paused = self.shared.paused.fetch_xor(true, Ordering::AcqRel);
        !was_paused
    }

    /// Indica si la reproducción está actualmente pausada.
    pub fn is_paused(&self) -> bool {
        self.shared.paused.load(Ordering::Acquire)
    }

    /// Desplaza la reproducción a la posición indicada en segundos.
    pub fn seek_secs(&self, target_secs: f64) {
        let clamped = if let Some(dur) = self.duration_secs() {
            target_secs.clamp(0.0, (dur - 0.1).max(0.0))
        } else {
            target_secs.max(0.0)
        };
        let _ = self.cmd_tx.send(DecoderCommand::Seek(clamped));
    }

    /// Desplaza la reproducción de forma relativa (`+5.0` o `-5.0` segundos).
    pub fn seek_relative(&self, delta_secs: f64) {
        self.seek_secs(self.position_secs() + delta_secs);
    }

    /// Precarga de forma asíncrona la siguiente pista para transición **True Gapless**.
    pub fn preload_next(&self, path: PathBuf) {
        let _ = self.cmd_tx.send(DecoderCommand::PreloadNext(path));
    }

    /// Cancela la pista precargada pendiente.
    pub fn clear_preloaded_next(&self) {
        let _ = self.cmd_tx.send(DecoderCommand::ClearNext);
    }

    /// Volumen actual en `[0.0, 1.0]`.
    pub fn volume(&self) -> f32 {
        self.volume
    }

    /// Modo de control de volumen activo (`HardwareEndpoint`, `LockedBitPerfect`, `SoftwareDsp`).
    pub fn volume_mode(&self) -> VolumeControlMode {
        self.volume_mode
    }

    /// Indica si el silenciamiento (`mute`) está activo en modo DSP.
    pub fn is_muted(&self) -> bool {
        self.muted
    }

    /// Ajusta el volumen respetando estrictamente el modo Bit-Perfect.
    pub fn set_volume(&mut self, scalar: f32) -> Result<(f32, VolumeControlMode)> {
        let clamped = scalar.clamp(0.0, 1.0);
        if self.dsp_params.bit_perfect {
            if let Some(stream) = &self.stream
                && stream.negotiated().hardware_volume_supported
                && stream.set_hardware_volume(clamped)?
            {
                self.volume = clamped;
                self.volume_mode = VolumeControlMode::HardwareEndpoint;
                return Ok((self.volume, self.volume_mode));
            }
            self.volume = 1.0;
            self.volume_mode = VolumeControlMode::LockedBitPerfect;
            return Ok((1.0, VolumeControlMode::LockedBitPerfect));
        }

        self.volume = clamped;
        self.volume_mode = VolumeControlMode::SoftwareDsp;
        self.dsp_params.software_volume = clamped;
        let _ = self.cmd_tx.send(DecoderCommand::UpdateDsp(self.dsp_params));
        Ok((self.volume, self.volume_mode))
    }

    /// Alterna el silencio (solo tiene efecto en modo DSP; en Bit-Perfect no altera muestras).
    pub fn toggle_mute(&mut self) -> bool {
        if self.dsp_params.bit_perfect {
            return false;
        }
        self.muted = !self.muted;
        self.dsp_params.muted = self.muted;
        let _ = self.cmd_tx.send(DecoderCommand::UpdateDsp(self.dsp_params));
        self.muted
    }

    /// Indica si el modo Bit-Perfect está activado en esta sesión.
    pub fn is_bit_perfect_enabled(&self) -> bool {
        self.dsp_params.bit_perfect
    }

    /// Alterna en caliente entre modo **Bit-Perfect** (bypass total) y modo **DSP 64-bit C++**.
    pub fn set_bit_perfect(&mut self, enabled: bool) {
        self.dsp_params.bit_perfect = enabled;
        if enabled {
            self.muted = false;
            self.dsp_params.muted = false;
            if let Some(stream) = &self.stream
                && stream.negotiated().hardware_volume_supported
            {
                self.volume_mode = VolumeControlMode::HardwareEndpoint;
                if let Some(hw) = stream.hardware_volume() {
                    self.volume = hw;
                }
            } else {
                self.volume_mode = VolumeControlMode::LockedBitPerfect;
                self.volume = 1.0;
            }
        } else {
            self.volume_mode = VolumeControlMode::SoftwareDsp;
            self.dsp_params.software_volume = self.volume;
        }
        let _ = self.cmd_tx.send(DecoderCommand::UpdateDsp(self.dsp_params));
    }

    /// Modo ReplayGain 2.0 configurado actualmente.
    pub fn replay_gain_mode(&self) -> ReplayGainMode {
        self.dsp_params.replay_gain_mode
    }

    /// Cambia el modo ReplayGain 2.0 en caliente.
    pub fn set_replay_gain_mode(&mut self, mode: ReplayGainMode) {
        self.dsp_params.replay_gain_mode = mode;
        let _ = self.cmd_tx.send(DecoderCommand::UpdateDsp(self.dsp_params));
    }

    /// Actualiza en caliente las etiquetas ReplayGain de la pista actual (ej. tras analizar EBU R128).
    pub fn update_replay_gain_tags(&mut self, tags: ReplayGainTags) {
        let _ = self.cmd_tx.send(DecoderCommand::UpdateReplayGainTags(tags));
    }

    /// Indica si la reproducción finalizó (drenó el buffer tras EOS o se detuvo).
    pub fn is_finished(&self) -> bool {
        self.stream
            .as_ref()
            .map(|s| s.is_finished())
            .unwrap_or(true)
    }

    /// Detiene la reproducción y espera a que concluyan el hilo de render y el decodificador.
    pub fn stop(mut self) -> Result<()> {
        self.shared.stop.store(true, Ordering::Release);

        let stream_res = if let Some(stream) = self.stream.take() {
            stream.stop()
        } else {
            Ok(())
        };

        let decode_res = if let Some(handle) = self.decode_join.take() {
            match handle.join() {
                Ok(res) => res,
                Err(_) => Err(AudioError::Decode(
                    "pánico en el hilo decodificador".into(),
                )),
            }
        } else {
            Ok(())
        };

        stream_res.and(decode_res)
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(stream) = self.stream.take() {
            let _ = stream.stop();
        }
        if let Some(handle) = self.decode_join.take() {
            let _ = handle.join();
        }
    }
}
