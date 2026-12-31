//! Decodificadores de audio, clasificación gapless, soporte DSD (`.dsf` / `.dff` en DoP y DSD→PCM) y precarga dual.

pub mod dff;
pub mod dsd;
mod external;
pub mod preloader;
pub mod symphonia_dec;

use std::fs::File;
use std::path::Path;

use crate::error::{AudioError, Result};
use crate::format::StreamFormat;
use crate::signal_path::GaplessSupport;

pub use dff::{DffDecoder, DffHeader};
pub use dsd::{DsdOutputMode, DsfDecoder, DsfHeader, can_decimate_dsd_to_pcm, dop_pack, dop_rate};
pub use preloader::{DualSourcePreloader, PreloadedTrack, blend_soft_crossfade_i32};
pub use symphonia_dec::SymphoniaDecoder;

/// Información técnica del códec y contenedor decodificado para la ruta de señal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CodecInfo {
    /// Nombre del códec (ej. `"FLAC"`, `"PCM"`, `"MP3"`, `"DSD64"`).
    pub codec_name: String,
    /// Nombre del contenedor (ej. `"flac"`, `"wav"`, `"dsf"`).
    pub container_name: String,
    /// Soporte gapless fiable o fallback a crossfade en modo DSP.
    pub gapless_support: GaplessSupport,
    /// `true` cuando las muestras emitidas son tramas **DoP v1.1** (`0x05`/`0xFA`).
    pub is_dop: bool,
    /// Frecuencia nativa DSD en Hz si proviene de un archivo `.dsf`.
    pub dsd_native_rate: Option<u32>,
    /// `true` si proviene de un `.dsf` decimado a PCM con el filtro FIR C++.
    pub dsd_to_pcm_active: bool,
}

/// Extensiones de archivo soportadas por el motor `audio-core`.
pub const SUPPORTED_EXTENSIONS: &[&str] = &[
    "flac", "wav", "wave", "aiff", "aif", "mp3", "ogg", "oga", "m4a", "mp4", "aac", "alac", "dsf",
    "dff", "wv", "opus",
];

/// Indica si una ruta corresponde a un archivo DSD (`.dsf` o `.dff`).
pub fn is_dsd_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("dsf") || ext.eq_ignore_ascii_case("dff"))
}

/// Lee únicamente la cabecera DSD (`.dsf` o `.dff`) para obtener la frecuencia nativa en Hz.
pub fn peek_dsd_rate(path: &Path) -> Option<u32> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let mut file = File::open(path).ok()?;
    match ext.as_str() {
        "dsf" => DsfHeader::parse(&mut file).ok().map(|h| h.dsd_rate),
        "dff" => DffHeader::parse(&mut file).ok().map(|h| h.dsd_rate),
        _ => None,
    }
}

/// Indica si una ruta corresponde a una extensión de audio soportada.
pub fn is_supported_audio_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| SUPPORTED_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// Interfaz común para todos los decodificadores de audio de `audio-core`.
///
/// Todos los decodificadores entregan muestras en el formato interno canónico:
/// `i32` intercaladas y justificadas a la izquierda.
pub trait Decoder: Send {
    /// Formato lógico del flujo decodificado.
    fn format(&self) -> StreamFormat;

    /// Información descriptiva del códec, contenedor y modo gapless/DSD.
    fn codec_info(&self) -> CodecInfo;

    /// Número total de frames del archivo si el contenedor lo conoce.
    fn total_frames(&self) -> Option<u64>;

    /// Limpia `out` y lo rellena con el siguiente bloque de muestras `i32`
    /// intercaladas y justificadas a la izquierda.
    ///
    /// Devuelve el número de **frames** escritos en `out`. `Ok(0)` indica el
    /// final natural del flujo (EOS).
    fn read(&mut self, out: &mut Vec<i32>) -> Result<usize>;

    /// Desplaza la posición de lectura al instante indicado en segundos y devuelve
    /// la posición real alcanzada en segundos (calculada con `TimeBase` o bloque DSF).
    fn seek(&mut self, seconds: f64) -> Result<f64>;
}

/// Abre el decodificador adecuado para `path` usando `DsdOutputMode::DoP` por defecto para `.dsf`.
pub fn open_decoder(path: &Path) -> Result<Box<dyn Decoder>> {
    open_decoder_with_dsd_mode(path, DsdOutputMode::DoP)
}

/// Abre el decodificador adecuado permitiendo elegir el modo DSD (`DoP` o `Pcm { target_rate }`).
pub fn open_decoder_with_dsd_mode(
    path: &Path,
    dsd_mode: DsdOutputMode,
) -> Result<Box<dyn Decoder>> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "wv" | "opus" => Ok(Box::new(external::External::open(path, &ext)?)),
        "flac" | "wav" | "wave" | "aiff" | "aif" | "mp3" | "ogg" | "oga" | "m4a" | "mp4"
        | "aac" | "alac" => {
            let dec = match SymphoniaDecoder::open(path, &ext) {
                Ok(d) => d,
                Err(e) if ext == "ogg" || ext == "oga" => {
                    return external::External::open(path, &ext)
                        .map(|x| Box::new(x) as Box<dyn Decoder>)
                        .map_err(|_| e);
                }
                Err(e) => return Err(e),
            };
            Ok(Box::new(dec))
        }
        "dsf" => {
            let dec = DsfDecoder::open(path, dsd_mode)?;
            Ok(Box::new(dec))
        }
        "dff" => {
            let dec = match DffDecoder::open(path, dsd_mode) {
                Ok(d) => d,
                Err(AudioError::Decode(msg)) if msg.contains("DST") => {
                    return Ok(Box::new(external::External::open(path, &ext)?));
                }
                Err(e) => return Err(e),
            };
            Ok(Box::new(dec))
        }
        other => Err(AudioError::UnsupportedFile(if other.is_empty() {
            path.display().to_string()
        } else {
            format!(".{other}")
        })),
    }
}
