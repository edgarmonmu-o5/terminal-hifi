//! Abstracción de backends de salida de audio y estado compartido lock-free.
//!
//! # Invariante del ring buffer
//! Tanto el productor (hilo de decodificación) como el consumidor (hilo de render)
//! deben leer y escribir **siempre en múltiplos exactos de `channels` muestras** (`i32`),
//! de modo que la alineación de canales intercalados jamás se desfase entre bloques.

#[cfg(target_os = "linux")]
pub mod alsa;
#[cfg(feature = "asio")]
pub mod asio;
#[cfg(windows)]
pub mod wasapi;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rtrb::{Consumer, Producer};

use crate::error::Result;
use crate::format::{NegotiatedFormat, StreamFormat};
use crate::meter::MeterFrame;
use crate::signal_path::WasapiTimingMode;

/// Estado compartido exclusivamente mediante operaciones atómicas entre el hilo de control,
/// el hilo decodificador y el hilo de salida en tiempo real.
#[derive(Debug, Default)]
pub struct SharedState {
    /// Señal de parada inmediata solicitada por el usuario o por error.
    pub stop: AtomicBool,
    /// Pausa lógica: el hilo de render envía silencio sin detener el reloj del hardware.
    pub paused: AtomicBool,
    /// Silencio en la salida, incluido el audio ya precargado.
    pub muted: AtomicBool,
    /// DoP requiere marcadores válidos incluso en pausa.
    pub dop: AtomicBool,
    pub(crate) next_marker_fa: AtomicBool,
    /// El hilo decodificador ya llenó el colchón inicial del ring buffer para arrancar sin underruns.
    pub prefill_ready: AtomicBool,
    /// El hilo decodificador alcanzó el final del archivo y no empujará más muestras.
    pub eos: AtomicBool,
    /// El hilo de render drenó el buffer del dispositivo tras `eos` o finalizó su ejecución.
    pub finished: AtomicBool,
    /// Solicitud lock-free de vaciado inmediato del ring buffer (ej. tras un `seek`).
    pub flush_ring: AtomicBool,
    pub(crate) discard_at: AtomicU64,
    pub(crate) discard_frames: AtomicU64,
    pub(crate) seeking: AtomicBool,
    /// El hilo de render detectó pérdida/desconexión del dispositivo de hardware (hot-plug).
    pub device_lost: AtomicBool,
    /// El backend reportó dispositivo ocupado de forma transitoria.
    pub device_busy: AtomicBool,
    /// Total acumulado de frames entregados al dispositivo desde `base_position_secs`.
    pub frames_played: AtomicU64,
    pub(crate) rendered_frames: AtomicU64,
    /// Número de bloques en los que el ring buffer se quedó vacío antes de `eos`.
    pub underruns: AtomicU64,
    /// Posición base en segundos (`f64::to_bits`) tras un `seek` o transición gapless.
    pub base_position_bits: AtomicU64,
}

impl SharedState {
    /// Crea un nuevo estado compartido inicializado a cero / falso.
    pub fn new() -> Self {
        Self::default()
    }

    /// Establece la posición base en segundos (atómico, sin locks).
    pub fn set_base_position_secs(&self, secs: f64) {
        self.base_position_bits
            .store(secs.max(0.0).to_bits(), Ordering::Release);
    }

    /// Lee la posición base actual en segundos.
    pub fn base_position_secs(&self) -> f64 {
        f64::from_bits(self.base_position_bits.load(Ordering::Acquire))
    }
}

/// Extremos lock-free entregados al hilo de salida de audio al abrir un flujo.
pub struct RenderSource {
    /// Consumidor SPSC de muestras canónicas `i32` intercaladas (en múltiplos de `channels`).
    pub samples: Consumer<i32>,
    /// Productor SPSC de instantáneas de vúmetro calculadas en el hilo de render.
    pub meter: Producer<MeterFrame>,
    /// Tap SPSC mono opcional para el analizador de espectro FFT (64 bandas).
    pub fft_tap: Option<Producer<f32>>,
    /// Estado atómico compartido entre hilos.
    pub shared: Arc<SharedState>,
}

