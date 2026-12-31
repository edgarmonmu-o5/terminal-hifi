//! Lectura de metadatos musicales y etiquetas ReplayGain mediante `lofty` 0.26.

use std::fs;
use std::path::{Path, PathBuf};

use lofty::file::FileType;
use lofty::picture::PictureType;
use lofty::prelude::{Accessor, AudioFile, ItemKey, TaggedFileExt};
use lofty::probe::Probe;

use crate::replaygain::ReplayGainTags;

/// Metadatos extraídos de un archivo de audio para mostrarlos en la terminal o TUI.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackMetadata {
    /// Título de la canción.
    pub title: Option<String>,
    /// Artista principal.
    pub artist: Option<String>,
    /// Artista del álbum (si difiere del artista de la pista).
    pub album_artist: Option<String>,
    /// Nombre del álbum.
    pub album: Option<String>,
    /// Año de lanzamiento / grabación.
    pub year: Option<u32>,
    /// Género musical.
    pub genre: Option<String>,
    /// Número de pista dentro del disco.
    pub track_number: Option<u32>,
    /// Número de disco.
    pub disc_number: Option<u32>,
    /// Códec detectado (ej. `"FLAC"`, `"PCM (WAV)"`, `"MP3"`, `"DSD64 (DSF)"`).
    pub codec: String,
    /// Contenedor del archivo.
    pub container: String,
    /// Tasa de bits media en kbps, si está disponible.
    pub bitrate_kbps: Option<u32>,
    /// Etiquetas ReplayGain 2.0 embebidas en el archivo.
    pub replay_gain: ReplayGainTags,
}

impl TrackMetadata {
    /// Devuelve el título etiquetado o el nombre base del archivo como respaldo.
    pub fn display_title(&self, path: &Path) -> String {
        self.title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Sin título")
                    .to_string()
            })
    }

    /// Devuelve el artista principal o `"Artista desconocido"`.
    pub fn display_artist(&self) -> &str {
        self.artist
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.album_artist
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("Artista desconocido")
    }

    /// Devuelve el nombre del álbum o `"Álbum desconocido"`.
    pub fn display_album(&self) -> &str {
        self.album
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Álbum desconocido")
    }
}

/// Lee los metadatos y etiquetas ReplayGain de `path` de forma tolerante a fallos
/// (nunca impide la reproducción aunque el archivo carezca de etiquetas).
pub fn read_metadata(path: &Path) -> TrackMetadata {
    let mut meta = fallback_from_extension(path);

    let Ok(probe) = Probe::open(path) else {
        return meta;
    };
    let Ok(probe) = probe.guess_file_type() else {
        return meta;
    };
    let Ok(tagged) = probe.read() else {
        return meta;
    };

    let props = tagged.properties();
    let (codec, container) = classify_file_type(tagged.file_type(), path);
    meta.codec = codec;
    meta.container = container;
    meta.bitrate_kbps = props.audio_bitrate().or_else(|| props.overall_bitrate());

    for t in tagged.primary_tag().into_iter().chain(tagged.tags().iter()) {
        if meta.title.is_none() {
            meta.title = non_empty(t.title().as_deref());
        }
        if meta.artist.is_none() {
            meta.artist = non_empty(t.artist().as_deref());
        }
        if meta.album_artist.is_none() {
            meta.album_artist = non_empty(t.get_string(ItemKey::AlbumArtist));
        }
        if meta.album.is_none() {
            meta.album = non_empty(t.album().as_deref());
        }
        if meta.genre.is_none() {
            meta.genre = non_empty(t.genre().as_deref());
        }
        if meta.year.is_none() {
            meta.year = t.date().map(|d| u32::from(d.year)).or_else(|| {
                t.get_string(ItemKey::RecordingDate)
                    .or_else(|| t.get_string(ItemKey::Year))
                    .and_then(parse_year_prefix)
            });
        }
        if meta.track_number.is_none() {
            meta.track_number = t.track();
        }
        if meta.disc_number.is_none() {
            meta.disc_number = t.disk();
        }
        if meta.replay_gain.track_gain_db.is_none() {
            meta.replay_gain.track_gain_db = t
                .get_string(ItemKey::ReplayGainTrackGain)
                .and_then(parse_replaygain_db);
        }
        if meta.replay_gain.track_peak.is_none() {
            meta.replay_gain.track_peak = t
                .get_string(ItemKey::ReplayGainTrackPeak)
                .and_then(parse_replaygain_peak);
        }
        if meta.replay_gain.album_gain_db.is_none() {
            meta.replay_gain.album_gain_db = t
                .get_string(ItemKey::ReplayGainAlbumGain)
                .and_then(parse_replaygain_db);
        }
        if meta.replay_gain.album_peak.is_none() {
            meta.replay_gain.album_peak = t
                .get_string(ItemKey::ReplayGainAlbumPeak)
                .and_then(parse_replaygain_peak);
        }
    }

    meta
}

