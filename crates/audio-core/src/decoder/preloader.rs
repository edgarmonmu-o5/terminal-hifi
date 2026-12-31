//! Precarga asíncrona de la siguiente pista (`DualSourcePreloader`) para transiciones
//! **True Gapless** en el límite exacto de muestra, y mezcla cosenoidal opcional para
//! contenedores no gapless en modo DSP.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::error::{AudioError, Result};
use crate::metadata::TrackMetadata;
use crate::{Decoder, DsdOutputMode, Source};

const PRELOAD_TARGET_SAMPLES: usize = 16_384;

/// Pista siguiente ya abierta y con sus primeras muestras `i32` pre-decodificadas.
pub struct PreloadedTrack {
    /// Ruta del archivo precargado.
    pub path: PathBuf,
    pub source: Source,
    /// Decodificador listo para continuar leyendo tras `initial_pcm`.
    pub decoder: Box<dyn Decoder>,
    /// Metadatos y etiquetas ReplayGain leídos en segundo plano.
    pub metadata: TrackMetadata,
    /// Primeras muestras canónicas `i32` intercaladas para latencia de cambio = 0 ms.
    pub initial_pcm: Vec<i32>,
}

/// Precargador de pista siguiente gestionado exclusivamente desde el hilo no-RT `thfi-decode`.
/// Nunca se toca desde el hilo de tiempo real `thfi-render`.
pub struct DualSourcePreloader {
    slot: Arc<Mutex<Option<std::result::Result<PreloadedTrack, String>>>>,
    target_path: Option<Source>,
}

impl Default for DualSourcePreloader {
    fn default() -> Self {
        Self::new()
    }
}

impl DualSourcePreloader {
    /// Crea un precargador vacío.
    pub fn new() -> Self {
        Self {
            slot: Arc::new(Mutex::new(None)),
            target_path: None,
        }
    }

    /// Inicia la apertura y pre-decodificación de `path` en un hilo de fondo `thfi-preload`.
    pub fn preload_async(&mut self, source: impl Into<Source>, dsd_mode: DsdOutputMode) {
        let source = source.into();
        let path = source.path.clone();
        self.target_path = Some(source.clone());
        // Cada petición tiene su propio buzón. Un hilo anterior que termine tarde
        // no puede sustituir la siguiente pista de una cola nueva.
        self.slot = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&self.slot);

        let _ = thread::Builder::new()
            .name("thfi-preload".into())
            .spawn(move || {
                let outcome = (|| -> std::result::Result<PreloadedTrack, String> {
                    let metadata = source.metadata();
                    let mut decoder = source.open(dsd_mode).map_err(|e| e.to_string())?;
                    let mut initial_pcm = Vec::with_capacity(PRELOAD_TARGET_SAMPLES);
                    let mut packet_buf = Vec::with_capacity(4_096);
                    while initial_pcm.len() < PRELOAD_TARGET_SAMPLES {
                        match decoder.read(&mut packet_buf) {
                            Ok(0) => break,
                            Ok(_) => initial_pcm.extend_from_slice(&packet_buf),
                            Err(err) => return Err(err.to_string()),
                        }
                    }
                    Ok(PreloadedTrack {
                        source,
                        path,
                        decoder,
                        metadata,
                        initial_pcm,
                    })
                })();

                if let Ok(mut guard) = slot.lock() {
                    *guard = Some(outcome);
                }
            });
    }

    /// Cancela cualquier pista precargada pendiente.
    pub fn clear(&mut self) {
        self.target_path = None;
        if let Ok(mut guard) = self.slot.lock() {
            *guard = None;
        }
    }

    /// Ruta actualmente objetivo de precarga, si hay alguna.
    pub fn target_path(&self) -> Option<&Path> {
        self.target_path.as_ref().map(|s| s.path.as_path())
    }
    pub fn target(&self) -> Option<&Source> {
        self.target_path.as_ref()
    }

    /// Consume la pista precargada si ya terminó o la abre síncronamente si aún estaba en curso.
    pub fn take_ready_or_load(
        &mut self,
        dsd_mode: DsdOutputMode,
    ) -> Result<Option<PreloadedTrack>> {
        let Some(source) = self.target_path.take() else {
            return Ok(None);
        };

        if let Ok(mut guard) = self.slot.lock()
            && let Some(res) = guard.take()
        {
            return res.map(Some).map_err(AudioError::Decode);
        }

        let metadata = source.metadata();
        let decoder = source.open(dsd_mode)?;
        Ok(Some(PreloadedTrack {
            path: source.path.clone(),
            source,
            decoder,
            metadata,
            initial_pcm: Vec::new(),
        }))
    }
}

/// Aplica un micro-crossfade cosenoidal suave entre la cola de la pista A (`tail`) y el inicio
/// de la pista B (`head`) sobre muestras canónicas `i32`.
///
/// Solo debe invocarse cuando `bit_perfect == false`, `soft_crossfade == true` y alguno de los
/// contenedores es [`crate::signal_path::GaplessSupport::SoftCrossfadeFallback`].
pub fn blend_soft_crossfade_i32(tail: &[i32], head: &mut [i32], channels: usize) {
    let ch = channels.max(1);
    let frames = tail.len().min(head.len()) / ch;
    if frames == 0 {
        return;
    }
    let denom = frames as f64;
    for f in 0..frames {
        let t = (f as f64) / denom;
        let fade_in = 0.5 - 0.5 * (std::f64::consts::PI * t).cos();
        let fade_out = 1.0 - fade_in;
        let base = f * ch;
        for c in 0..ch {
            let mixed = f64::from(tail[base + c]) * fade_out + f64::from(head[base + c]) * fade_in;
            head[base + c] = mixed
                .round()
                .clamp(f64::from(i32::MIN), f64::from(i32::MAX))
                as i32;
        }
    }
}
