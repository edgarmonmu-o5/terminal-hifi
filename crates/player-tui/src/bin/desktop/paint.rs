//! Doble búfer GDI. Las mismas áreas definen tanto los controles como sus clics.
use super::*;
const BG: u32 = 0x101418;
const PANEL: u32 = 0x191f25;
const SOFT: u32 = 0x252f37;
const FOCUS: u32 = 0x35444d;
const TEXT: u32 = 0xf1f4f2;
const DIM: u32 = 0x9cabb5;
const MINT: u32 = 0x83e5bd;

fn rgb(hex: u32) -> u32 {
    hex.swap_bytes() >> 8
}
fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
fn clock(t: f64) -> String {
    let n = t as u64;
    format!("{:02}:{:02}", n / 60, n % 60)
}

struct Canvas<'a> {
    dc: HDC,
    buttons: &'a mut Vec<(RECT, Action)>,
    hover: Option<Action>,
}

impl Canvas<'_> {
    fn shape(&self, r: RECT, color: u32, radius: i32) {
        // SAFETY: el contexto solo usa objetos de stock. No se destruyen.
        unsafe {
            SetDCBrushColor(self.dc, rgb(color));
            if radius == 0 {
                FillRect(self.dc, &r, GetStockObject(DC_BRUSH));
            } else {
                RoundRect(self.dc, r.left, r.top, r.right, r.bottom, radius, radius);
            }
        }
    }
    fn label(&self, mut r: RECT, s: &str, px: i32, color: u32, center: bool) {
        let chars: Vec<_> = s.encode_utf16().collect();
        // SAFETY: DrawTextW recibe longitud explícita. Restaurar antes de liberar.
        unsafe {
            let font = CreateFontW(
                -px,
                0,
                0,
                0,
                if px >= 16 { 600 } else { 400 },
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                w!("Segoe UI"),
            );
            let prev = SelectObject(self.dc, font);
            SetTextColor(self.dc, rgb(color));
            DrawTextW(
                self.dc,
                chars.as_ptr(),
                chars.len() as i32,
                &mut r,
                DT_VCENTER
                    | DT_SINGLELINE
                    | DT_END_ELLIPSIS
                    | DT_NOPREFIX
                    | if center { DT_CENTER } else { DT_LEFT },
            );
            SelectObject(self.dc, prev);
            DeleteObject(font);
        }
    }
    fn button(&mut self, r: RECT, action: Action, s: &str, primary: bool) {
        let over = self.hover == Some(action);
        self.shape(
            r,
            match (primary, over) {
                (true, true) => 0xb5ffdb,
                (true, false) => MINT,
                (false, true) => FOCUS,
                _ => SOFT,
            },
            14,
        );
        self.label(r, s, 15, if primary { BG } else { TEXT }, true);
        self.buttons.push((r, action));
    }
    fn bar(&mut self, x: i32, y: i32, width: i32, f: f64, action: Action) {
        let filled = (f.clamp(0., 1.) * width as f64) as i32;
        self.shape(rect(x, y, width, 5), FOCUS, 4);
        if filled > 0 {
            self.shape(rect(x, y, filled, 5), MINT, 4);
        }
        self.shape(rect(x + filled - 5, y - 3, 11, 11), TEXT, 11);
        self.buttons.push((rect(x, y - 10, width, 26), action));
    }
    fn art(&self, x: i32, y: i32, size: i32, cover: Option<(&image::RgbImage, &Vec<u32>)>) {
        if let Some((img, buf)) = cover {
            let (w, h) = (img.width() as i32, img.height() as i32);
            let dw = size * w / w.max(h);
            let dh = size * h / w.max(h);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            // SAFETY: un píxel BGRX de 32 bits por posición, orientación de arriba abajo.
            if buf.len() == (w * h) as usize {
                unsafe {
                    StretchDIBits(
                        self.dc,
                        x + (size - dw) / 2,
                        y + (size - dh) / 2,
                        dw,
                        dh,
                        0,
                        0,
                        w,
                        h,
                        buf.as_ptr().cast(),
                        &info,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    );
                }
            }
        } else {
            self.shape(rect(x, y, size, size), 0x25433e, 18);
            let cx = x + size / 2;
            let cy = y + size / 2;
            for d in (size / 5..size / 2 - 9).rev() {
                let col = if d % 6 == 0 { 0x273435 } else { 0x11181c };
                self.shape(rect(cx - d, cy - d, d * 2, d * 2), col, 2 * d);
            }
            self.shape(rect(cx - 41, cy - 41, 82, 82), MINT, 82);
            self.shape(rect(cx - 6, cy - 6, 12, 12), BG, 12);
            self.label(rect(cx - 35, cy - 31, 70, 20), "HI-FI", 13, BG, true);
        }
    }
}