impl RenderSource {
    /// Entrega bloques sin locks ni asignaciones. El silencio se aplica aquí,
    /// después del búfer, para cubrir también las muestras previas al comando.
    pub fn fill(&mut self, dst: &mut [i32], channels: usize) -> usize {
        assert!(channels > 0 && dst.len().is_multiple_of(channels));
        let flushing = self.shared.flush_ring.load(Ordering::Acquire);
        if flushing {
            let n = self.samples.slots() / channels * channels;
            if n != 0
                && let Ok(chunk) = self.samples.read_chunk(n)
            {
                chunk.commit_all();
            }
            self.shared.discard_frames.store(0, Ordering::Release);
            self.shared.flush_ring.store(false, Ordering::Release);
        }
        let used = if flushing || self.shared.paused.load(Ordering::Acquire) {
            0
        } else {
            let skip = self.shared.discard_frames.load(Ordering::Acquire);
            let offset = if skip > 0 {
                let left = self
                    .shared
                    .discard_at
                    .load(Ordering::Relaxed)
                    .saturating_sub(self.shared.frames_played.load(Ordering::Acquire));
                let count = (left as usize).min(dst.len() / channels) * channels;
                let (got, _) = self.samples.pop_partial_slice(&mut dst[..count]);
                let done = got.len();
                if done / channels == left as usize {
                    let n = (skip as usize).min(self.samples.slots() / channels);
                    if let Ok(chunk) = self.samples.read_chunk(n * channels) {
                        chunk.commit_all();
                        self.shared
                            .discard_frames
                            .fetch_sub(n as u64, Ordering::AcqRel);
                    }
                }
                done
            } else {
                0
            };
            let (got, rest) = self.samples.pop_partial_slice(&mut dst[offset..]);
            if !rest.is_empty() && !self.shared.eos.load(Ordering::Acquire) {
                self.shared.underruns.fetch_add(1, Ordering::Relaxed);
            }
            offset + got.len()
        };
        let silence_from = if self.shared.muted.load(Ordering::Acquire) {
            0
        } else {
            used
        };
        if self.shared.dop.load(Ordering::Relaxed) {
            // El marcador depende del reloj de salida, incluso después de una pausa o seek.
            let mut fa = self.shared.next_marker_fa.load(Ordering::Relaxed);
            for (i, frame) in dst.chunks_exact_mut(channels).enumerate() {
                let marker = if fa { 0xfa00_0000u32 } else { 0x0500_0000 };
                for sample in frame {
                    let bits = if i * channels >= silence_from {
                        0x0069_6900
                    } else {
                        *sample as u32 & 0x00ff_ff00
                    };
                    *sample = (marker | bits) as i32;
                }
                fa = !fa;
            }
            self.shared.next_marker_fa.store(fa, Ordering::Relaxed);
        } else {
            dst[silence_from..].fill(0);
        }
        self.shared
            .rendered_frames
            .fetch_add((used / channels) as u64, Ordering::Relaxed);
        used / channels
    }
}

/// Parámetros solicitados al abrir un flujo de salida en un backend.
#[derive(Clone, Debug)]
pub struct StreamRequest {
    /// `device_id` exacto o subcadena opcional del nombre del dispositivo (`None` = predeterminado).
    pub device: Option<String>,
    /// Formato lógico del flujo de entrada.
    pub format: StreamFormat,
    /// Duración deseada del buffer del dispositivo en milisegundos (por defecto 20 ms).
    pub buffer_ms: u32,
    /// Modo de temporización WASAPI Exclusivo (`Events` o `Polling`).
    pub timing_mode: WasapiTimingMode,
    /// Permite negociar una frecuencia alternativa exclusiva si el DAC rechaza la original
    /// (solo usado cuando el usuario habilita modo DSP o fallback de remuestreo).
    pub allow_rate_fallback: bool,
    /// PCM with the Windows mixer. Never set on an exclusive or DoP request.
    pub shared_mode: bool,
}

impl StreamRequest {
    /// Crea una solicitud con el dispositivo por defecto, 20 ms, `Events` y sin fallback de frecuencia.
    pub fn new(format: StreamFormat) -> Self {
        Self {
            device: None,
            format,
            buffer_ms: 20,
            timing_mode: WasapiTimingMode::Events,
            allow_rate_fallback: false,
            shared_mode: false,
        }
    }
}

/// Descripción de un dispositivo de salida de audio disponible en el sistema.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeviceInfo {
    /// Identificador estable del dispositivo según el sistema operativo.
    pub id: String,
    /// Nombre legible para el usuario.
    pub name: String,
    /// `true` si corresponde al dispositivo de salida predeterminado.
    pub is_default: bool,
}

