//! Renderizado de la interfaz audiófila en terminal con `ratatui` 0.30.

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Gauge, List, ListItem, ListState, Paragraph, Wrap};

use player_tui::app::App;
use player_tui::browser::{BrowserEntryKind, BrowserInputMode};

/// Dibuja la pantalla completa de **Terminal Hi-Fi** (portada, metadatos, transporte,
/// vúmetros y espectro FFT con gradiente suave continuo, ruta de señal y explorador).
pub fn draw(frame: &mut Frame, app: &mut App) -> Option<Rect> {
    let mut overlay = None;
    let area = frame.area();
    if app.library.open {
        let l = &app.library;
        let mut lines = vec![
            Line::styled(
                format!(" Buscar o :comando  {}▏", l.query),
                Style::default().fg(Color::LightCyan),
            ),
            Line::from(format!(" {}", l.message.lines().next().unwrap_or(""))),
        ];
        for (i, label) in l.rows(area.height.saturating_sub(6) as usize) {
            lines.push(Line::styled(
                format!(" {} {label}", if i == l.selected { "▶" } else { " " }),
                if i == l.selected {
                    Style::default().fg(Color::Black).bg(Color::LightCyan)
                } else {
                    Style::default()
                },
            ));
        }
        lines.push(Line::from(
            " ↑↓ Elegir · Enter Abrir · :root ruta · :help · Esc Volver",
        ));
        frame.render_widget(
            Paragraph::new(lines).block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Biblioteca · carpetas y listas "),
            ),
            area,
        );
        return None;
    }
    let top_height: u16 = if area.height >= 38 { 18 } else { 14 };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(top_height), // Portada + Metadatos + Transporte + Vúmetro
            Constraint::Min(7),             // Analizador FFT + Inspector Signal Path / Cola
            Constraint::Length(2),          // Barra de atajos de teclado + mensaje de estado
        ])
        .split(area);

    let meta_height = if top_height >= 18 { 8 } else { 6 };

    if area.width >= 58 {
        let cover_inner_rows = top_height.saturating_sub(2);
        let cover_width = (cover_inner_rows * 2 + 2)
            .min((area.width * 38) / 100)
            .max(22);

        let top_cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(cover_width), Constraint::Min(32)])
            .split(rows[0]);

        let r = top_cols[0];
        if !app.eq_open && !app.browser.is_open() && r.height > 4 {
            overlay = Some(Rect::new(r.x + 1, r.y + 1, r.width - 2, r.height - 2));
        }
        draw_cover_art(frame, app, r);
        draw_center_deck(frame, app, top_cols[1], meta_height);
    } else {
        draw_center_deck(frame, app, rows[0], meta_height);
    }

    // Zona media: izquierda = Espectro FFT 64 bandas, derecha = Signal Path + Cola Gapless.
    let mid_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
        .split(rows[1]);

    draw_spectrum(frame, app, mid_cols[0]);

    let right_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(7), Constraint::Min(3)])
        .split(mid_cols[1]);

    draw_signal_path(frame, app, right_rows[0]);
    draw_queue(frame, app, right_rows[1]);

    draw_footer(frame, app, rows[2]);

    if app.eq_open {
        draw_eq(frame, app, area);
    }
    if app.browser.is_open() {
        draw_browser_modal(frame, app, area);
    }
    overlay
}

fn draw_center_deck(frame: &mut Frame, app: &App, area: Rect, meta_height: u16) {
    let deck_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(meta_height),
            Constraint::Length(3),
            Constraint::Min(5),
        ])
        .split(area);

    draw_metadata_header(frame, app, deck_rows[0]);
    draw_progress_bar(frame, app, deck_rows[1]);
    draw_vu_meters(frame, app, deck_rows[2]);
}