pub(super) fn draw(ui: &mut Window, dc: HDC, w: i32, h: i32) {
    // SAFETY: el bitmap pertenece a este DC temporal y se deselecciona antes de destruirlo.
    unsafe {
        let mem = CreateCompatibleDC(dc);
        if mem.is_null() {
            return;
        }
        let bitmap = CreateCompatibleBitmap(dc, w, h);
        if bitmap.is_null() {
            DeleteDC(mem);
            return;
        }
        let prev = SelectObject(mem, bitmap);
        SelectObject(mem, GetStockObject(DC_BRUSH));
        SelectObject(mem, GetStockObject(NULL_PEN));
        SetBkMode(mem, TRANSPARENT as i32);
        layout(ui, mem, w, h);
        BitBlt(dc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
        SelectObject(mem, prev);
        DeleteObject(bitmap);
        DeleteDC(mem);
    }
}

fn layout(ui: &mut Window, dc: HDC, w: i32, h: i32) {
    ui.buttons.clear();
    let mut c = Canvas {
        dc,
        buttons: &mut ui.buttons,
        hover: ui.hover,
    };
    let a = &ui.app;
    let pb = a.playback.as_ref();
    let active = pb.is_some_and(|p| !p.is_finished() && !p.is_paused());
    let current = a.queue.get(a.current_idx);
    let split = (w * 60 / 100).max(494);
    let x = 28;
    let width = split - 56;
    let right = w - split - 28;
    c.shape(rect(0, 0, w, h), BG, 0);
    if a.library.open {
        let l = &a.library;
        c.label(rect(30, 12, 290, 45), "Biblioteca", 24, TEXT, false);
        c.button(
            rect(w - 165, 16, 135, 38),
            Action::Library,
            "Cerrar  ·  Esc",
            false,
        );
        c.shape(rect(30, 72, w - 60, 44), PANEL, 12);
        c.label(
            rect(45, 72, w - 100, 44),
            &format!("Buscar o :comando    {}▏", l.query),
            17,
            MINT,
            false,
        );
        c.label(
            rect(33, 117, w - 66, 36),
            l.message.lines().next().unwrap_or(""),
            15,
            DIM,
            false,
        );
        for (j, (i, label)) in l
            .rows((h - 194).max(0) as usize / 36)
            .into_iter()
            .enumerate()
        {
            let r = rect(30, 155 + j as i32 * 36, w - 60, 34);
            if l.selected == i || c.hover == Some(Action::Pick(i)) {
                c.shape(r, FOCUS, 8);
            }
            c.label(
                rect(42, r.top, w - 80, 34),
                &label,
                15,
                if i == l.selected { MINT } else { TEXT },
                false,
            );
            c.buttons.push((r, Action::Pick(i)));
        }
        c.label(rect(30,h-39,w-60,34),"↑ ↓  Seleccionar     ·     Enter  Reproducir     ·     :root ruta     ·     :help     ·     Esc  Volver",14,DIM,false);
        return;
    }
    c.button(
        rect(w - 585, 18, 114, 38),
        Action::Library,
        "Biblioteca",
        false,
    );

    for (i, d) in [14, 28, 20, 10].into_iter().enumerate() {
        c.shape(rect(x + i as i32 * 7, 37 - d / 2, 4, d), MINT, 4);
    }
    c.label(rect(x + 40, 12, 260, 48), "Terminal Hi-Fi", 23, TEXT, false);
    c.button(
        rect(w - 300, 18, 125, 38),
        Action::Append,
        "+ Encolar",
        false,
    );
    c.button(
        rect(w - 162, 18, 134, 38),
        Action::Open,
        "Abrir música",
        true,
    );
    c.button(
        rect(w - 461, 18, 148, 38),
        Action::Eq,
        if a.eq_open {
            "Volver a la cola"
        } else if a.eq_enabled() {
            "Ecualizador · ON"
        } else {
            "Ecualizador"
        },
        a.eq_open,
    );
    c.shape(rect(x, 73, w - 56, 1), SOFT, 0);
    let s = (h - 401).clamp(166, 326).min(width - 24);
    let base = h - 177;
    if !a.eq_open {
        c.art(
            (split - s) / 2,
            94,
            s,
            a.cover.image().zip(ui.cover.as_ref()),
        );
        let y = 105 + s;
        let title = current
            .map(|e| a.current_meta.display_title(&e.path))
            .unwrap_or_else(|| "Elige tu música".into());
        let subtitle = if current.is_some() {
            format!(
                "{}  ·  {}",
                a.current_meta.display_artist(),
                a.current_meta.display_album()
            )
        } else {
            "Arrastra un álbum o abre archivos de audio".into()
        };
        c.label(rect(x, y, width, 37), &title, 24, TEXT, true);
        c.label(rect(x, y + 37, width, 25), &subtitle, 15, DIM, true);

        for (i, &v) in a.spectrum.iter().enumerate() {
            let i = i as i32;
            let norm = (base - y - 72).clamp(5, 84) as f32;
            let height = (v * norm) as i32 + 2;
            c.shape(
                rect(
                    x + width * i / 64,
                    base - height,
                    (width / 64 - 2).max(1),
                    height,
                ),
                if active { MINT } else { FOCUS },
                2,
            );
        }
    }
    let pos = pb.map_or(0., |p| p.position_secs());
    let duration = pb.and_then(|p| p.duration_secs()).unwrap_or(0.);
    c.bar(
        x,
        base + 22,
        width,
        if duration > 0. { pos / duration } else { 0. },
        Action::Seek,
    );
    c.label(rect(x, base + 32, 64, 22), &clock(pos), 13, DIM, false);
    c.label(
        rect(x + width - 46, base + 32, 56, 22),
        &clock(duration),
        13,
        DIM,
        true,
    );
    let mid = split / 2;
    c.button(
        rect(mid - 154, base + 54, 92, 42),
        Action::Previous,
        "Anterior",
        false,
    );
    c.button(
        rect(mid - 55, base + 51, 110, 48),
        Action::Play,
        if active { "Pausa" } else { "Reproducir" },
        true,
    );
    c.button(
        rect(mid + 62, base + 54, 92, 42),
        Action::Next,
        "Siguiente",
        false,
    );

    if !a.eq_open {
        c.shape(rect(split, 92, right, h - 270), PANEL, 18);
        c.label(
            rect(split + 18, 100, right - 36, 38),
            &format!("Cola de reproducción   ·   {}", a.queue.len()),
            17,
            TEXT,
            false,
        );
        ui.rows = ((h - 336) / 39).max(1) as usize;
        ui.first = ui.first.min(a.queue.len().saturating_sub(ui.rows));
        if a.queue.is_empty() {
            c.label(
                rect(split + 14, 158, right - 28, 40),
                "Aquí aparecerán tus pistas",
                15,
                DIM,
                true,
            );
        }
        for (n, entry) in a.queue.iter().enumerate().skip(ui.first).take(ui.rows) {
            let yy = 145 + (n - ui.first) as i32 * 39;
            let r = rect(split + 8, yy, right - 16, 36);
            let selected = a.current_idx == n;
            if selected || c.hover == Some(Action::Track(n)) {
                c.shape(r, if selected { 0x243d38 } else { SOFT }, 9);
            }
            let col = if selected { MINT } else { TEXT };
            c.label(
                rect(split + 15, yy, 36, 36),
                &format!("{:02}", n + 1),
                13,
                if selected { MINT } else { DIM },
                true,
            );
            c.label(
                rect(split + 59, yy, right - 78, 36),
                &entry.display_label,
                15,
                col,
                false,
            );
            c.buttons.push((r, Action::Track(n)));
        }
    } else {
        draw_equalizer(&mut c, a, w, base);
    }
    let muted = pb.is_some_and(|p| p.is_muted());
    let volume = pb.map_or(1., |p| f64::from(p.volume()));
    c.button(
        rect(split, base + 14, 98, 36),
        Action::Mute,
        if muted { "Activar" } else { "Silenciar" },
        muted,
    );
    if pb.is_some_and(|p| p.volume_mode() == audio_core::VolumeControlMode::LockedBitPerfect) {
        c.label(
            rect(split + 107, base + 12, right - 162, 38),
            "Volumen fijo · usar DSP",
            13,
            DIM,
            true,
        );
    } else {
        c.bar(split + 114, base + 30, right - 168, volume, Action::Volume);
    }
    c.label(
        rect(w - 77, base + 12, 50, 38),
        &format!("{:.0}%", 100. * volume),
        14,
        DIM,
        true,
    );
    let third = (right - 14) / 3;
    c.button(
        rect(split, base + 61, third, 36),
        Action::Mode,
        if a.opts.bit_perfect {
            "Bit-Perfect"
        } else {
            "DSP 64"
        },
        false,
    );
    c.button(
        rect(split + third + 7, base + 61, third, 36),
        Action::Gain,
        &format!("RG {}", a.opts.replay_gain_mode.label()),
        false,
    );
    let analyze = a
        .rg_analysis_progress()
        .map(|pct| format!("{pct}%"))
        .unwrap_or_else(|| "Analizar".into());
    c.button(
        rect(split + (third + 7) * 2, base + 61, third, 36),
        Action::Analyze,
        &analyze,
        false,
    );
    c.shape(rect(x, h - 59, w - 56, 1), SOFT, 0);
    let device = a
        .current_signal_path
        .as_ref()
        .map(|sp| {
            format!(
                "{}   ·   {} Hz   ·   {} bits   ·   {}",
                sp.source_codec,
                sp.output_sample_rate,
                sp.output_container.valid_bits(),
                sp.output_device_name
            )
        })
        .unwrap_or_else(|| "WASAPI   /   Windows".into());
    c.label(rect(x, h - 51, width, 40), &device, 14, MINT, false);
    c.label(
        rect(split, h - 51, right, 40),
        if a.library.line.is_empty() {
            &a.status_message
        } else {
            &a.library.line
        },
        14,
        DIM,
        false,
    );
}

fn draw_equalizer(c: &mut Canvas<'_>, a: &App, w: i32, base: i32) {
    use audio_core::equalizer::{HZ, LABELS};
    let on = a.eq_enabled();
    let accent = if on { MINT } else { DIM };
    c.shape(rect(28, 90, w - 56, base - 90), PANEL, 18);
    c.label(
        rect(50, 100, 300, 40),
        "Ecualizador · 15 bandas",
        21,
        TEXT,
        false,
    );
    c.button(
        rect(w - 306, 103, 112, 34),
        Action::EqReset,
        "Plano  ·  0",
        false,
    );
    c.button(
        rect(w - 183, 103, 132, 34),
        Action::EqToggle,
        if on {
            "Activo  ·  X"
        } else {
            "Activar  ·  X"
        },
        on,
    );
    let top = 184;
    let bottom = base - 78;
    let mid = (top + bottom) / 2;
    let left = 93;
    let span = w - left - 46;
    for (n, db) in ["+12", "+6", "0 dB", "−6", "−12"].iter().enumerate() {
        let y = top + (bottom - top) * n as i32 / 4;
        c.label(rect(37, y - 11, 51, 22), db, 13, DIM, true);
        c.shape(rect(left, y, span, 1), if n == 2 { DIM } else { SOFT }, 0);
    }
    for (i, label) in LABELS.iter().enumerate() {
        let x = left + span * i as i32 / 15;
        let width = left + span * (i as i32 + 1) / 15 - x;
        let center = x + width / 2;
        let db = a.opts.equalizer.db[i];
        let y = top + ((12. - db) * (bottom - top) as f64 / 24.).round() as i32;
        let focus = c.hover == Some(Action::Band(i)) || a.eq_band == i;
        let color = if focus { TEXT } else { accent };
        if focus {
            c.shape(rect(x + 2, 147, width - 4, 27), FOCUS, 10);
        }
        c.label(rect(x, 147, width, 27), &format!("{db:+}"), 15, color, true);
        c.shape(rect(center - 2, top, 5, bottom - top + 1), FOCUS, 5);
        c.shape(
            rect(center - 2, y.min(mid), 5, (y - mid).abs() + 1),
            accent,
            4,
        );
        c.shape(rect(center - 11, y - 6, 23, 13), color, 7);
        c.shape(rect(center - 7, y, 15, 1), PANEL, 0);
        let valid = a
            .current_signal_path
            .as_ref()
            .is_none_or(|p| HZ[i] * 2 < p.output_sample_rate);
        c.label(
            rect(x, bottom + 10, width, 26),
            label,
            14,
            if valid { color } else { FOCUS },
            true,
        );
        c.buttons
            .push((rect(x, top, width, bottom - top + 1), Action::Band(i)));
    }
    let hint = if a.opts.bit_perfect {
        "Bit-Perfect · Al ajustar una banda se activará DSP"
    } else if on {
        "Arrastra o usa las flechas · X para comparar · E para cerrar"
    } else {
        "Ecualizador apagado · X para activar"
    };
    c.label(
        rect(50, base - 39, w - 100, 29),
        &format!("{} Hz    ·    {}", HZ[a.eq_band], hint),
        14,
        DIM,
        true,
    );
}
