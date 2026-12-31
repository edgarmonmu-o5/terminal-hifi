//! Decodificador completo para archivos Philips DSDIFF (`.dff`, especificación v1.5):
//! - **DoP v1.1 (DSD over PCM)**: empaquetado bit-perfect sobre nuestro bus `i32`
//!   con marcadores alternados `0x05`/`0xFA`. En `.dff`, los bytes ya vienen en orden
//!   **MSB-first** e intercalados por byte-cluster (`1` byte por canal), por lo que no
//!   requiere inversión de bits.
//! - **Fallback DSD → PCM**: decimación paso bajo fase lineal con ventana Kaiser
//!   implementada en **C++17** (`DsdFirDecimator`, `lsb_first = false`) para DSD64..DSD512.
//! - **Lectura acotada del chunk `'DSD '`**: jamás interpreta chunks posteriores
//!   (`'DIIN'`, `'ID3 '`, etc.) como audio DSD.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use crate::decoder::dsd::{DsdOutputMode, dop_pack, dop_rate, resolve_pcm_rate_for_dsd};
use crate::decoder::{CodecInfo, Decoder};
use crate::dsp::DsdFirDecimator;
use crate::error::{AudioError, Result};
use crate::format::StreamFormat;
use crate::signal_path::GaplessSupport;

/// Buffer de lectura secuencial de 512 KB para archivos DSD128/DSD256 grandes y ahorro de energía.
const DFF_READ_BUFFER_BYTES: usize = 512 * 1024;

/// Cabecera analizada de un contenedor Philips DSDIFF (`FRM8` / `DSD ` + `PROP`/`SND ` + `DSD `).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DffHeader {
    /// Número de canales (1..=8).
    pub channels: u32,
    /// Frecuencia de muestreo DSD en Hz (ej. 2_822_400 DSD64, 5_644_800 DSD128, 11_289_600 DSD256).
    pub dsd_rate: u32,
    /// Número total de muestras de 1 bit por canal.
    pub sample_count: u64,
    /// Desplazamiento exacto en bytes desde el inicio del archivo donde comienza el payload `'DSD '`.
    pub data_offset: u64,
    /// Longitud exacta del payload `'DSD '` en bytes.
    pub data_len: u64,
}

