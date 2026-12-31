//! Backend de salida directa al hardware para Linux mediante ALSA (`hw:CARD,DEV`).
//!
//! # Diseño previsto (hito posterior)
//! - Apertura directa de dispositivos `hw:CARD,DEV` (sin `plug`, `dmix` ni PulseAudio/PipeWire)
//!   para garantizar una ruta bit-perfect hasta el DAC.
//! - Configuración de `snd_pcm_hw_params_set_rate_resample(..., 0)` para prohibir cualquier
//!   remuestreo en software y exigir coincidencia exacta de la frecuencia de muestreo del archivo.
//! - Negociación de formatos intercalados (`RWInterleaved`) en orden de precisión:
//!   `S16_LE`, `S24_3LE`, `S32_LE` (coincidiendo con `ContainerFormat`).
//! - Hilo de render en tiempo real con prioridad `SCHED_FIFO` (si está permitido), consumiendo
//!   el ring buffer `rtrb` sin asignaciones ni locks.

use crate::backend::{AudioBackend, DeviceInfo, OutputStream, RenderSource, StreamRequest};
use crate::error::{AudioError, Result};

/// Backend ALSA directo al hardware (`hw:`) preparado para Linux.
pub struct AlsaBackend {
    /// Identificador de dispositivo ALSA por defecto (por ejemplo `"hw:0,0"`).
    pub device: String,
}

impl AlsaBackend {
    /// Crea una instancia de `AlsaBackend` apuntando al dispositivo `hw:` especificado.
    pub fn new(device: impl Into<String>) -> Self {
        Self {
            device: device.into(),
        }
    }
}

impl AudioBackend for AlsaBackend {
    fn name(&self) -> &'static str {
        "ALSA (hw)"
    }

    fn list_devices(&self) -> Result<Vec<DeviceInfo>> {
        Err(AudioError::Unsupported("backend ALSA: hito posterior"))
    }

    fn open(&mut self, _req: &StreamRequest, _src: RenderSource) -> Result<Box<dyn OutputStream>> {
        Err(AudioError::Unsupported("backend ALSA: hito posterior"))
    }
}