const MAX_EXTERNAL_COVER_BYTES: u64 = 25 * 1024 * 1024;
const COVER_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp", "bmp"];
const PREFERRED_COVER_STEMS: &[&str] = &["cover", "folder", "front", "album", "artwork", "portada"];

/// Extrae los bytes crudos (JPEG/PNG/WebP/BMP) de la portada de `path`.
///
/// 1. Busca primero imágenes embebidas en las etiquetas del archivo mediante `lofty`
///    (FLAC `PICTURE`, ID3v2 `APIC` en MP3/WAV/AIFF/`.dsf`, MP4 `covr`, Vorbis),
///    priorizando `PictureType::CoverFront`.
/// 2. Si el archivo no contiene portada embebida, busca una imagen de álbum estándar en la
///    misma carpeta (`cover.*`, `folder.*`, `front.*`, `album.*`, `artwork.*`, `portada.*`,
///    o en su defecto la primera imagen válida ≤ 25 MB).
pub fn read_cover_art(path: &Path) -> Option<Vec<u8>> {
    if let Some(embedded) = read_embedded_cover_art(path) {
        return Some(embedded);
    }
    fs::read(folder_cover_path(path)?).ok()
}

pub fn read_embedded_cover_art(path: &Path) -> Option<Vec<u8>> {
    let probe = Probe::open(path).ok()?.guess_file_type().ok()?;
    let tagged = probe.read().ok()?;

    // 1) Priorizar explícitamente `CoverFront` en la etiqueta primaria o cualquiera presente.
    if let Some(primary) = tagged.primary_tag()
        && let Some(front) = primary
            .pictures()
            .iter()
            .find(|p| p.pic_type() == PictureType::CoverFront && !p.data().is_empty())
    {
        return Some(front.data().to_vec());
    }
    for tag in tagged.tags() {
        if let Some(front) = tag
            .pictures()
            .iter()
            .find(|p| p.pic_type() == PictureType::CoverFront && !p.data().is_empty())
        {
            return Some(front.data().to_vec());
        }
    }

    // 2) Respaldo: cualquier imagen embebida no vacía en el archivo.
    if let Some(primary) = tagged.primary_tag()
        && let Some(any) = primary.pictures().iter().find(|p| !p.data().is_empty())
    {
        return Some(any.data().to_vec());
    }
    for tag in tagged.tags() {
        if let Some(any) = tag.pictures().iter().find(|p| !p.data().is_empty()) {
            return Some(any.data().to_vec());
        }
    }

    None
}

/// First eligible cover, in the same order used by the player.
pub fn folder_cover_path(audio_path: &Path) -> Option<PathBuf> {
    let parent = audio_path.parent()?;
    let entries = fs::read_dir(parent).ok()?;

    let mut candidates: Vec<(usize, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let Some(ext) = p.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !COVER_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let len = meta.len();
        if !(16..=MAX_EXTERNAL_COVER_BYTES).contains(&len) {
            continue;
        }
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let rank = PREFERRED_COVER_STEMS
            .iter()
            .position(|&pref| pref == stem)
            .unwrap_or(PREFERRED_COVER_STEMS.len());
        candidates.push((rank, p));
    }

    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let (_, best) = candidates.into_iter().next()?;
    Some(best)
}

/// Parsea cadenas como `"-6.42 dB"`, `"+1.50 dB"` o `"-3.2"` a `f32`.
pub fn parse_replaygain_db(raw: &str) -> Option<f32> {
    let trimmed = raw.trim();
    let numeric = trimmed
        .strip_suffix("dB")
        .or_else(|| trimmed.strip_suffix("db"))
        .or_else(|| trimmed.strip_suffix("DB"))
        .unwrap_or(trimmed)
        .trim();
    let val = numeric.parse::<f32>().ok()?;
    val.is_finite().then_some(val)
}

