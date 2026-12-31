//! Análisis de sonoridad **ReplayGain 2.0 (EBU R128)**, cálculo de ganancia y
//! protección anti-clipping por True Peak con bypass estricto en modo Bit-Perfect.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use ebur128::{EbuR128, Mode};

use crate::decoder::{DsdOutputMode, open_decoder_with_dsd_mode};
use crate::error::{AudioError, Result};

/// Nivel de referencia ReplayGain 2.0 según la especificación EBU R128 (-18.0 LUFS).
pub const REPLAYGAIN_REFERENCE_LUFS: f64 = -18.0;

const I32_FULL_SCALE: f32 = 2_147_483_648.0;

/// Modo de aplicación de ReplayGain 2.0.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ReplayGainMode {
    /// Desactivado (ganancia unitaria).
    #[default]
    Off,
    /// Normalización independiente por pista.
    Track,
    /// Normalización preservando la dinámica relativa del álbum.
    Album,
}

impl ReplayGainMode {
    /// Cicla al siguiente modo (`Off -> Track -> Album -> Off`).
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Track,
            Self::Track => Self::Album,
            Self::Album => Self::Off,
        }
    }

    /// Etiqueta corta legible para la interfaz de terminal.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Track => "Pista",
            Self::Album => "Álbum",
        }
    }
}

/// Etiquetas ReplayGain leídas de los metadatos del archivo o calculadas con EBU R128.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ReplayGainTags {
    /// Ganancia por pista en dB.
    pub track_gain_db: Option<f32>,
    /// Pico normalizado por pista (1.0 = 0 dBFS).
    pub track_peak: Option<f32>,
    /// Ganancia de álbum en dB.
    pub album_gain_db: Option<f32>,
    /// Pico normalizado del álbum.
    pub album_peak: Option<f32>,
}

/// Resultado del análisis EBU R128 de una pista individual.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrackLoudness {
    /// Sonoridad integrada en LUFS.
    pub loudness_lufs: f64,
    /// Ganancia ReplayGain 2.0 resultante en dB.
    pub track_gain_db: f32,
    /// True Peak máximo entre todos los canales (escala lineal).
    pub track_peak: f32,
}

/// Resultado del análisis EBU R128 de un álbum completo.
#[derive(Clone, Debug, PartialEq)]
pub struct AlbumLoudness {
    /// Sonoridad integrada global del álbum en LUFS.
    pub album_loudness_lufs: f64,
    /// Ganancia de álbum resultante en dB.
    pub album_gain_db: f32,
    /// True Peak máximo del álbum completo.
    pub album_peak: f32,
    /// Resultados individuales por pista.
    pub tracks: Vec<TrackLoudness>,
}

/// Ajusta el preamplificador al rango `[-15.0, +15.0] dB` en pasos exactos de `0.5 dB`.
pub fn snap_preamp_db(preamp_db: f32) -> f32 {
    (preamp_db.clamp(-15.0, 15.0) * 2.0).round() / 2.0
}

/// Calcula la ganancia lineal en 64 bits y los dB efectivos de ReplayGain 2.0.
///
/// En modo **Bit-Perfect** o cuando `mode == ReplayGainMode::Off`, devuelve
/// estrictamente `(1.0, 0.0)` sin alterar ningún bit.
pub fn compute_effective_gain(
    mode: ReplayGainMode,
    preamp_db: f32,
    prevent_clipping: bool,
    tags: &ReplayGainTags,
    bit_perfect: bool,
) -> (f64, f32) {
    if bit_perfect || mode == ReplayGainMode::Off {
        return (1.0, 0.0);
    }

    let (raw_gain_db, raw_peak) = match mode {
        ReplayGainMode::Off => return (1.0, 0.0),
        ReplayGainMode::Track => (tags.track_gain_db, tags.track_peak),
        ReplayGainMode::Album => (
            tags.album_gain_db.or(tags.track_gain_db),
            tags.album_peak.or(tags.track_peak),
        ),
    };

    let Some(tag_gain_db) = raw_gain_db else {
        return (1.0, 0.0);
    };

    let target_db = f64::from(tag_gain_db) + f64::from(snap_preamp_db(preamp_db));
    let mut linear = 10.0_f64.powf(target_db / 20.0);

    if prevent_clipping
        && let Some(peak) = raw_peak
        && peak > 0.0
        && linear * f64::from(peak) > 1.0
    {
        linear = 1.0 / f64::from(peak);
    }

    let applied_db = if linear > 0.0 {
        (20.0 * linear.log10()) as f32
    } else {
        -96.0
    };

    (linear, applied_db)
}

