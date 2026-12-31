//! Decodificador completo para archivos Sony DSD Stream File (`.dsf`):
//! - **DoP v1.1 (DSD over PCM)**: empaquetado bit-perfect sobre nuestro bus `i32`
//!   con marcadores alternados `0x05`/`0xFA` e inversión automática de orden de bits
//!   cuando el archivo usa `bits_per_sample == 1` (LSB-first).
//! - **Fallback DSD → PCM**: decimación paso bajo fase lineal de 512 taps con ventana Kaiser
//!   implementada en **C++17** (`DsdFirDecimator`).

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use crate::decoder::{CodecInfo, Decoder};
use crate::dsp::DsdFirDecimator;
use crate::error::{AudioError, Result};
use crate::format::StreamFormat;
use crate::signal_path::GaplessSupport;

/// Modo de salida para flujos DSD (`.dsf`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DsdOutputMode {
    /// Empaquetado DSD over PCM (DoP v1.1) sobre 24 bits sin alteración del bitstream.
    DoP,
    /// Conversión DSD → PCM mediante el filtro FIR decimador en C++17.
    Pcm {
        /// Frecuencia PCM destino en Hz (ej. 88200 o 176400).
        target_rate: u32,
    },
}

/// Preferencia de alto nivel para la reproducción de archivos `.dsf`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DsdPreference {
    /// Intenta DoP bit-perfect primero; si el DAC lo rechaza, cae automáticamente a DSD→PCM (C++ FIR).
    #[default]
    AutoDoPWithPcmFallback,
    /// Exige DoP v1.1 estricto (falla si el DAC no admite la portadora 24-bit).
    DoPOnly,
    /// Decima siempre DSD a PCM mediante el filtro FIR C++.
    PcmOnly { target_rate: u32 },
}

/// Cabecera analizada de un contenedor Sony DSF (`DSD ` + `fmt ` + `data`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DsfHeader {
    /// Número de canales (1..=6).
    pub channels: u32,
    /// Frecuencia de muestreo DSD en Hz (ej. 2_822_400 para DSD64, 5_644_800 para DSD128).
    pub dsd_rate: u32,
    /// Bits por muestra según cabecera (`1` = LSB-first, `8` = MSB-first).
    pub bits_per_sample: u32,
    /// Número total de muestras de 1 bit por canal.
    pub sample_count: u64,
    /// Tamaño del bloque intercalado por canal en bytes (normalmente 4096).
    pub block_size_per_channel: u32,
    /// Desplazamiento en bytes desde el inicio del archivo donde comienzan los datos DSD.
    pub data_offset: u64,
    /// Longitud de los datos DSD útiles en bytes.
    pub data_len: u64,
}

impl DsfHeader {
    /// Lee y valida los chunks `DSD `, `fmt ` y la cabecera `data` en formato little-endian.
    pub fn parse<R: Read>(r: &mut R) -> Result<Self> {
        let mut dsd_chunk = [0u8; 28];
        r.read_exact(&mut dsd_chunk)?;
        if &dsd_chunk[0..4] != b"DSD " {
            return Err(AudioError::Decode(
                "cabecera DSF inválida: falta chunk 'DSD '".into(),
            ));
        }
        let dsd_size = read_u64_le(&dsd_chunk[4..12]);
        if dsd_size != 28 {
            return Err(AudioError::Decode(format!(
                "tamaño inesperado de chunk 'DSD ': {dsd_size}"
            )));
        }

        let mut fmt_chunk = [0u8; 52];
        r.read_exact(&mut fmt_chunk)?;
        if &fmt_chunk[0..4] != b"fmt " {
            return Err(AudioError::Decode(
                "cabecera DSF inválida: falta chunk 'fmt '".into(),
            ));
        }
        let fmt_size = read_u64_le(&fmt_chunk[4..12]);
        if fmt_size != 52 {
            return Err(AudioError::Decode(format!(
                "tamaño inesperado de chunk 'fmt ': {fmt_size}"
            )));
        }
        let channels = read_u32_le(&fmt_chunk[24..28]);
        let dsd_rate = read_u32_le(&fmt_chunk[28..32]);
        let bits_per_sample = read_u32_le(&fmt_chunk[32..36]);
        let sample_count = read_u64_le(&fmt_chunk[36..44]);
        let block_size_per_channel = read_u32_le(&fmt_chunk[44..48]);

        if channels == 0 || channels > 8 || dsd_rate == 0 || block_size_per_channel == 0 {
            return Err(AudioError::Decode(
                "parámetros de cabecera DSF fuera de rango".into(),
            ));
        }

        let mut data_hdr = [0u8; 12];
        r.read_exact(&mut data_hdr)?;
        if &data_hdr[0..4] != b"data" {
            return Err(AudioError::Decode(
                "cabecera DSF inválida: falta chunk 'data'".into(),
            ));
        }
        let data_chunk_size = read_u64_le(&data_hdr[4..12]);
        if data_chunk_size < 12 {
            return Err(AudioError::Decode("tamaño de chunk 'data' inválido".into()));
        }

        Ok(Self {
            channels,
            dsd_rate,
            bits_per_sample,
            sample_count,
            block_size_per_channel,
            data_offset: 28 + 52 + 12,
            data_len: data_chunk_size - 12,
        })
    }

