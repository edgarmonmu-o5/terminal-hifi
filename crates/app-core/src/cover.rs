//! Carga asíncrona y renderizado de portadas de álbum directamente en la terminal:
//! - **Color HD 24-bit** (permanente): renderizado sub-píxel TrueColor de 24 bits usando
//!   bloques universales CP437 (`▀` horizontal + `▌` vertical adaptativo por borde) con
//!   remuestreo `Lanczos3`, compatible al 100 % con Windows Terminal, PowerShell, CMD y Linux.
//! - **Respaldo estilizado**: disco Hi-Fi/SACD centrado con etiqueta del códec activo cuando
//!   la pista no dispone de portada embebida ni en su carpeta.

use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;

use crate::palette::{self, Palette};
use audio_core::read_cover_art;
use image::RgbImage;
use image::imageops::{FilterType, resize};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

struct LoadedCover {
    image: RgbImage,
    palette: Option<Palette>,
}

type CacheKey = (u16, u16, u64, String);

/// Estado asíncrono y caché de rasterizado de portada HD para 0 % de CPU en estado estable (60 FPS).
pub struct CoverState {
    next_req_id: u64,
    active_req_id: u64,
    loaded_id: u64,
    rx: Option<mpsc::Receiver<(u64, Option<LoadedCover>)>>,
    pub(crate) palette: Option<Palette>,
    thumbnail: Option<RgbImage>,
    cache_key: Option<CacheKey>,
    cached_lines: Vec<Line<'static>>,
}

impl Default for CoverState {
    fn default() -> Self {
        Self::new()
    }
}

impl CoverState {
    pub(crate) fn pending(&self) -> bool {
        self.rx.is_some()
    }
    pub fn image(&self) -> Option<&RgbImage> {
        self.thumbnail.as_ref()
    }
    /// Crea un estado vacío listo para solicitar portadas en segundo plano.
    pub fn new() -> Self {
        Self {
            next_req_id: 1,
            active_req_id: 0,
            loaded_id: 0,
            rx: None,
            thumbnail: None,
            palette: None,
            cache_key: None,
            cached_lines: Vec::new(),
        }
    }

    /// Solicita de forma no bloqueante la extracción y decodificación de portada para `path`.
    pub fn request_for_path(&mut self, path: PathBuf) {
        let req_id = self.next_req_id;
        self.next_req_id = self.next_req_id.saturating_add(1);
        self.active_req_id = req_id;
        self.thumbnail = None;
        self.palette = None;
        self.loaded_id = 0;
        self.cache_key = None;

        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);

        let _ = thread::Builder::new()
            .name("thfi-cover".into())
            .spawn(move || {
                let thumb = read_cover_art(&path)
                    .and_then(|bytes| image::load_from_memory(&bytes).ok())
                    .map(|img| {
                        let small = img.thumbnail(256, 256);
                        LoadedCover {
                            palette: palette::extract(&small.to_rgba8()),
                            image: small.to_rgb8(),
                        }
                    });
                let _ = tx.send((req_id, thumb));
            });
    }

    /// Sondea sin bloquear si el hilo `"thfi-cover"` terminó de decodificar la portada actual.
    pub fn poll(&mut self) {
        let Some(rx) = self.rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok((req_id, thumb)) => {
                if req_id == self.active_req_id {
                    self.palette = thumb.as_ref().and_then(|cover| cover.palette);
                    self.thumbnail = thumb.map(|cover| cover.image);
                    self.loaded_id = req_id;
                    self.cache_key = None;
                }
                self.rx = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.rx = None;
            }
        }
    }

    /// Devuelve las líneas cacheadas para el rectángulo interior `(width, height)` del panel.
    pub fn lines_for_area(
        &mut self,
        width: u16,
        height: u16,
        codec_badge: &str,
    ) -> &[Line<'static>] {
        if width == 0 || height == 0 {
            self.cached_lines.clear();
            return &self.cached_lines;
        }

        let cache_hit = self.cache_key.as_ref().is_some_and(|k| {
            k.0 == width && k.1 == height && k.2 == self.loaded_id && k.3 == codec_badge
        });
        if cache_hit {
            return &self.cached_lines;
        }

        self.cached_lines = match &self.thumbnail {
            Some(img) => render_color_hd(img, width as usize, height as usize),
            None => render_disc_placeholder(width as usize, height as usize, codec_badge),
        };

        self.cache_key = Some((width, height, self.loaded_id, codec_badge.to_string()));
        &self.cached_lines
    }
}