fn analyze_source_state_cancellable(
    path: &Path,
    cancel: &AtomicBool,
    progress_pct: Option<&AtomicU8>,
) -> Result<Option<(EbuR128, TrackLoudness)>> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    if let Some(p) = progress_pct {
        p.store(0, Ordering::Relaxed);
    }

    // Para `.dsf`, analizar siempre la señal PCM decimada (88.2 kHz FIR C++) y nunca las tramas DoP.
    let mut decoder = open_decoder_with_dsd_mode(
        path,
        DsdOutputMode::Pcm {
            target_rate: 88_200,
        },
    )?;
    let fmt = decoder.format();
    let total_frames = decoder.total_frames();
    let channels = u32::from(fmt.channels);

    let mut state = EbuR128::new(channels, fmt.sample_rate, Mode::I | Mode::TRUE_PEAK)
        .map_err(|e| AudioError::Decode(format!("error inicializando EBU R128: {e}")))?;

    let mut buf_i32 = Vec::with_capacity(8192);
    let mut buf_f32 = Vec::with_capacity(8192);
    let mut frames_done: u64 = 0;
    let inv_scale = 1.0_f32 / I32_FULL_SCALE;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let frames = decoder.read(&mut buf_i32)?;
        if frames == 0 {
            break;
        }
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }

        buf_f32.clear();
        buf_f32.extend(buf_i32.iter().map(|&s| (s as f32) * inv_scale));
        state
            .add_frames_f32(&buf_f32)
            .map_err(|e| AudioError::Decode(format!("error acumulando frames EBU R128: {e}")))?;

        frames_done = frames_done.saturating_add(frames as u64);
        if let (Some(p), Some(total)) = (progress_pct, total_frames)
            && total > 0
        {
            let pct = (frames_done.saturating_mul(100) / total).min(99) as u8;
            p.store(pct, Ordering::Relaxed);
        }
    }

    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }

    let loudness = state
        .loudness_global()
        .map_err(|e| AudioError::Decode(format!("error calculando sonoridad EBU R128: {e}")))?;

    let mut max_peak = 0.0_f64;
    for ch in 0..channels {
        let peak = state
            .true_peak(ch)
            .map_err(|e| AudioError::Decode(format!("error leyendo true peak EBU R128: {e}")))?;
        if peak > max_peak {
            max_peak = peak;
        }
    }

    let track_gain_db = if loudness.is_finite() {
        (REPLAYGAIN_REFERENCE_LUFS - loudness) as f32
    } else {
        0.0
    };

    let track = TrackLoudness {
        loudness_lufs: loudness,
        track_gain_db,
        track_peak: max_peak as f32,
    };

    if let Some(p) = progress_pct {
        p.store(100, Ordering::Relaxed);
    }

    Ok(Some((state, track)))
}

fn analyze_source_state(path: &Path) -> Result<(EbuR128, TrackLoudness)> {
    let cancel = AtomicBool::new(false);
    analyze_source_state_cancellable(path, &cancel, None)?
        .ok_or_else(|| AudioError::Decode("análisis EBU R128 cancelado inesperadamente".into()))
}

/// Analiza de forma no destructiva la sonoridad EBU R128 y True Peak de una pista.
pub fn analyze_track_replaygain(path: &Path) -> Result<TrackLoudness> {
    let (_, track) = analyze_source_state(path)?;
    Ok(track)
}

/// Analiza en segundo plano la sonoridad EBU R128 y True Peak de una pista con soporte
/// de cancelación atómica inmediata y porcentaje de avance opcional (`0..=100`).
///
/// Devuelve `Ok(None)` si `cancel` se activa antes de concluir el análisis.
pub fn analyze_track_replaygain_cancellable(
    path: &Path,
    cancel: &AtomicBool,
    progress_pct: Option<&AtomicU8>,
) -> Result<Option<TrackLoudness>> {
    Ok(analyze_source_state_cancellable(path, cancel, progress_pct)?.map(|(_, track)| track))
}