impl DffHeader {
    /// Analiza los chunks big-endian de un archivo Philips DSDIFF (`.dff`).
    pub fn parse<R: Read + Seek>(r: &mut R) -> Result<Self> {
        let mut form_hdr = [0u8; 16];
        r.read_exact(&mut form_hdr)?;
        if &form_hdr[0..4] != b"FRM8" {
            return Err(AudioError::Decode(
                "cabecera DFF inválida: falta chunk 'FRM8'".into(),
            ));
        }
        let form_data_size = read_u64_be(&form_hdr[4..12]);
        if &form_hdr[12..16] != b"DSD " {
            return Err(AudioError::Decode(
                "cabecera DFF inválida: el tipo de formulario FRM8 no es 'DSD '".into(),
            ));
        }
        let form_end = 12u64.saturating_add(form_data_size);

        let mut dsd_rate: Option<u32> = None;
        let mut channels: Option<u32> = None;
        let mut data_offset: Option<u64> = None;
        let mut data_len: Option<u64> = None;

        let mut pos = 16u64;
        while pos + 12 <= form_end {
            r.seek(SeekFrom::Start(pos))?;
            let mut ck_hdr = [0u8; 12];
            if r.read_exact(&mut ck_hdr).is_err() {
                break;
            }
            let ck_id = &ck_hdr[0..4];
            let ck_size = read_u64_be(&ck_hdr[4..12]);
            let payload_start = pos + 12;
            let payload_end = payload_start.saturating_add(ck_size);
            let padded_next = payload_end.saturating_add(ck_size & 1);

            match ck_id {
                b"PROP" if ck_size >= 4 => {
                    let mut prop_type = [0u8; 4];
                    r.read_exact(&mut prop_type)?;
                    if &prop_type == b"SND " {
                        let mut sub_pos = payload_start + 4;
                        while sub_pos + 12 <= payload_end {
                            r.seek(SeekFrom::Start(sub_pos))?;
                            let mut sub_hdr = [0u8; 12];
                            if r.read_exact(&mut sub_hdr).is_err() {
                                break;
                            }
                            let sub_id = &sub_hdr[0..4];
                            let sub_size = read_u64_be(&sub_hdr[4..12]);
                            let sub_payload = sub_pos + 12;
                            let sub_next = sub_payload
                                .saturating_add(sub_size)
                                .saturating_add(sub_size & 1);

                            match sub_id {
                                b"FS  " if sub_size >= 4 => {
                                    let mut b = [0u8; 4];
                                    r.read_exact(&mut b)?;
                                    dsd_rate = Some(read_u32_be(&b));
                                }
                                b"CHNL" if sub_size >= 2 => {
                                    let mut b = [0u8; 2];
                                    r.read_exact(&mut b)?;
                                    channels = Some(u32::from(read_u16_be(&b)));
                                }
                                b"CMPR" if sub_size >= 4 => {
                                    let mut cmpr = [0u8; 4];
                                    r.read_exact(&mut cmpr)?;
                                    if &cmpr != b"DSD " {
                                        let tag = String::from_utf8_lossy(&cmpr);
                                        return Err(AudioError::Decode(format!(
                                            "archivo .dff con compresión '{tag}' (ej. DST) no soportado directamente; usa DSDIFF sin comprimir o .dsf"
                                        )));
                                    }
                                }
                                _ => {}
                            }

                            if sub_next <= sub_pos {
                                break;
                            }
                            sub_pos = sub_next;
                        }
                    }
                }
                b"DSD " => {
                    data_offset = Some(payload_start);
                    data_len = Some(ck_size);
                }
                b"DST " => {
                    return Err(AudioError::Decode(
                        "archivo .dff comprimido con DST no soportado directamente; usa DSDIFF sin comprimir o .dsf"
                            .into(),
                    ));
                }
                _ => {}
            }

            // En cuanto tenemos PROP (FS + CHNL) y DSD, detenemos el escaneo (apertura instantánea).
            if dsd_rate.is_some() && channels.is_some() && data_offset.is_some() {
                break;
            }

            if padded_next <= pos {
                break;
            }
            pos = padded_next;
        }

        let dsd_rate = dsd_rate.ok_or_else(|| {
            AudioError::Decode("cabecera DFF inválida: falta sub-chunk 'FS  '".into())
        })?;
        let channels = channels.ok_or_else(|| {
            AudioError::Decode("cabecera DFF inválida: falta sub-chunk 'CHNL'".into())
        })?;
        let data_offset = data_offset.ok_or_else(|| {
            AudioError::Decode("cabecera DFF inválida: falta chunk de audio 'DSD '".into())
        })?;
        let data_len = data_len.unwrap_or(0);

        if channels == 0 || channels > 8 || dsd_rate == 0 || data_len < u64::from(channels) {
            return Err(AudioError::Decode(
                "parámetros de cabecera DFF fuera de rango".into(),
            ));
        }

        let total_clusters = data_len / u64::from(channels);
        let sample_count = total_clusters.saturating_mul(8);

        Ok(Self {
            channels,
            dsd_rate,
            sample_count,
            data_offset,
            data_len,
        })
    }