    /// Etiqueta estándar DSD según frecuencia nativa (`DSD64`, `DSD128`, `DSD256`, etc.).
    pub fn dsd_label(&self) -> String {
        match self.dsd_rate {
            2_822_400 => "DSD64".into(),
            5_644_800 => "DSD128".into(),
            11_289_600 => "DSD256".into(),
            22_579_200 => "DSD512".into(),
            other => format!("DSD ({other} Hz)"),
        }
    }
}

/// Calcula la frecuencia de muestreo PCM portadora para DoP (`dsd_rate / 16`).
pub const fn dop_rate(dsd_rate: u32) -> u32 {
    dsd_rate / 16
}

/// Empaqueta dos bytes DSD MSB-first (`msb` primero en el tiempo, `lsb` después) en una
/// muestra canónica `i32` justificada a la izquierda con marcador DoP (`0x05` / `0xFA`).
pub const fn dop_pack(toggle: bool, msb: u8, lsb: u8) -> i32 {
    let marker: u32 = if toggle { 0xFA } else { 0x05 };
    ((marker << 24) | ((msb as u32) << 16) | ((lsb as u32) << 8)) as i32
}

/// Tabla de inversión de bits en tiempo de compilación para empaquetado DoP sin saltos ni bucles.
const BIT_REVERSE_TABLE: [u8; 256] = {
    let mut table = [0u8; 256];
    let mut i = 0usize;
    while i < 256 {
        table[i] = (i as u8).reverse_bits();
        i += 1;
    }
    table
};

/// Buffer de lectura secuencial de 512 KB para archivos DSD grandes y ahorro de energía.
const DSF_READ_BUFFER_BYTES: usize = 512 * 1024;

/// Indica si el decimador FIR C++ soporta decimar `dsd_rate` directamente a `pcm_rate` sin remuestreo.
pub const fn can_decimate_dsd_to_pcm(dsd_rate: u32, pcm_rate: u32) -> bool {
    if pcm_rate == 0 || !dsd_rate.is_multiple_of(pcm_rate) {
        return false;
    }
    matches!(dsd_rate / pcm_rate, 16 | 32 | 64 | 128 | 256 | 512)
}

/// Selecciona una frecuencia PCM válida (factor 16x..512x) para decimar `dsd_rate`.
pub fn resolve_pcm_rate_for_dsd(dsd_rate: u32, requested: u32) -> u32 {
    if can_decimate_dsd_to_pcm(dsd_rate, requested) {
        return requested;
    }
    for &candidate in &[88_200, 96_000, 176_400, 44_100, 48_000] {
        if can_decimate_dsd_to_pcm(dsd_rate, candidate) {
            return candidate;
        }
    }
    (dsd_rate / 32).max(44_100)
}

/// Decodificador completo de archivos `.dsf` con soporte para DoP y conversión DSD→PCM (C++17).
pub struct DsfDecoder {
    reader: Option<BufReader<File>>,
    header: DsfHeader,
    mode: DsdOutputMode,
    effective_pcm_rate: u32,
    decimator: Option<DsdFirDecimator>,
    block_buf: Vec<u8>,
    dsd_samples_read: u64,
    dop_toggle: bool,
}

impl DsfDecoder {
    /// Abre un archivo `.dsf` desde disco en modo `DoP` o `Pcm`.
    pub fn open(path: &Path, mode: DsdOutputMode) -> Result<Self> {
        let file = File::open(path)?;
        let mut reader = BufReader::with_capacity(DSF_READ_BUFFER_BYTES, file);
        let header = DsfHeader::parse(&mut reader)?;
        reader.seek(SeekFrom::Start(header.data_offset))?;

        let (effective_pcm_rate, decimator) = match mode {
            DsdOutputMode::DoP => (dop_rate(header.dsd_rate), None),
            DsdOutputMode::Pcm { target_rate } => {
                let pcm_rate = resolve_pcm_rate_for_dsd(header.dsd_rate, target_rate);
                let lsb_first = header.bits_per_sample == 1;
                let dec = DsdFirDecimator::new_with_bit_order(
                    header.dsd_rate,
                    pcm_rate,
                    header.channels as u16,
                    lsb_first,
                )?;
                (pcm_rate, Some(dec))
            }
        };

        let group_bytes = (header.channels as usize) * (header.block_size_per_channel as usize);
        Ok(Self {
            reader: Some(reader),
            header,
            mode,
            effective_pcm_rate,
            decimator,
            block_buf: vec![0u8; group_bytes],
            dsd_samples_read: 0,
            dop_toggle: false,
        })
    }

