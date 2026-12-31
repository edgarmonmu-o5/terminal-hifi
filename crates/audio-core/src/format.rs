//! Formatos de flujo, negociación de contenedores bit-perfect y empaquetado PCM.
//!
//! El formato interno canónico de `audio-core` son muestras `i32` intercaladas
//! **justificadas a la izquierda** (escala completa de 32 bits):
//! - PCM 16 bits firmado ocupa los 16 bits más significativos (`s16 << 16`).
//! - PCM 24 bits firmado ocupa los 24 bits más significativos (`s24 << 8`).
//! - PCM 32 bits firmado ocupa los 32 bits completos.
//! - DoP v1.1 ocupa los 24 bits más significativos (`[0x05/0xFA][MSB][LSB][0x00]`).

use crate::signal_path::WasapiTimingMode;

/// Formato lógico del audio decodificado de origen.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StreamFormat {
    /// Frecuencia de muestreo en Hz (por ejemplo 44100, 96000, 176400, 192000).
    pub sample_rate: u32,
    /// Número de canales intercalados (por ejemplo 2 para estéreo).
    pub channels: u16,
    /// Profundidad de bits significativa del archivo original (16, 24, 32).
    pub bits_per_sample: u16,
    /// Indica si la fuente decodifica en punto flotante o sin profundidad entera exacta (ej. MP3).
    pub is_float: bool,
    /// `true` cuando el flujo transporta tramas **DoP v1.1** (exige >= 24 bits bit-exactos).
    pub is_dop: bool,
}

/// Contenedor entero en little-endian enviado al hardware de audio.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContainerFormat {
    /// 16 bits firmados empaquetados en 2 bytes.
    S16,
    /// 24 bits firmados empaquetados en 3 bytes (sin relleno).
    S24Packed,
    /// 24 bits válidos justificados al MSB dentro de un contenedor de 32 bits (4 bytes).
    S24In32,
    /// 32 bits firmados completos en 4 bytes.
    S32,
}

impl ContainerFormat {
    /// Tamaño total en bits del contenedor en memoria.
    pub const fn store_bits(self) -> u16 {
        match self {
            Self::S16 => 16,
            Self::S24Packed => 24,
            Self::S24In32 => 32,
            Self::S32 => 32,
        }
    }

    /// Bits válidos por muestra (`wValidBitsPerSample` en `WAVEFORMATEXTENSIBLE`).
    pub const fn valid_bits(self) -> u16 {
        match self {
            Self::S16 => 16,
            Self::S24Packed => 24,
            Self::S24In32 => 24,
            Self::S32 => 32,
        }
    }

    /// Tamaño por muestra en bytes.
    pub const fn bytes(self) -> usize {
        (self.store_bits() / 8) as usize
    }
}

/// Formato realmente negociado con el dispositivo de salida.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NegotiatedFormat {
    /// Frecuencia de muestreo configurada en el hardware.
    pub sample_rate: u32,
    /// Número de canales negociados.
    pub channels: u16,
    /// Contenedor de muestra aceptado por el dispositivo.
    pub container: ContainerFormat,
    /// `true` cuando las muestras llegan al DAC sin pérdida de precisión ni conversión desde float.
    pub bit_perfect: bool,
    /// `true` cuando el flujo opera en modo exclusivo / acceso directo al hardware.
    pub exclusive: bool,
    /// Modo de temporización WASAPI negociado (`Events` o `Polling`).
    pub timing_mode: WasapiTimingMode,
    /// `true` si el DAC expone control de volumen físico (`IAudioEndpointVolume`).
    pub hardware_volume_supported: bool,
    /// Tamaño del buffer del dispositivo en frames.
    pub buffer_frames: u32,
    /// Nombre legible del dispositivo seleccionado.
    pub device_name: String,
}

/// Genera la lista ordenada de contenedores candidatos a probar contra el hardware.
///
/// Cada elemento devuelve `(contenedor, bit_perfect)`:
/// 1. Primero, los contenedores capaces de transportar sin pérdida la profundidad
///    necesaria (`valid_bits >= need`), en orden creciente de tamaño. Si la fuente
///    es entera (`!is_float`), se marcan como `bit_perfect = true`.
/// 2. Después, los contenedores con menor precisión en orden descendente, con
///    `bit_perfect = false`, como respaldo exclusivo sin remuestreo.
pub fn candidate_containers(src_bits: u16, is_float: bool) -> Vec<(ContainerFormat, bool)> {
    const ALL: [ContainerFormat; 4] = [
        ContainerFormat::S16,
        ContainerFormat::S24Packed,
        ContainerFormat::S24In32,
        ContainerFormat::S32,
    ];

    let need = if is_float { 24 } else { src_bits };
    let mut out = Vec::with_capacity(ALL.len());

    for &c in &ALL {
        if c.valid_bits() >= need {
            out.push((c, !is_float));
        }
    }
    for &c in ALL.iter().rev() {
        if c.valid_bits() < need {
            out.push((c, false));
        }
    }

    out
}