/// Calcula las dimensiones ajustadas en celdas respetando relación de aspecto real (`1 celda ≈ 1:2`).
fn fit_dimensions(
    avail_cols: usize,
    avail_rows: usize,
    img_w: u32,
    img_h: u32,
) -> (usize, usize, usize, usize) {
    let aspect = (img_w.max(1) as f32) / (img_h.max(1) as f32);
    let mut rows = avail_rows.max(1);
    let mut cols = ((rows as f32) * 2.0 * aspect).round().max(1.0) as usize;
    if cols > avail_cols {
        cols = avail_cols.max(1);
        rows = ((cols as f32) / (2.0 * aspect))
            .round()
            .clamp(1.0, avail_rows as f32) as usize;
    }
    let pad_left = avail_cols.saturating_sub(cols) / 2;
    let pad_top = avail_rows.saturating_sub(rows) / 2;
    (cols, rows, pad_left, pad_top)
}

#[inline]
fn boost_channel(v: u8) -> u8 {
    (((f32::from(v) - 128.0) * 1.06) + 128.0).clamp(0.0, 255.0) as u8
}

#[inline]
fn boost_rgb(p: [u8; 3]) -> [u8; 3] {
    [
        boost_channel(p[0]),
        boost_channel(p[1]),
        boost_channel(p[2]),
    ]
}

#[inline]
fn avg_rgb(a: [u8; 3], b: [u8; 3]) -> [u8; 3] {
    [
        (u16::from(a[0]) + u16::from(b[0])).div_ceil(2) as u8,
        (u16::from(a[1]) + u16::from(b[1])).div_ceil(2) as u8,
        (u16::from(a[2]) + u16::from(b[2])).div_ceil(2) as u8,
    ]
}

#[inline]
fn dist_sq(a: [u8; 3], b: [u8; 3]) -> u32 {
    let dr = i32::from(a[0]) - i32::from(b[0]);
    let dg = i32::from(a[1]) - i32::from(b[1]);
    let db = i32::from(a[2]) - i32::from(b[2]);
    (dr * dr + dg * dg + db * db) as u32
}

/// Renderizado TrueColor de 24 bits con partición adaptativa `▀` (horizontal) / `▌` (vertical).
fn render_color_hd(img: &RgbImage, avail_cols: usize, avail_rows: usize) -> Vec<Line<'static>> {
    let (cols, rows, pad_left, pad_top) =
        fit_dimensions(avail_cols, avail_rows, img.width(), img.height());

    let sub_w = (cols * 2) as u32;
    let sub_h = (rows * 2) as u32;
    let scaled = resize(img, sub_w, sub_h, FilterType::Lanczos3);

    let mut lines = Vec::with_capacity(avail_rows);
    for _ in 0..pad_top {
        lines.push(Line::default());
    }

    let left_pad = if pad_left > 0 {
        Some(" ".repeat(pad_left))
    } else {
        None
    };

    for cy in 0..rows {
        let mut spans = Vec::with_capacity(cols + usize::from(left_pad.is_some()));
        if let Some(pad) = &left_pad {
            spans.push(Span::raw(pad.clone()));
        }

        let py = (cy * 2) as u32;
        for cx in 0..cols {
            let px = (cx * 2) as u32;
            let tl = boost_rgb(scaled.get_pixel(px, py).0);
            let tr = boost_rgb(scaled.get_pixel(px + 1, py).0);
            let bl = boost_rgb(scaled.get_pixel(px, py + 1).0);
            let br = boost_rgb(scaled.get_pixel(px + 1, py + 1).0);

            // Candidato 1: mitad superior / mitad inferior (`▀`).
            let top = avg_rgb(tl, tr);
            let bot = avg_rgb(bl, br);
            let err_h = dist_sq(tl, top) + dist_sq(tr, top) + dist_sq(bl, bot) + dist_sq(br, bot);

            // Candidato 2: mitad izquierda / mitad derecha (`▌`) para bordes verticales nítidos.
            let left = avg_rgb(tl, bl);
            let right = avg_rgb(tr, br);
            let err_v =
                dist_sq(tl, left) + dist_sq(bl, left) + dist_sq(tr, right) + dist_sq(br, right);

            let (glyph, fg, bg) = if err_v + 48 < err_h {
                ("▌", left, right)
            } else {
                ("▀", top, bot)
            };

            spans.push(Span::styled(
                glyph,
                Style::default()
                    .fg(Color::Rgb(fg[0], fg[1], fg[2]))
                    .bg(Color::Rgb(bg[0], bg[1], bg[2])),
            ));
        }

        lines.push(Line::from(spans));
    }

    lines
}