    /// Crea una instancia solo con cabecera (útil para inspecciones unitarias sin archivo abierto).
    pub fn new(header: DsfHeader, mode: DsdOutputMode) -> Self {
        let effective_pcm_rate = match mode {
            DsdOutputMode::DoP => dop_rate(header.dsd_rate),
            DsdOutputMode::Pcm { target_rate } => {
                resolve_pcm_rate_for_dsd(header.dsd_rate, target_rate)
            }
        };
        Self {
            reader: None,
            header,
            mode,
            effective_pcm_rate,
            decimator: None,
            block_buf: Vec::new(),
            dsd_samples_read: 0,
            dop_toggle: false,
        }
    }

    /// Devuelve la cabecera DSF analizada.
    pub fn header(&self) -> &DsfHeader {
        &self.header
    }

    /// Devuelve el modo de salida configurado.
    pub fn mode(&self) -> DsdOutputMode {
        self.mode
    }
}

impl Decoder for DsfDecoder {
    fn format(&self) -> StreamFormat {
        StreamFormat {
            sample_rate: self.effective_pcm_rate,
            channels: self.header.channels as u16,
            bits_per_sample: 24,
            is_float: false,
            is_dop: matches!(self.mode, DsdOutputMode::DoP),
        }
    }

    fn codec_info(&self) -> CodecInfo {
        CodecInfo {
            codec_name: self.header.dsd_label(),
            container_name: "DSF".into(),
            gapless_support: GaplessSupport::TrueGapless,
            is_dop: matches!(self.mode, DsdOutputMode::DoP),
            dsd_native_rate: Some(self.header.dsd_rate),
            dsd_to_pcm_active: matches!(self.mode, DsdOutputMode::Pcm { .. }),
        }
    }

    fn total_frames(&self) -> Option<u64> {
        let factor = u64::from(self.header.dsd_rate / self.effective_pcm_rate.max(1)).max(1);
        Some(self.header.sample_count / factor)
    }

    fn read(&mut self, out: &mut Vec<i32>) -> Result<usize> {
        out.clear();
        if self.dsd_samples_read >= self.header.sample_count {
            return Ok(0);
        }

        let Some(reader) = self.reader.as_mut() else {
            return Err(AudioError::Unsupported(
                "DsfDecoder creado sin archivo subyacente",
            ));
        };

        let ch_count = self.header.channels as usize;
        let blk_size = self.header.block_size_per_channel as usize;
        let group_bytes = ch_count * blk_size;

        // Leer un grupo de bloques completo (o parcial si el archivo termina antes).
        let mut total_read = 0usize;
        while total_read < group_bytes {
            let n = reader.read(&mut self.block_buf[total_read..group_bytes])?;
            if n == 0 {
                break;
            }
            total_read += n;
        }
        if total_read == 0 {
            self.dsd_samples_read = self.header.sample_count;
            return Ok(0);
        }
        if total_read < group_bytes {
            // Rellenar cualquier resto incompleto con silencio DSD (media DC cero).
            let silence = if self.header.bits_per_sample == 1 {
                0x96
            } else {
                0x69
            };
            self.block_buf[total_read..group_bytes].fill(silence);
        }

        // Calcular bytes válidos por canal dentro de este grupo según `sample_count`.
        let remaining_samples = self.header.sample_count - self.dsd_samples_read;
        let max_group_samples = (blk_size as u64) * 8;
        let group_samples = remaining_samples.min(max_group_samples);
        let valid_bytes = (group_samples / 8) as usize;
        self.dsd_samples_read = self.dsd_samples_read.saturating_add(group_samples);

        if valid_bytes == 0 {
            return Ok(0);
        }

        match self.mode {
            DsdOutputMode::DoP => {
                let frames = valid_bytes / 2;
                out.reserve(frames * ch_count);
                let lsb_first = self.header.bits_per_sample == 1;
                for f in 0..frames {
                    let b_idx = f * 2;
                    let toggle = self.dop_toggle;
                    self.dop_toggle = !self.dop_toggle;
                    for ch in 0..ch_count {
                        let base = ch * blk_size + b_idx;
                        let (msb, lsb) = if lsb_first {
                            (
                                BIT_REVERSE_TABLE[self.block_buf[base] as usize],
                                BIT_REVERSE_TABLE[self.block_buf[base + 1] as usize],
                            )
                        } else {
                            (self.block_buf[base], self.block_buf[base + 1])
                        };
                        out.push(dop_pack(toggle, msb, lsb));
                    }
                }
                Ok(frames)
            }
            DsdOutputMode::Pcm { .. } => {
                // La inversión de bits `lsb_first` ya está incorporada en la LUT del decimador C++.
                let dec = self.decimator.as_mut().ok_or_else(|| {
                    AudioError::Decode("decimador FIR DSD→PCM no inicializado".into())
                })?;
                let frames =
                    dec.process_planar_blocks(&self.block_buf, blk_size, valid_bytes, out);
                Ok(frames)
            }
        }
    }