fn draw_cover_art(frame: &mut Frame, app: &mut App, area: Rect) {
    let block = Block::default()
        .title(" Portada HD ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::White));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let codec_badge = app
        .current_signal_path
        .as_ref()
        .map(|sp| sp.source_codec.clone())
        .unwrap_or_else(|| app.current_meta.codec.clone());

    let lines = app
        .cover
        .lines_for_area(inner.width, inner.height, &codec_badge)
        .to_vec();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_metadata_header(frame: &mut Frame, app: &App, area: Rect) {
    let (state_label, state_color) = match app.playback.as_ref() {
        Some(pb) if pb.device_lost() => ("⚠ DISPOSITIVO PERDIDO", Color::Red),
        Some(pb) if pb.is_paused() => ("⏸ EN PAUSA", Color::Yellow),
        Some(pb) if !pb.is_finished() => ("▶ REPRODUCIENDO", Color::Green),
        _ => ("⏹ DETENIDO", Color::DarkGray),
    };

    let bit_perfect_verified = app
        .current_signal_path
        .as_ref()
        .is_some_and(|sp| sp.bit_perfect_verified);

    let mode_badge = if bit_perfect_verified {
        Span::styled(
            " [RUTA BIT-PERFECT] ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Green)
                .add_modifier(Modifier::BOLD),
        )
    } else if app.opts.bit_perfect {
        Span::styled(
            " [EXCLUSIVO] ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(
            " [DSP 64-BIT C++] ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )
    };

    let meta = &app.current_meta;
    let (title, artist, album) = if app.queue.is_empty() {
        (
            String::from("Sin pista cargada"),
            "Pulsa [o] para abrir el Explorador",
            "Elige un archivo o carpeta de álbum",
        )
    } else {
        let cur_path = app
            .queue
            .get(app.current_idx)
            .map(|e| e.path.as_path())
            .unwrap_or_else(|| std::path::Path::new(""));
        (
            meta.display_title(cur_path),
            meta.display_artist(),
            meta.display_album(),
        )
    };

    let mut tech_parts = Vec::new();
    if let Some(sp) = &app.current_signal_path {
        tech_parts.push(format!("{} ({})", sp.source_codec, sp.source_container));
        tech_parts.push(format!("{} Hz", sp.source_sample_rate));
        tech_parts.push(format!(
            "{}-bit / {} ch",
            sp.source_bits, sp.source_channels
        ));
    }
    if let Some(kbps) = meta.bitrate_kbps {
        tech_parts.push(format!("{kbps} kbps"));
    }
    if let Some(year) = meta.year {
        tech_parts.push(format!("{year}"));
    }
    if let Some(genre) = &meta.genre {
        tech_parts.push(genre.clone());
    }
    if let Some(track_no) = meta.track_number {
        tech_parts.push(format!("Pista #{track_no}"));
    }
    if let Some(tg) = meta.replay_gain.track_gain_db {
        tech_parts.push(format!("RG {tg:+.2} dB"));
    }

    let lines = vec![
        Line::from(vec![
            Span::styled(
                format!(" {state_label} "),
                Style::default()
                    .fg(state_color)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            mode_badge,
            Span::raw("  "),
            Span::styled(
                title,
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled(" Artista: ", Style::default().fg(Color::DarkGray)),
            Span::styled(artist, Style::default().fg(Color::Cyan)),
            Span::styled("   Álbum: ", Style::default().fg(Color::DarkGray)),
            Span::styled(album, Style::default().fg(Color::White)),
        ]),
        Line::from(vec![
            Span::styled(" Formato: ", Style::default().fg(Color::DarkGray)),
            Span::styled(tech_parts.join(" · "), Style::default().fg(Color::Gray)),
        ]),
    ];

    let block = Block::default()
        .title(" Terminal Hi-Fi · Metadatos ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan));
    frame.render_widget(
        Paragraph::new(lines).block(block).wrap(Wrap { trim: true }),
        area,
    );
}

fn draw_progress_bar(frame: &mut Frame, app: &App, area: Rect) {
    let (pos, dur, vol_text, underruns) = if let Some(pb) = app.playback.as_ref() {
        let vol_pct = (pb.volume() * 100.0).round() as u32;
        let mute_str = if pb.is_muted() { " [MUTE]" } else { "" };
        let vol_label = format!("Vol: {vol_pct}% ({}){mute_str}", pb.volume_mode().label());
        (
            pb.position_secs(),
            pb.duration_secs(),
            vol_label,
            pb.underruns(),
        )
    } else {
        (0.0, None, String::from("Vol: --"), 0)
    };

    let ratio = match dur {
        Some(d) if d > 0.0 => (pos / d).clamp(0.0, 1.0),
        _ => 0.0,
    };

    let rg_text = match app.rg_analysis_progress() {
        Some(pct) => format!("{} (Analizando {pct}%)", app.opts.replay_gain_mode.label()),
        None => app.opts.replay_gain_mode.label().to_string(),
    };

    let label = format!(
        "{} / {}   |   {}   |   RG: {}   |   Underruns: {}",
        fmt_time(pos),
        dur.map(fmt_time).unwrap_or_else(|| "--:--".into()),
        vol_text,
        rg_text,
        underruns
    );

    let gauge = Gauge::default()
        .block(
            Block::default()
                .title(" Transporte ")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Blue)),
        )
        .gauge_style(Style::default().fg(Color::Cyan).bg(Color::Rgb(25, 30, 40)))
        .ratio(ratio)
        .label(label);

    frame.render_widget(gauge, area);
}

#[inline]
fn smooth_lerp_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> Color {
    let u = t.clamp(0.0, 1.0);
    let s = u * u * (3.0 - 2.0 * u);
    let r = (f32::from(a[0]) + (f32::from(b[0]) - f32::from(a[0])) * s).round() as u8;
    let g = (f32::from(a[1]) + (f32::from(b[1]) - f32::from(a[1])) * s).round() as u8;
    let bl = (f32::from(a[2]) + (f32::from(b[2]) - f32::from(a[2])) * s).round() as u8;
    Color::Rgb(r, g, bl)
}

/// Gradiente continuo suave y discreto (sin saltos bruscos de color) compartido
/// por los vúmetros estéreo y el espectro FFT.
#[inline]
fn hifi_soft_gradient(pos: f32) -> Color {
    const LOW: [u8; 3] = [62, 134, 132]; // Verde-azulado pizarra suave
    const MID: [u8; 3] = [94, 166, 140]; // Salvia templado
    const WARM: [u8; 3] = [166, 164, 116]; // Ámbar champán discreto
    const PEAK: [u8; 3] = [198, 132, 110]; // Coral cálido atenuado

    let x = pos.clamp(0.0, 1.0);
    if x < 0.55 {
        smooth_lerp_rgb(LOW, MID, x / 0.55)
    } else if x < 0.84 {
        smooth_lerp_rgb(MID, WARM, (x - 0.55) / 0.29)
    } else {
        smooth_lerp_rgb(WARM, PEAK, (x - 0.84) / 0.16)
    }
}

fn draw_vu_meters(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .title(" Vúmetro Estéreo Tiempo Real (RMS / Peak Hold dBFS) ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Rgb(78, 146, 134)));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.height < 2 || inner.width < 24 {
        return;
    }

    let meter = app.current_meter;
    let bar_width = (inner.width as usize).saturating_sub(26);

    let l_line = render_vu_line("L", meter.rms_db[0], app.peak_hold_db[0], bar_width);
    let r_line = render_vu_line("R", meter.rms_db[1], app.peak_hold_db[1], bar_width);

    let scale_line = Line::from(Span::styled(
        "      -60      -40      -24     -12    -6   -3  0 dB",
        Style::default().fg(Color::DarkGray),
    ));

    let lines = if inner.height >= 3 {
        vec![l_line, r_line, scale_line]
    } else {
        vec![l_line, r_line]
    };
    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_vu_line(ch: &str, rms_db: f32, peak_db: f32, bar_width: usize) -> Line<'static> {
    let rms_norm = ((rms_db + 60.0) / 60.0).clamp(0.0, 1.0);
    let peak_norm = ((peak_db + 60.0) / 60.0).clamp(0.0, 1.0);
    let rms_cols = (rms_norm * bar_width as f32).round() as usize;
    let peak_col =
        ((peak_norm * bar_width as f32).round() as usize).min(bar_width.saturating_sub(1));

    let mut spans = Vec::with_capacity(bar_width + 3);
    spans.push(Span::styled(
        format!(" {ch} ["),
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    ));

    let denom = bar_width.saturating_sub(1).max(1) as f32;
    for i in 0..bar_width {
        let frac = (i as f32) / denom;
        let color = hifi_soft_gradient(frac);

        if i == peak_col && peak_db > -59.5 {
            spans.push(Span::styled(
                "┃",
                Style::default().fg(Color::Rgb(210, 218, 226)),
            ));
        } else if i < rms_cols {
            spans.push(Span::styled("█", Style::default().fg(color)));
        } else {
            spans.push(Span::styled(
                "·",
                Style::default().fg(Color::Rgb(42, 48, 56)),
            ));
        }
    }

    spans.push(Span::styled(
        format!("] {:5.1} / {:5.1} dB", rms_db, peak_db),
        Style::default().fg(Color::Gray),
    ));

    Line::from(spans)
}

/// Remapea las 64 bandas del espectro FFT a un perfil horizontalmente simétrico
/// (`20 kHz ◄ 20 Hz ► 20 kHz`) con distribución proporcional exacta para anchos pares e impares.
fn sample_symmetric_spectrum(bands: &[f32], cols: usize) -> Vec<f32> {
    let mut sampled = vec![0.0_f32; cols];
    if cols == 0 || bands.is_empty() {
        return sampled;
    }

    let n = bands.len();
    let half = cols / 2;
    let radial_cols = cols.div_ceil(2);

    for r in 0..radial_cols {
        let val = if radial_cols <= n {
            let start = (r as f32) * (n as f32) / (radial_cols as f32);
            let end = ((r + 1) as f32) * (n as f32) / (radial_cols as f32);
            let b_start = (start.floor() as usize).min(n - 1);
            let b_end = (end.ceil() as usize).clamp(b_start + 1, n);

            let mut weighted_sum = 0.0_f32;
            let mut weight_total = 0.0_f32;
            let mut peak = 0.0_f32;
            for (b, &v) in bands.iter().enumerate().take(b_end).skip(b_start) {
                let overlap = (end.min((b + 1) as f32) - start.max(b as f32)).max(0.0);
                if overlap > 0.0 {
                    weighted_sum += v * overlap;
                    weight_total += overlap;
                    if v > peak {
                        peak = v;
                    }
                }
            }
            let mean = if weight_total > 0.0 {
                weighted_sum / weight_total
            } else {
                0.0
            };
            0.65 * peak + 0.35 * mean
        } else {
            let pos = (r as f32) * ((n - 1) as f32) / ((radial_cols - 1).max(1) as f32);
            let b0 = (pos.floor() as usize).min(n - 1);
            let b1 = (b0 + 1).min(n - 1);
            let t = pos - (b0 as f32);
            bands[b0] * (1.0 - t) + bands[b1] * t
        };

        if cols % 2 == 1 {
            if r == 0 {
                sampled[half] = val;
            } else {
                sampled[half - r] = val;
                sampled[half + r] = val;
            }
        } else {
            sampled[half - 1 - r] = val;
            sampled[half + r] = val;
        }
    }

    sampled
}

fn draw_spectrum(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .title(" Espectro FFT Simétrico (64 Bandas · 20 Hz ↔ 20 kHz) ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Rgb(84, 136, 154)));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let cols = inner.width as usize;
    let rows = inner.height as usize;
    const BLOCKS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

    let sampled = sample_symmetric_spectrum(&app.spectrum, cols);

    let row_denom = rows.saturating_sub(1).max(1) as f32;
    let mut lines = Vec::with_capacity(rows);
    for r in (0..rows).rev() {
        let row_floor = r as f32;
        let height_ratio = (r as f32) / row_denom;
        let color = hifi_soft_gradient(height_ratio);
        let mut spans = Vec::with_capacity(cols);
        for &val in &sampled {
            let level = val * (rows as f32);
            let frac = (level - row_floor).clamp(0.0, 1.0);
            let idx = (frac * 8.0).round() as usize;
            let ch = BLOCKS[idx.min(8)];
            spans.push(Span::styled(ch, Style::default().fg(color)));
        }
        lines.push(Line::from(spans));
    }

    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_signal_path(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .title(" Ruta de Señal (Signal Path) ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Yellow));

    let lines: Vec<Line<'_>> = if let Some(sp) = &app.current_signal_path {
        sp.stages
            .iter()
            .map(|st| {
                let (dot, color) = if st.lossless {
                    ("● ", Color::Green)
                } else {
                    ("◐ ", Color::Yellow)
                };
                Line::from(vec![
                    Span::styled(dot, Style::default().fg(color)),
                    Span::styled(
                        format!("{:<12} ", st.stage),
                        Style::default()
                            .fg(Color::White)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(st.detail.clone(), Style::default().fg(Color::Gray)),
                ])
            })
            .collect()
    } else {
        vec![Line::from(Span::styled(
            " Sin flujo activo",
            Style::default().fg(Color::DarkGray),
        ))]
    };

    frame.render_widget(
        Paragraph::new(lines).block(block).wrap(Wrap { trim: true }),
        area,
    );
}

fn draw_queue(frame: &mut Frame, app: &mut App, area: Rect) {
    let items: Vec<ListItem<'_>> = app
        .queue
        .iter()
        .enumerate()
        .map(|(i, entry)| {
            let is_playing = i == app.current_idx;
            let is_preloaded = app.preloaded_idx == Some(i);
            let is_selected = i == app.queue_selected;

            let prefix = if is_playing {
                "▶ "
            } else if is_preloaded {
                "↻ "
            } else if is_selected {
                "▸ "
            } else {
                "  "
            };
            let suffix = if is_preloaded { " [Gapless Listo]" } else { "" };
            let style = if is_playing {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else if is_preloaded {
                Style::default().fg(Color::Green)
            } else if is_selected {
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::Gray)
            };
            ListItem::new(Line::from(Span::styled(
                format!("{prefix}{:02}. {}{suffix}", i + 1, entry.display_label),
                style,
            )))
        })
        .collect();

    let title = if !app.queue.is_empty() && app.queue_selected != app.current_idx {
        format!(
            " Cola ({}/{} · ▸{:02}) · [↑/↓ Enter] · Gapless: {} ",
            app.current_idx + 1,
            app.queue.len(),
            app.queue_selected + 1,
            app.seen_gapless_transitions
        )
    } else {
        format!(
            " Cola ({}/{}) · [↑/↓ Enter] · Gapless: {} ",
            (app.current_idx + 1).min(app.queue.len()),
            app.queue.len(),
            app.seen_gapless_transitions
        )
    };
    let list = List::new(items)
        .block(
            Block::default()
                .title(title)
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::DarkGray)),
        )
        .highlight_style(
            Style::default()
                .bg(Color::Rgb(38, 52, 68))
                .add_modifier(Modifier::BOLD),
        );
    frame.render_stateful_widget(list, area, &mut app.queue_state);
}

fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    let mut status_spans = vec![Span::styled(
        " Estado: ",
        Style::default().fg(Color::DarkGray),
    )];
    if let Some(pct) = app.rg_analysis_progress() {
        status_spans.push(Span::styled(
            format!("[⟳ EBU R128 {pct}%] "),
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ));
    }
    status_spans.push(Span::styled(
        if app.library.line.is_empty() {
            app.status_message.clone()
        } else {
            app.library.line.clone()
        },
        Style::default().fg(Color::White),
    ));

    let lines = vec![
        Line::from(status_spans),
        Line::from(Span::styled(
            " [F2] Biblioteca · [Espacio] Pausa · [o] Abrir · [e] EQ · [↑/↓/Enter] Cola · [←/→] ±5s · [n/p] Sig/Ant · [+/-] Vol · [m] Mute · [b] Bit-Perfect · [r] RG · [t] Poll · [a] RG EBU · [q] Salir",
            Style::default().fg(Color::DarkGray),
        )),
    ];
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_browser_modal(frame: &mut Frame, app: &App, area: Rect) {
    let popup = if area.width < 64 || area.height < 18 {
        area
    } else {
        let w = ((u32::from(area.width) * 86) / 100).clamp(58, u32::from(area.width)) as u16;
        let h = ((u32::from(area.height) * 82) / 100).clamp(16, u32::from(area.height)) as u16;
        Rect {
            x: area.x + (area.width.saturating_sub(w)) / 2,
            y: area.y + (area.height.saturating_sub(h)) / 2,
            width: w,
            height: h,
        }
    };

    frame.render_widget(Clear, popup);

    let outer = Block::default()
        .title(" Explorador de Música · Terminal Hi-Fi ")
        .borders(Borders::ALL)
        .border_style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        );
    let inner = outer.inner(popup);
    frame.render_widget(outer, popup);

    if inner.width < 10 || inner.height < 6 {
        return;
    }

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Ruta actual + accesos rápidos / barra de búsqueda
            Constraint::Min(3),    // Lista navegable de carpetas y pistas
            Constraint::Length(2), // Controles del explorador
        ])
        .split(inner);

    let (dir_count, audio_count) = app.browser.counts();
    let path_label = match app.browser.current_dir() {
        Some(p) => p.display().to_string(),
        None => String::from("Unidades del sistema"),
    };

    let mut path_spans = vec![
        Span::styled(
            " Ruta: ",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(path_label, Style::default().fg(Color::White)),
        Span::styled(
            format!("  ({dir_count} carpetas · {audio_count} audio)"),
            Style::default().fg(Color::DarkGray),
        ),
    ];
    if !app.browser.active_filter().is_empty()
        && !matches!(app.browser.input_mode(), BrowserInputMode::Filter(_))
    {
        path_spans.push(Span::styled(
            format!("  [Filtro: {}]", app.browser.active_filter()),
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ));
    }

    let second_line = match app.browser.input_mode() {
        BrowserInputMode::Filter(buf) => Line::from(vec![
            Span::styled(
                " Filtrar (/): ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled(
                format!("{buf}█"),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "   [Enter] Aplicar · [Esc] Limpiar",
                Style::default().fg(Color::DarkGray),
            ),
        ]),
        BrowserInputMode::GotoPath(buf) => Line::from(vec![
            Span::styled(
                " Ir a ruta (g): ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled(
                format!("{buf}█"),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "   [Enter] Ir · [Esc] Cancelar",
                Style::default().fg(Color::DarkGray),
            ),
        ]),
        BrowserInputMode::Normal => {
            if let Some(err) = app.browser.error_msg() {
                Line::from(Span::styled(
                    format!(" ⚠ {err}"),
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ))
            } else {
                Line::from(Span::styled(
                    " [1] Música · [2] Escritorio · [3] Descargas · [4] Actual · [5] Unidades · [/] Filtrar · [g] Ir a ruta",
                    Style::default().fg(Color::Gray),
                ))
            }
        }
    };

    let header_block = Block::default()
        .borders(Borders::BOTTOM)
        .border_style(Style::default().fg(Color::DarkGray));
    frame.render_widget(
        Paragraph::new(vec![Line::from(path_spans), second_line]).block(header_block),
        sections[0],
    );

    let entries = app.browser.visible_entries();
    let items: Vec<ListItem<'_>> = if entries.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            "  (Carpeta sin subcarpetas ni archivos de audio soportados)",
            Style::default().fg(Color::DarkGray),
        )))]
    } else {
        entries
            .into_iter()
            .map(|entry| {
                let (icon, name_style) = match entry.kind {
                    BrowserEntryKind::ParentDir => (
                        "↩ ",
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(Modifier::BOLD),
                    ),
                    BrowserEntryKind::Drive => (
                        "▣ ",
                        Style::default()
                            .fg(Color::Magenta)
                            .add_modifier(Modifier::BOLD),
                    ),
                    BrowserEntryKind::Directory => (
                        "▸ ",
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    ),
                    BrowserEntryKind::AudioFile => ("♪ ", Style::default().fg(Color::White)),
                };
                ListItem::new(Line::from(vec![
                    Span::styled(icon, name_style),
                    Span::styled(entry.name.clone(), name_style),
                    Span::raw("  "),
                    Span::styled(entry.badge.clone(), Style::default().fg(Color::DarkGray)),
                ]))
            })
            .collect()
    };

    let list = List::new(items).highlight_symbol("▶ ").highlight_style(
        Style::default()
            .fg(Color::Black)
            .bg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    );
    let mut state = ListState::default().with_selected(app.browser.selected_index());
    frame.render_stateful_widget(list, sections[1], &mut state);

    let footer_block = Block::default()
        .borders(Borders::TOP)
        .border_style(Style::default().fg(Color::DarkGray));
    let close_hint = if app.queue.is_empty() {
        "[q] Salir"
    } else {
        "[o/Esc] Volver · [q] Salir"
    };
    let footer_line = Line::from(Span::styled(
        format!(
            " [↑/↓] Mover · [Enter] Abrir/Play · [p/Espacio] Play Carpeta · [e] Encolar · [←/Bksp] Subir · {close_hint}"
        ),
        Style::default().fg(Color::Gray),
    ));
    frame.render_widget(Paragraph::new(footer_line).block(footer_block), sections[2]);
}