/// Analiza un álbum completo calculando la sonoridad integrada conjunta EBU R128.
pub fn analyze_album_replaygain<P: AsRef<Path>>(paths: &[P]) -> Result<AlbumLoudness> {
    if paths.is_empty() {
        return Err(AudioError::Decode(
            "no se puede analizar un álbum vacío".into(),
        ));
    }

    let mut states = Vec::with_capacity(paths.len());
    let mut tracks = Vec::with_capacity(paths.len());
    let mut album_peak = 0.0_f32;

    for path in paths {
        let (state, track) = analyze_source_state(path.as_ref())?;
        if track.track_peak > album_peak {
            album_peak = track.track_peak;
        }
        states.push(state);
        tracks.push(track);
    }

    let album_loudness_lufs = EbuR128::loudness_global_multiple(states.iter())
        .map_err(|e| AudioError::Decode(format!("error en sonoridad de álbum EBU R128: {e}")))?;

    let album_gain_db = if album_loudness_lufs.is_finite() {
        (REPLAYGAIN_REFERENCE_LUFS - album_loudness_lufs) as f32
    } else {
        0.0
    };

    Ok(AlbumLoudness {
        album_loudness_lufs,
        album_gain_db,
        album_peak,
        tracks,
    })
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;
    use std::fs::{self, File};
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn write_sine_wav(sample_rate: u32, amp: f64, frames: usize) -> PathBuf {
        let id = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "thfi_rg_test_{}_{}.wav",
            std::process::id(),
            id
        ));

        let data_size = (frames * 4) as u32;
        let mut f = File::create(&path).unwrap();
        f.write_all(b"RIFF").unwrap();
        f.write_all(&(36 + data_size).to_le_bytes()).unwrap();
        f.write_all(b"WAVE").unwrap();
        f.write_all(b"fmt ").unwrap();
        f.write_all(&16u32.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap();
        f.write_all(&2u16.to_le_bytes()).unwrap();
        f.write_all(&sample_rate.to_le_bytes()).unwrap();
        f.write_all(&(sample_rate * 4).to_le_bytes()).unwrap();
        f.write_all(&4u16.to_le_bytes()).unwrap();
        f.write_all(&16u16.to_le_bytes()).unwrap();
        f.write_all(b"data").unwrap();
        f.write_all(&data_size.to_le_bytes()).unwrap();

        let mut pcm = Vec::with_capacity(frames * 4);
        for i in 0..frames {
            let s = amp * (TAU * 1000.0 * (i as f64) / f64::from(sample_rate)).sin();
            let q = (s * 32_767.0).round() as i16;
            pcm.extend_from_slice(&q.to_le_bytes());
            pcm.extend_from_slice(&q.to_le_bytes());
        }
        f.write_all(&pcm).unwrap();
        path
    }

    #[test]
    fn replaygain_preamp_anti_clipping_and_bit_perfect_bypass() {
        assert_eq!(snap_preamp_db(22.0), 15.0);
        assert_eq!(snap_preamp_db(-19.0), -15.0);
        assert_eq!(snap_preamp_db(2.3), 2.5);

        let tags = ReplayGainTags {
            track_gain_db: Some(12.0),
            track_peak: Some(0.8),
            album_gain_db: Some(6.0),
            album_peak: Some(0.9),
        };

        let (lin, _) = compute_effective_gain(ReplayGainMode::Track, 6.0, true, &tags, false);
        assert!(lin * 0.8 <= 1.0001, "debe limitar al techo true-peak");

        // En Bit-Perfect se puentea estrictamente.
        let (lin_bp, db_bp) = compute_effective_gain(ReplayGainMode::Track, 6.0, true, &tags, true);
        assert_eq!(lin_bp, 1.0);
        assert_eq!(db_bp, 0.0);
    }

    #[test]
    fn ebur128_detects_ten_db_difference_between_tracks() {
        let quiet = write_sine_wav(48_000, 0.1, 72_000);
        let loud = write_sine_wav(48_000, 0.316_228, 72_000);

        let rg_q = analyze_track_replaygain(&quiet).expect("RG quiet");
        let rg_l = analyze_track_replaygain(&loud).expect("RG loud");
        let album = analyze_album_replaygain(&[&quiet, &loud]).expect("RG album");

        let _ = fs::remove_file(&quiet);
        let _ = fs::remove_file(&loud);

        let diff = rg_q.track_gain_db - rg_l.track_gain_db;
        assert!(
            (diff - 10.0).abs() < 0.75,
            "diferencia esperada ~10 dB, obtenida {diff}"
        );
        assert_eq!(album.tracks.len(), 2);
        assert!((album.album_peak - rg_l.track_peak).abs() < 1e-4);
    }

    #[test]
    fn cancellable_analysis_reports_progress_and_stops_on_cancel() {
        let wav = write_sine_wav(48_000, 0.25, 144_000);

        let cancelled = AtomicBool::new(true);
        let progress = AtomicU8::new(0);
        let aborted = analyze_track_replaygain_cancellable(&wav, &cancelled, Some(&progress))
            .expect("cancelación limpia");
        assert!(aborted.is_none());

        let active = AtomicBool::new(false);
        let rg = analyze_track_replaygain_cancellable(&wav, &active, Some(&progress))
            .expect("análisis completo")
            .expect("debe retornar medición");
        let baseline = analyze_track_replaygain(&wav).expect("análisis base");

        let _ = fs::remove_file(&wav);

        assert_eq!(progress.load(Ordering::Relaxed), 100);
        assert!((rg.loudness_lufs - baseline.loudness_lufs).abs() < 1e-6);
        assert!((rg.track_peak - baseline.track_peak).abs() < 1e-6);
    }
}