/// Respaldo visual estilizado en forma de vinilo/SACD Hi-Fi cuando no existe portada.
fn render_disc_placeholder(
    avail_cols: usize,
    avail_rows: usize,
    codec_badge: &str,
) -> Vec<Line<'static>> {
    let badge_clean: String = codec_badge.chars().take(8).collect();
    let badge = if badge_clean.is_empty() {
        String::from("HI-FI")
    } else {
        badge_clean
    };

    let radius_y = ((avail_rows as f32) * 0.46).max(2.0);
    let radius_x = (radius_y * 2.0).min((avail_cols as f32) * 0.46);
    let cy = (avail_rows as f32 - 1.0) * 0.5;
    let cx = (avail_cols as f32 - 1.0) * 0.5;
    let label_row = avail_rows / 2;
    let badge_len = badge.chars().count();
    let badge_start = avail_cols.saturating_sub(badge_len) / 2;
    let badge_end = badge_start + badge_len;

    let mut lines = Vec::with_capacity(avail_rows);
    for y in 0..avail_rows {
        let mut spans = Vec::with_capacity(avail_cols);
        let dy = ((y as f32) - cy) / radius_y.max(1.0);
        for x in 0..avail_cols {
            if y == label_row && x >= badge_start && x < badge_end {
                if x == badge_start {
                    spans.push(Span::styled(
                        badge.clone(),
                        Style::default()
                            .fg(Color::Black)
                            .bg(Color::Cyan)
                            .add_modifier(Modifier::BOLD),
                    ));
                }
                continue;
            }

            let dx = ((x as f32) - cx) / radius_x.max(1.0);
            let r = (dx * dx + dy * dy).sqrt();

            let (ch, color) = if r > 1.02 {
                (" ", Color::Reset)
            } else if r > 0.90 {
                ("▒", Color::Cyan)
            } else if r > 0.72 {
                ("░", Color::DarkGray)
            } else if r > 0.54 {
                ("·", Color::Gray)
            } else if r > 0.36 {
                ("░", Color::DarkGray)
            } else if r > 0.14 {
                ("█", Color::Rgb(28, 86, 115))
            } else {
                ("○", Color::White)
            };

            spans.push(Span::styled(ch, Style::default().fg(color)));
        }
        lines.push(Line::from(spans));
    }

    lines
}

#[cfg(test)]
mod tests {
    use image::Rgb;

    use super::*;

    fn sample_rgb_image() -> RgbImage {
        let mut img = RgbImage::new(32, 32);
        for y in 0..32 {
            for x in 0..32 {
                let pixel = match (x < 16, y < 16) {
                    (true, true) => Rgb([230, 40, 40]),
                    (false, true) => Rgb([40, 210, 80]),
                    (true, false) => Rgb([45, 90, 235]),
                    (false, false) => Rgb([245, 245, 245]),
                };
                img.put_pixel(x, y, pixel);
            }
        }
        img
    }

    #[test]
    fn renders_hd_cover_and_placeholder_within_bounds() {
        let mut state = CoverState::new();

        // 1) Sin imagen: debe generar el disco Hi-Fi de respaldo dentro del área.
        let placeholder_len = state.lines_for_area(24, 12, "DSD64").len();
        assert_eq!(placeholder_len, 12);

        // 2) Inyectar portada sintética y comprobar renderizado HD + reutilización de caché.
        state.thumbnail = Some(sample_rgb_image());
        state.loaded_id = 1;
        state.cache_key = None;

        let lines_first = state.lines_for_area(26, 12, "FLAC").len();
        assert!((1..=12).contains(&lines_first));
        let lines_cached = state.lines_for_area(26, 12, "FLAC").len();
        assert_eq!(lines_first, lines_cached);
    }
}

mod graphics;
pub use graphics::Overlay;