    /// Etiqueta estándar DSD según frecuencia nativa (`DSD64`, `DSD128`, `DSD256`, `DSD512`).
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

/// Decodificador completo de archivos Philips DSDIFF (`.dff`) con soporte DoP v1.1 y DSD→PCM (C++17).
pub struct DffDecoder {
    reader: BufReader<File>,
    header: DffHeader,
    mode: DsdOutputMode,
    effective_pcm_rate: u32,
    decimator: Option<DsdFirDecimator>,
    cluster_batch: usize,
    interleaved_buf: Vec<u8>,
    total_clusters: u64,
    clusters_read: u64,
    dop_toggle: bool,
}

impl DffDecoder {
    /// Abre un archivo `.dff` desde disco en modo `DoP` o `Pcm`.
    pub fn open(path: &Path, mode: DsdOutputMode) -> Result<Self> {
        let file = File::open(path)?;
        let mut reader = BufReader::with_capacity(DFF_READ_BUFFER_BYTES, file);
        let header = DffHeader::parse(&mut reader)?;
        reader.seek(SeekFrom::Start(header.data_offset))?;

        let (effective_pcm_rate, decimator) = match mode {
            DsdOutputMode::DoP => (dop_rate(header.dsd_rate), None),
            DsdOutputMode::Pcm { target_rate } => {
                let pcm_rate = resolve_pcm_rate_for_dsd(header.dsd_rate, target_rate);
                // En Philips DSDIFF los bytes son siempre MSB-first (`lsb_first = false`).
                let dec = DsdFirDecimator::new_with_bit_order(
                    header.dsd_rate,
                    pcm_rate,
                    header.channels as u16,
                    false,
                )?;
                (pcm_rate, Some(dec))
            }
        };

        let ch_count = header.channels as usize;
        // Lote adaptativo (~45 ms por lectura): 16 KB/ch DSD64, 32 KB/ch DSD128, 64 KB/ch DSD256.
        let cluster_batch = ((header.dsd_rate as usize) / (8 * 22))
            .next_power_of_two()
            .clamp(16_384, 131_072);
        let batch_bytes = cluster_batch * ch_count;
        let total_clusters = header.data_len / u64::from(header.channels);

        Ok(Self {
            reader,
            header,
            mode,
            effective_pcm_rate,
            decimator,
            cluster_batch,
            interleaved_buf: vec![0u8; batch_bytes],
            total_clusters,
            clusters_read: 0,
            dop_toggle: false,
        })
    }

    /// Devuelve la cabecera DFF analizada.
    pub fn header(&self) -> &DffHeader {
        &self.header
    }

    /// Devuelve el modo de salida configurado.
    pub fn mode(&self) -> DsdOutputMode {
        self.mode
    }
}

impl Decoder for DffDecoder {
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
            container_name: "DFF".into(),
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
        if self.clusters_read >= self.total_clusters {
            return Ok(0);
        }

        let ch_count = self.header.channels as usize;
        let remaining_clusters = self.total_clusters - self.clusters_read;
        let to_read_clusters = remaining_clusters.min(self.cluster_batch as u64) as usize;
        let target_bytes = to_read_clusters * ch_count;

        let mut total_read = 0usize;
        while total_read < target_bytes {
            let n = self
                .reader
                .read(&mut self.interleaved_buf[total_read..target_bytes])?;
            if n == 0 {
                break;
            }
            total_read += n;
        }

        let valid_clusters = total_read / ch_count;
        if valid_clusters == 0 {
            self.clusters_read = self.total_clusters;
            return Ok(0);
        }
        self.clusters_read = self.clusters_read.saturating_add(valid_clusters as u64);

        match self.mode {
            DsdOutputMode::DoP => {
                let frames = valid_clusters / 2;
                out.resize(frames * ch_count, 0);
                if ch_count == 2 {
                    let (src_quads, _) = self.interleaved_buf[..frames * 4].as_chunks::<4>();
                    let (dst_pairs, _) = out.as_chunks_mut::<2>();
                    let mut toggle = self.dop_toggle;
                    for (q, dst) in src_quads.iter().zip(dst_pairs.iter_mut()) {
                        dst[0] = dop_pack(toggle, q[0], q[2]);
                        dst[1] = dop_pack(toggle, q[1], q[3]);
                        toggle = !toggle;
                    }
                    self.dop_toggle = toggle;
                } else {
                    for f in 0..frames {
                        let base0 = (f * 2) * ch_count;
                        let base1 = base0 + ch_count;
                        let toggle = self.dop_toggle;
                        self.dop_toggle = !self.dop_toggle;
                        let out_base = f * ch_count;
                        for ch in 0..ch_count {
                            let msb = self.interleaved_buf[base0 + ch];
                            let lsb = self.interleaved_buf[base1 + ch];
                            out[out_base + ch] = dop_pack(toggle, msb, lsb);
                        }
                    }
                }
                Ok(frames)
            }
            DsdOutputMode::Pcm { .. } => {
                let dec = self.decimator.as_mut().ok_or_else(|| {
                    AudioError::Decode("decimador FIR DSD→PCM no inicializado".into())
                })?;
                let frames = dec.process_interleaved_clusters(
                    &self.interleaved_buf[..valid_clusters * ch_count],
                    valid_clusters,
                    out,
                );
                Ok(frames)
            }
        }
    }

