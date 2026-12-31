//! Tipos de error del motor `audio-core`.

use thiserror::Error;

/// Error unificado del motor de audio.
#[derive(Debug, Error)]
pub enum AudioError {
    /// Error de entrada/salida del sistema de archivos.
    #[error("error de E/S: {0}")]
    Io(#[from] std::io::Error),

    /// Error al demultiplexar o decodificar el flujo de audio.
    #[error("error de decodificación: {0}")]
    Decode(String),

    /// El archivo no contiene ninguna pista de audio válida.
    #[error("el archivo no contiene ninguna pista de audio")]
    NoAudioTrack,

    /// Extensión o contenedor no soportado por el motor.
    #[error("formato de archivo no soportado: {0}")]
    UnsupportedFile(String),

    /// El dispositivo de salida no admite la combinación solicitada en modo exclusivo.
    #[error(
        "formato no soportado por el dispositivo ({sample_rate} Hz, {channels} ch, {bits} bits): {reason}"
    )]
    UnsupportedFormat {
        sample_rate: u32,
        channels: u16,
        bits: u16,
        reason: String,
    },

    /// Otro proceso ya tiene abierto el dispositivo en modo exclusivo.
    #[error("el dispositivo de audio está en uso por otra aplicación en modo exclusivo")]
    DeviceInUse,

    /// El modo exclusivo está deshabilitado en las propiedades del dispositivo en Windows.
    #[error(
        "el modo exclusivo no está permitido en este dispositivo (actívalo en Propiedades de sonido > Opciones avanzadas)"
    )]
    ExclusiveNotAllowed,

    /// No se encontró un dispositivo que coincida con el criterio solicitado.
    #[error("no se encontró el dispositivo de audio: {0}")]
    DeviceNotFound(String),

    /// Error genérico del backend de salida.
    #[error("error del backend de audio: {0}")]
    Backend(String),

    /// Funcionalidad todavía no implementada o no disponible en esta plataforma.
    #[error("funcionalidad no soportada: {0}")]
    Unsupported(&'static str),

    /// Fallo irrecuperable durante el streaming en tiempo real.
    #[error("fallo en el flujo de salida de audio: {0}")]
    StreamFailed(String),
}

impl From<symphonia::core::errors::Error> for AudioError {
    fn from(err: symphonia::core::errors::Error) -> Self {
        Self::Decode(err.to_string())
    }
}

/// Alias de resultado usado en todo `audio-core`.
pub type Result<T> = std::result::Result<T, AudioError>;