fn fmt_time(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let mins = total / 60;
    let rem = total % 60;
    format!("{mins:02}:{rem:02}")
}

fn draw_eq(frame: &mut Frame, app: &App, area: Rect) {
    use audio_core::equalizer::HZ;
    let width = area.width.min(72);
    let height = area.height.min(20);
    let r = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, r);
    let status = if app.eq_enabled() {
        "Activo"
    } else if app.opts.bit_perfect {
        "Bit-Perfect · sin EQ"
    } else {
        "Apagado"
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(format!(" Ecualizador · 15 bandas · {status} "));
    let visible = usize::from(height.saturating_sub(5)).clamp(1, 15);
    let start = app.eq_band.saturating_sub(visible / 2).min(15 - visible);
    let mut lines = Vec::new();
    for (i, hz) in HZ.iter().enumerate().skip(start).take(visible) {
        let db = app.opts.equalizer.db[i];
        let selected = i == app.eq_band;
        let col = if selected {
            Color::LightCyan
        } else {
            Color::Gray
        };
        let mut bar = String::new();
        if width >= 48 {
            for i in -12..=12 {
                let pos = f64::from(i);
                bar.push(if pos == db.round() {
                    '●'
                } else if pos == 0. {
                    '│'
                } else if pos > db.min(0.) && pos < db.max(0.) {
                    '━'
                } else {
                    '─'
                });
            }
        }
        let marker = if selected { "▶" } else { " " };
        lines.push(Line::from(Span::styled(
            format!(" {marker} {hz:5} Hz  {db:+3} dB  {bar}"),
            Style::default().fg(col),
        )));
    }
    lines.push(Line::from(" ←/→ Banda   ↑/↓ ±0.5 dB"));
    lines.push(Line::from(" X Activar/apagar   0 Plano"));
    lines.push(Line::from(" E/Esc Cerrar"));
    frame.render_widget(Paragraph::new(lines).block(block), r);
}

#[cfg(test)]
mod tests {
    use audio_core::SPECTRUM_BANDS;

    use super::*;

    #[test]
    fn symmetric_spectrum_is_exact_mirror_across_even_and_odd_widths() {
        let mut bands = [0.0_f32; SPECTRUM_BANDS];
        for (i, slot) in bands.iter_mut().enumerate() {
            *slot = ((i + 1) as f32) / (SPECTRUM_BANDS as f32);
        }

        for cols in [1, 2, 31, 50, 64, 81, 128, 160] {
            let sampled = sample_symmetric_spectrum(&bands, cols);
            assert_eq!(sampled.len(), cols);
            for x in 0..cols {
                assert!(
                    (sampled[x] - sampled[cols - 1 - x]).abs() < 1e-6,
                    "asimetría detectada para cols={cols} en x={x}"
                );
            }
        }

        // Para 128 columnas (64 por mitad), debe reflejar 1:1 las 64 bandas [b63..b0, b0..b63].
        let full = sample_symmetric_spectrum(&bands, 128);
        for i in 0..SPECTRUM_BANDS {
            assert!((full[63 - i] - bands[i]).abs() < 1e-6);
            assert!((full[64 + i] - bands[i]).abs() < 1e-6);
        }
    }
}