    fn seek(&mut self, seconds: f64) -> Result<f64> {
        let clamped = seconds.max(0.0);
        let target_cluster =
            ((clamped * f64::from(self.header.dsd_rate) / 8.0).round() as u64).min(self.total_clusters);

        // Alinear a múltiplo de 64 clusters (512 bits DSD) para mantener fase DoP y FIR exacta.
        let aligned_cluster = (target_cluster / 64) * 64;
        let byte_offset = self
            .header
            .data_offset
            .saturating_add(aligned_cluster.saturating_mul(u64::from(self.header.channels)));

        self.reader.seek(SeekFrom::Start(byte_offset))?;
        self.clusters_read = aligned_cluster;
        self.dop_toggle = false;
        if let Some(dec) = self.decimator.as_mut() {
            dec.reset();
        }

        Ok((aligned_cluster * 8) as f64 / f64::from(self.header.dsd_rate))
    }
}

#[inline]
fn read_u16_be(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}

#[inline]
fn read_u32_be(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

#[inline]
fn read_u64_be(bytes: &[u8]) -> u64 {
    u64::from_be_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ])
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn build_synthetic_dff(dsd_rate: u32, channels: u16, cmpr: &[u8; 4], dsd_len: u64) -> Vec<u8> {
        let mut prop = Vec::new();
        prop.extend_from_slice(b"SND ");

        // FS
        prop.extend_from_slice(b"FS  ");
        prop.extend_from_slice(&4u64.to_be_bytes());
        prop.extend_from_slice(&dsd_rate.to_be_bytes());

        // CHNL
        let chnl_size = 2 + u64::from(channels) * 4;
        prop.extend_from_slice(b"CHNL");
        prop.extend_from_slice(&chnl_size.to_be_bytes());
        prop.extend_from_slice(&channels.to_be_bytes());
        for _ in 0..channels {
            prop.extend_from_slice(b"SLFT");
        }

        // CMPR
        prop.extend_from_slice(b"CMPR");
        prop.extend_from_slice(&4u64.to_be_bytes());
        prop.extend_from_slice(cmpr);

        let mut body = Vec::new();
        // FVER
        body.extend_from_slice(b"FVER");
        body.extend_from_slice(&4u64.to_be_bytes());
        body.extend_from_slice(&0x0105_0000u32.to_be_bytes());

        // PROP
        body.extend_from_slice(b"PROP");
        body.extend_from_slice(&(prop.len() as u64).to_be_bytes());
        body.extend_from_slice(&prop);
        if prop.len() % 2 == 1 {
            body.push(0);
        }

        // DSD
        body.extend_from_slice(b"DSD ");
        body.extend_from_slice(&dsd_len.to_be_bytes());
        body.resize(body.len() + dsd_len as usize, 0x69);

        let mut full = Vec::with_capacity(16 + body.len());
        full.extend_from_slice(b"FRM8");
        full.extend_from_slice(&((4 + body.len()) as u64).to_be_bytes());
        full.extend_from_slice(b"DSD ");
        full.extend_from_slice(&body);
        full
    }

    #[test]
    fn parse_synthetic_dff_header_and_reject_dst() {
        let valid = build_synthetic_dff(2_822_400, 2, b"DSD ", 8192);
        let hdr = DffHeader::parse(&mut Cursor::new(valid)).expect("cabecera DFF válida");
        assert_eq!(hdr.channels, 2);
        assert_eq!(hdr.dsd_rate, 2_822_400);
        assert_eq!(hdr.data_len, 8192);
        assert_eq!(hdr.sample_count, 4096 * 8);
        assert_eq!(hdr.dsd_label(), "DSD64");

        let dst = build_synthetic_dff(2_822_400, 2, b"DST ", 8192);
        assert!(
            DffHeader::parse(&mut Cursor::new(dst)).is_err(),
            "DST comprimido debe rechazarse con error descriptivo"
        );
    }
}