/// Contrato que debe implementar cada backend de salida (WASAPI, ALSA, etc.).
pub trait AudioBackend: Send {
    /// Nombre descriptivo del backend.
    fn name(&self) -> &'static str;

    /// Lista los dispositivos de reproducción disponibles.
    fn list_devices(&self) -> Result<Vec<DeviceInfo>>;

    /// Abre un flujo de salida exclusivo/directo al hardware para el formato solicitado.
    fn open(&mut self, req: &StreamRequest, src: RenderSource) -> Result<Box<dyn OutputStream>>;
}

/// Flujo de salida activo gestionado por el backend.
pub trait OutputStream: Send {
    /// Formato efectivamente negociado con el dispositivo de hardware.
    fn negotiated(&self) -> &NegotiatedFormat;

    /// Indica si la reproducción terminó de forma natural o fue detenida.
    fn is_finished(&self) -> bool;

    /// Actual endpoint, including when the default was selected implicitly.
    fn endpoint_id(&self) -> Option<&str> {
        None
    }

    /// Consulta el volumen físico actual del DAC (`[0.0, 1.0]`) si lo soporta.
    fn hardware_volume(&self) -> Option<f32> {
        None
    }

    /// Ajusta el volumen físico del DAC (`[0.0, 1.0]`) sin alterar los samples PCM.
    /// Devuelve `Ok(true)` si el DAC aplicó el volumen por hardware.
    fn set_hardware_volume(&self, _scalar: f32) -> Result<bool> {
        Ok(false)
    }

    /// Detiene el flujo y espera de forma ordenada a que finalice el hilo de salida.
    fn stop(self: Box<Self>) -> Result<()>;
}

/// Guardia RAII de planificación multimedia/QoS para el hilo decodificador (`thfi-decode`).
///
/// En Windows registra el hilo en MMCSS `"Audio"` y desactiva el estrangulamiento `EcoQoS`
/// (`ThreadPowerThrottling`) para que la decodificación DSD/DSP no sufra caídas en modo
/// Ahorro de Energía, manteniendo prioridad inferior al hilo de tiempo real `"Pro Audio"`.
pub struct DecodeThreadQoSGuard {
    #[cfg(windows)]
    _inner: wasapi::DecodeThreadQoSGuard,
}

/// Activa la política de planificación de audio del hilo actual (`thfi-decode`).
pub fn register_decode_thread_qos() -> DecodeThreadQoSGuard {
    DecodeThreadQoSGuard {
        #[cfg(windows)]
        _inner: wasapi::DecodeThreadQoSGuard::register(),
    }
}

/// Crea el backend de salida predeterminado para la plataforma actual.
pub fn default_backend() -> Result<Box<dyn AudioBackend>> {
    #[cfg(windows)]
    {
        Ok(Box::new(wasapi::WasapiBackend::new()))
    }
    #[cfg(target_os = "linux")]
    {
        Ok(Box::new(alsa::AlsaBackend::new("hw:0,0")))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Err(crate::error::AudioError::Unsupported(
            "no hay backend de audio implementado para esta plataforma",
        ))
    }
}

#[test]
fn dop_silence_replaces_payload_and_keeps_the_carrier_clock() {
    let (mut tx, samples) = rtrb::RingBuffer::new(8);
    tx.push_entire_slice(&[0x05123400; 8]).unwrap();
    let shared = Arc::new(SharedState::new());
    shared.dop.store(true, Ordering::Release);
    let mut src = RenderSource {
        samples,
        shared: shared.clone(),
        fft_tap: None,
        meter: crate::meter_channel().0,
    };
    shared.muted.store(true, Ordering::Release);
    let mut dst = [0; 6];
    assert_eq!(src.fill(&mut dst, 2), 3);
    assert_eq!(
        dst.map(|v| v as u32),
        [
            0x05696900, 0x05696900, 0xfa696900, 0xfa696900, 0x05696900, 0x05696900
        ]
    );
    shared.muted.store(false, Ordering::Release);
    shared.paused.store(true, Ordering::Release);
    assert_eq!(src.fill(&mut dst[..2], 2), 0);
    assert_eq!(dst[0] as u32, 0xfa696900);
    shared.paused.store(false, Ordering::Release);
    assert_eq!(src.fill(&mut dst[..2], 2), 1);
    assert_eq!(dst[0], 0x05123400);
}