/// Genera candidatos respetando las reglas de **DoP v1.1** (nunca trunca DoP a 16 bits).
pub fn candidate_containers_for_format(fmt: StreamFormat) -> Vec<(ContainerFormat, bool)> {
    if fmt.is_dop {
        vec![
            (ContainerFormat::S24Packed, true),
            (ContainerFormat::S24In32, true),
            (ContainerFormat::S32, true),
        ]
    } else {
        candidate_containers(fmt.bits_per_sample, fmt.is_float)
    }
}

/// Empaqueta muestras canónicas (`i32` justificadas a la izquierda) en bytes little-endian
/// según el contenedor negociado.
///
/// # Seguridad en tiempo real
/// No realiza asignaciones de memoria ni bloqueos.
///
/// # Panics
/// Entra en pánico si `dst.len() != src.len() * container.bytes()`.
pub fn pack_into(src: &[i32], dst: &mut [u8], container: ContainerFormat) {
    assert_eq!(
        dst.len(),
        src.len() * container.bytes(),
        "tamaño de buffer de salida incompatible con el contenedor"
    );

    match container {
        ContainerFormat::S16 => {
            let (chunks, _) = dst.as_chunks_mut::<2>();
            for (&sample, out) in src.iter().zip(chunks) {
                let s16 = (sample >> 16) as i16;
                *out = s16.to_le_bytes();
            }
        }
        ContainerFormat::S24Packed => {
            let (chunks, _) = dst.as_chunks_mut::<3>();
            for (&sample, out) in src.iter().zip(chunks) {
                let bytes = sample.to_le_bytes();
                *out = [bytes[1], bytes[2], bytes[3]];
            }
        }
        ContainerFormat::S24In32 => {
            let (chunks, _) = dst.as_chunks_mut::<4>();
            for (&sample, out) in src.iter().zip(chunks) {
                let masked = sample & !0xFF;
                *out = masked.to_le_bytes();
            }
        }
        ContainerFormat::S32 => {
            let (chunks, _) = dst.as_chunks_mut::<4>();
            for (&sample, out) in src.iter().zip(chunks) {
                *out = sample.to_le_bytes();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_for_16bit_int() {
        let got = candidate_containers(16, false);
        assert_eq!(
            got,
            vec![
                (ContainerFormat::S16, true),
                (ContainerFormat::S24Packed, true),
                (ContainerFormat::S24In32, true),
                (ContainerFormat::S32, true),
            ]
        );
    }

    #[test]
    fn candidates_for_24bit_int() {
        let got = candidate_containers(24, false);
        assert_eq!(
            got,
            vec![
                (ContainerFormat::S24Packed, true),
                (ContainerFormat::S24In32, true),
                (ContainerFormat::S32, true),
                (ContainerFormat::S16, false),
            ]
        );
    }

    #[test]
    fn candidates_for_32bit_int() {
        let got = candidate_containers(32, false);
        assert_eq!(
            got,
            vec![
                (ContainerFormat::S32, true),
                (ContainerFormat::S24In32, false),
                (ContainerFormat::S24Packed, false),
                (ContainerFormat::S16, false),
            ]
        );
    }

    #[test]
    fn candidates_for_float() {
        let got = candidate_containers(32, true);
        assert_eq!(
            got,
            vec![
                (ContainerFormat::S24Packed, false),
                (ContainerFormat::S24In32, false),
                (ContainerFormat::S32, false),
                (ContainerFormat::S16, false),
            ]
        );
    }

    #[test]
    fn dop_never_falls_back_to_16bit() {
        let fmt = StreamFormat {
            sample_rate: 176_400,
            channels: 2,
            bits_per_sample: 24,
            is_float: false,
            is_dop: true,
        };
        let got = candidate_containers_for_format(fmt);
        assert!(got.iter().all(|(c, bp)| c.valid_bits() >= 24 && *bp));
    }

    #[test]
    fn pack_s16_extracts_top_16_bits() {
        let src = [0x1234_5678_u32 as i32, i32::MIN, 0x7FFF_0000_i32];
        let mut dst = [0u8; 6];
        pack_into(&src, &mut dst, ContainerFormat::S16);
        assert_eq!(dst, [0x34, 0x12, 0x00, 0x80, 0xFF, 0x7F]);
    }

    #[test]
    fn pack_s24_packed_extracts_top_24_bits_le() {
        let src = [0x1234_5600_i32, -0x0001_0000_i32];
        let mut dst = [0u8; 6];
        pack_into(&src, &mut dst, ContainerFormat::S24Packed);
        assert_eq!(dst[0..3], [0x56, 0x34, 0x12]);
        assert_eq!(dst[3..6], [0x00, 0xFF, 0xFF]);
    }

    #[test]
    fn pack_s24_in_32_zeroes_lsb_without_shifting() {
        let src = [0x1234_56AB_i32];
        let mut dst = [0u8; 4];
        pack_into(&src, &mut dst, ContainerFormat::S24In32);
        assert_eq!(dst, [0x00, 0x56, 0x34, 0x12]);
    }

    #[test]
    fn pack_s32_preserves_all_bits() {
        let src = [0x1234_5678_i32, i32::MIN];
        let mut dst = [0u8; 8];
        pack_into(&src, &mut dst, ContainerFormat::S32);
        assert_eq!(dst[0..4], [0x78, 0x56, 0x34, 0x12]);
        assert_eq!(dst[4..8], [0x00, 0x00, 0x00, 0x80]);
    }
}