    fn seek(&mut self, seconds: f64) -> Result<f64> {
        let Some(reader) = self.reader.as_mut() else {
            return Err(AudioError::Unsupported(
                "DsfDecoder creado sin archivo subyacente",
            ));
        };

        let clamped = seconds.max(0.0);
        let target_dsd_sample = ((clamped * f64::from(self.header.dsd_rate)).round() as u64)
            .min(self.header.sample_count);

        let samples_per_group = u64::from(self.header.block_size_per_channel) * 8;
        let group_idx = target_dsd_sample / samples_per_group;
        let group_bytes =
            u64::from(self.header.channels) * u64::from(self.header.block_size_per_channel);
        let byte_offset = self
            .header
            .data_offset
            .saturating_add(group_idx.saturating_mul(group_bytes));

        reader.seek(SeekFrom::Start(byte_offset))?;
        self.dsd_samples_read = (group_idx * samples_per_group).min(self.header.sample_count);
        self.dop_toggle = false;
        if let Some(dec) = self.decimator.as_mut() {
            dec.reset();
        }

        Ok(self.dsd_samples_read as f64 / f64::from(self.header.dsd_rate))
    }
}

#[inline]
fn read_u32_le(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

#[inline]
fn read_u64_le(bytes: &[u8]) -> u64 {
    u64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ])
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn build_synthetic_dsf_header(dsd_rate: u32, channels: u32, data_len: u64) -> Vec<u8> {
        let mut buf = Vec::with_capacity(92);
        buf.extend_from_slice(b"DSD ");
        buf.extend_from_slice(&28u64.to_le_bytes());
        buf.extend_from_slice(&(92u64 + data_len).to_le_bytes());
        buf.extend_from_slice(&0u64.to_le_bytes());
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&52u64.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&2u32.to_le_bytes());
        buf.extend_from_slice(&channels.to_le_bytes());
        buf.extend_from_slice(&dsd_rate.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&2_822_400u64.to_le_bytes());
        buf.extend_from_slice(&4096u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&(12u64 + data_len).to_le_bytes());
        buf
    }

    #[test]
    fn parse_synthetic_dsf_header() {
        let raw = build_synthetic_dsf_header(2_822_400, 2, 8192);
        let hdr = DsfHeader::parse(&mut Cursor::new(raw)).expect("cabecera DSF válida");
        assert_eq!(hdr.channels, 2);
        assert_eq!(hdr.dsd_rate, 2_822_400);
        assert_eq!(hdr.bits_per_sample, 1);
        assert_eq!(hdr.sample_count, 2_822_400);
        assert_eq!(hdr.block_size_per_channel, 4096);
        assert_eq!(hdr.data_offset, 92);
        assert_eq!(hdr.data_len, 8192);

        let dec = DsfDecoder::new(hdr, DsdOutputMode::DoP);
        let fmt = dec.format();
        assert_eq!(fmt.sample_rate, 176_400);
        assert_eq!(fmt.channels, 2);
        assert_eq!(fmt.bits_per_sample, 24);
        assert!(!fmt.is_float);
        assert!(fmt.is_dop);
    }

    #[test]
    fn dop_rates_match_dsd64_and_dsd128() {
        assert_eq!(dop_rate(2_822_400), 176_400);
        assert_eq!(dop_rate(5_644_800), 352_800);
    }

    #[test]
    fn dop_pack_alternates_markers_correctly() {
        let s0 = dop_pack(false, 0xAA, 0x55);
        let s1 = dop_pack(true, 0x12, 0x34);
        assert_eq!(s0 as u32, 0x05AA_5500);
        assert_eq!(s1 as u32, 0xFA12_3400);
    }
}