/// Parsea valores de pico lineal ReplayGain (ej. `"0.988553"`).
pub fn parse_replaygain_peak(raw: &str) -> Option<f32> {
    let val = raw.trim().parse::<f32>().ok()?;
    (val.is_finite() && val >= 0.0).then_some(val)
}

fn non_empty(val: Option<&str>) -> Option<String> {
    val.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn parse_year_prefix(raw: &str) -> Option<u32> {
    let digits: String = raw.trim().chars().take(4).collect();
    if digits.len() == 4 && digits.chars().all(|c| c.is_ascii_digit()) {
        digits.parse::<u32>().ok()
    } else {
        None
    }
}

fn fallback_from_extension(path: &Path) -> TrackMetadata {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let (codec, container) = match ext.as_str() {
        "flac" => ("FLAC", "FLAC"),
        "opus" => ("Opus", "Ogg"),
        "wv" => ("WavPack", "WavPack"),
        "wav" | "wave" => ("PCM", "WAV"),
        "aiff" | "aif" => ("PCM", "AIFF"),
        "mp3" => ("MP3", "MP3"),
        "ogg" | "oga" => ("Vorbis", "Ogg"),
        "m4a" | "mp4" => ("ALAC/AAC", "MP4"),
        "dsf" => ("DSD", "DSF"),
        "dff" => ("DSD", "DFF"),
        _ => ("Audio", "Desconocido"),
    };
    TrackMetadata {
        codec: codec.to_string(),
        container: container.to_string(),
        ..TrackMetadata::default()
    }
}

fn classify_file_type(ft: FileType, path: &Path) -> (String, String) {
    match ft {
        FileType::Flac => ("FLAC".into(), "FLAC".into()),
        FileType::Wav => ("PCM".into(), "WAV".into()),
        FileType::Aiff => ("PCM".into(), "AIFF".into()),
        FileType::Mpeg => ("MP3".into(), "MP3".into()),
        FileType::Vorbis => ("Vorbis".into(), "Ogg".into()),
        FileType::Opus => ("Opus".into(), "Ogg".into()),
        FileType::Mp4 => ("ALAC/AAC".into(), "MP4".into()),
        FileType::Dsf => ("DSD".into(), "DSF".into()),
        FileType::Dff => ("DSD".into(), "DFF".into()),
        _ => {
            let fb = fallback_from_extension(path);
            (fb.codec, fb.container)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_replaygain_db_and_peak_strings() {
        assert_eq!(parse_replaygain_db("-6.50 dB"), Some(-6.5));
        assert_eq!(parse_replaygain_db("+1.25 db"), Some(1.25));
        assert_eq!(parse_replaygain_db(" -3.0 "), Some(-3.0));
        assert_eq!(parse_replaygain_db("invalido"), None);

        assert_eq!(parse_replaygain_peak("0.988553"), Some(0.988553));
        assert_eq!(parse_replaygain_peak("-0.5"), None);
    }

    #[test]
    fn display_title_falls_back_to_file_stem() {
        let meta = TrackMetadata::default();
        assert_eq!(
            meta.display_title(Path::new("C:/Musica/01 - Tema Hi-Fi.flac")),
            "01 - Tema Hi-Fi"
        );
    }

    #[test]
    fn reads_external_folder_cover_art_fallback() {
        let dir = std::env::temp_dir().join(format!("thfi_cover_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let track_path = dir.join("01_track.wav");
        fs::write(&track_path, b"RIFF0000WAVEfmt ").unwrap();

        let cover_bytes = b"\x89PNG\r\n\x1a\nFAKE_COVER_PAYLOAD_123456";
        fs::write(dir.join("Cover.png"), cover_bytes).unwrap();
        fs::write(
            dir.join("zzz_other.jpg"),
            b"\xFF\xD8\xFF\xE0OTHER_IMAGE_BYTES",
        )
        .unwrap();

        let found = read_cover_art(&track_path).expect("debe detectar Cover.png en la carpeta");
        assert_eq!(found.as_slice(), cover_bytes);

        let _ = fs::remove_dir_all(&dir);
    }
}
