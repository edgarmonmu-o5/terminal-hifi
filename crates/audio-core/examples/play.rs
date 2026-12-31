//! Utilidad CLI de reproducción directa en terminal para **Terminal Hi-Fi**.
//!
//! Uso:
//!   play [--list-devices] [--device <id-o-nombre>] [--polling] [--dsp]
//!        [--replaygain <off|track|album>] [--preamp <dB>] [--analyze-rg]
//!        [--fallback-resample] [--dsd-pcm] [--no-input] <archivo>...
//!
//! Controles interactivos en terminal:
//!   [Espacio] Pausa / Reanudar  |  [←/→] -5s / +5s  |  [n] Siguiente  |  [q/Esc] Salir

use std::env;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use audio_core::{
    DsdPreference, METER_FLOOR_DB, MeterFrame, PlaybackOptions, Player, ReplayGainMode,
    ReplayGainTags, SignalPathInfo, TrackMetadata, WasapiTimingMode, analyze_track_replaygain,
};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};

#[cfg(feature = "rt-alloc-check")]
#[global_allocator]
static ALLOC_DISABLER: audio_core::AllocDisabler = audio_core::AllocDisabler;

struct RawModeGuard(bool);

impl RawModeGuard {
    fn enter(enabled: bool) -> Self {
        if enabled && enable_raw_mode().is_ok() {
            Self(true)
        } else {
            Self(false)
        }
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        if self.0 {
            let _ = disable_raw_mode();
        }
    }
}

fn main() -> ExitCode {
    env_logger::init();

    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(msg) => {
            eprintln!("Error: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<bool, String> {
    let mut args = env::args().skip(1);
    let mut list_devices = false;
    let mut analyze_rg = false;
    let mut no_input = false;
    let mut max_seconds: Option<f64> = None;
    let mut opts = PlaybackOptions::default();
    let mut files: Vec<PathBuf> = Vec::new();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--list-devices" => list_devices = true,
            "--device" => {
                let val = args
                    .next()
                    .ok_or_else(|| "falta el valor para --device".to_string())?;
                opts.device = Some(val);
            }
            "--polling" => opts.wasapi_timing = WasapiTimingMode::Polling,
            "--dsp" => {
                opts.bit_perfect = false;
                opts.allow_resample_fallback = true;
            }
            "--fallback-resample" => opts.allow_resample_fallback = true,
            "--dsd-pcm" => {
                opts.dsd_preference = DsdPreference::PcmOnly {
                    target_rate: 88_200,
                };
            }
            "--replaygain" => {
                let val = args
                    .next()
                    .ok_or_else(|| "falta el modo para --replaygain (off|track|album)".to_string())?;
                opts.replay_gain_mode = match val.to_ascii_lowercase().as_str() {
                    "off" => ReplayGainMode::Off,
                    "track" => ReplayGainMode::Track,
                    "album" => ReplayGainMode::Album,
                    other => {
                        return Err(format!(
                            "modo ReplayGain inválido '{other}' (usa off, track o album)"
                        ));
                    }
                };
                if opts.replay_gain_mode != ReplayGainMode::Off {
                    opts.bit_perfect = false;
                }
            }
            "--preamp" => {
                let val = args
                    .next()
                    .ok_or_else(|| "falta el valor numérico en dB para --preamp".to_string())?;
                opts.preamp_db = val
                    .parse::<f32>()
                    .map_err(|_| format!("valor inválido para --preamp: {val}"))?;
            }
            "--analyze-rg" => analyze_rg = true,
            "--no-input" => no_input = true,
            "--max-seconds" => {
                let val = args
                    .next()
                    .ok_or_else(|| "falta el valor en segundos para --max-seconds".to_string())?;
                max_seconds = Some(
                    val.parse::<f64>()
                        .map_err(|_| format!("valor inválido para --max-seconds: {val}"))?,
                );
            }
            "-h" | "--help" => {
                print_usage();
                return Ok(true);
            }
            other if other.starts_with("--") => {
                return Err(format!("opción desconocida: {other}"));
            }
            path => files.push(PathBuf::from(path)),
        }
    }

    let mut player = Player::with_default_backend().map_err(|e| e.to_string())?;

    if list_devices {
        let devices = player.list_devices().map_err(|e| e.to_string())?;
        println!("Dispositivos de salida ({}):", player.backend_name());
        if devices.is_empty() {
            println!("  (no se encontraron dispositivos de reproducción activos)");
        } else {
            for dev in devices {
                let mark = if dev.is_default { "*" } else { " " };
                println!("  [{mark}] {} (id: {})", dev.name, dev.id);
            }
        }
        if files.is_empty() {
            return Ok(true);
        }
    }

    if files.is_empty() {
        print_usage();
        return Err("debes indicar al menos un archivo de audio o usar --list-devices".into());
    }

    let interactive = !no_input && io::stdin().is_terminal() && io::stdout().is_terminal();
    if interactive {
        println!(
            "Controles: [Espacio] Pausa/Reanudar | [←/→] -5s/+5s | [n] Siguiente | [q/Esc] Salir"
        );
    }

    let mut all_ok = true;
    let mut idx = 0usize;
    let mut quit_requested = false;

    while idx < files.len() && !quit_requested {
        let path = files[idx].clone();
        println!("\nArchivo: {}", path.display());

        let analyzed_rg = if analyze_rg {
            print!("Analizando sonoridad EBU R128...");
            let _ = io::stdout().flush();
            match analyze_track_replaygain(&path) {
                Ok(rg) => {
                    println!(
                        " {:.2} LUFS (Gain {:+.2} dB, True Peak {:.4})",
                        rg.loudness_lufs, rg.track_gain_db, rg.track_peak
                    );
                    Some(ReplayGainTags {
                        track_gain_db: Some(rg.track_gain_db),
                        track_peak: Some(rg.track_peak),
                        album_gain_db: None,
                        album_peak: None,
                    })
                }
                Err(err) => {
                    println!(" omitido ({err})");
                    None
                }
            }
        } else {
            None
        };

        match player.play_file(&path, &opts) {
            Ok(mut playback) => {
                if let Some(tags) = analyzed_rg {
                    playback.update_replay_gain_tags(tags);
                }

                // Precargar la siguiente pista para transición True Gapless.
                let mut preloaded_idx = if idx + 1 < files.len() {
                    playback.preload_next(files[idx + 1].clone());
                    Some(idx + 1)
                } else {
                    None
                };

                print_track_banner(
                    &playback.current_path(),
                    &playback.metadata(),
                    &playback.signal_path(),
                    playback.negotiated().buffer_frames,
                    false,
                );

                let mut seen_transitions = playback.gapless_transitions();
                let mut last_meter = MeterFrame {
                    rms_db: [METER_FLOOR_DB, METER_FLOOR_DB],
                    peak_db: [METER_FLOOR_DB, METER_FLOOR_DB],
                };
                let mut skip_track = false;

                {
                    let _raw_guard = RawModeGuard::enter(interactive);

                    while !playback.is_finished() && !quit_requested && !skip_track {
                        // Detectar si `thfi-decode` realizó una transición Gapless real sin cerrar WASAPI.
                        let cur_transitions = playback.gapless_transitions();
                        if cur_transitions > seen_transitions {
                            seen_transitions = cur_transitions;
                            if let Some(next_i) = preloaded_idx {
                                idx = next_i;
                                preloaded_idx = if idx + 1 < files.len() {
                                    playback.preload_next(files[idx + 1].clone());
                                    Some(idx + 1)
                                } else {
                                    None
                                };
                            }
                            print!("\r\n");
                            print_track_banner(
                                &playback.current_path(),
                                &playback.metadata(),
                                &playback.signal_path(),
                                playback.negotiated().buffer_frames,
                                true,
                            );
                        }

                        if interactive {
                            while event::poll(Duration::from_millis(0)).unwrap_or(false) {
                                if let Ok(Event::Key(key)) = event::read()
                                    && key.kind == KeyEventKind::Press
                                {
                                    match key.code {
                                        KeyCode::Char(' ') => {
                                            playback.toggle_pause();
                                        }
                                        KeyCode::Left => {
                                            playback.seek_relative(-5.0);
                                        }
                                        KeyCode::Right => {
                                            playback.seek_relative(5.0);
                                        }
                                        KeyCode::Char('n') | KeyCode::Char('N') => {
                                            skip_track = true;
                                        }
                                        KeyCode::Char('q')
                                        | KeyCode::Char('Q')
                                        | KeyCode::Esc => {
                                            quit_requested = true;
                                        }
                                        KeyCode::Char('c')
                                            if key.modifiers.contains(KeyModifiers::CONTROL) =>
                                        {
                                            quit_requested = true;
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }

                        if let Some(m) = playback.latest_meter() {
                            last_meter = m;
                        }
                        let pos = playback.position_secs();
                        if max_seconds.is_some_and(|limit| pos >= limit) {
                            quit_requested = true;
                        }
                        let total = playback.duration_secs();
                        let state_tag = if playback.is_paused() {
                            "PAUSA"
                        } else {
                            "PLAY "
                        };
                        print!(
                            "\r[{state_tag}] [{} / {}] L rms {:6.1} pk {:6.1} | R rms {:6.1} pk {:6.1}   ",
                            fmt_time(pos),
                            total.map(fmt_time).unwrap_or_else(|| "--:--".into()),
                            last_meter.rms_db[0],
                            last_meter.peak_db[0],
                            last_meter.rms_db[1],
                            last_meter.peak_db[1],
                        );
                        let _ = io::stdout().flush();
                        thread::sleep(Duration::from_millis(50));
                    }
                }

                if let Some(m) = playback.latest_meter() {
                    last_meter = m;
                }
                let pos = playback.position_secs();
                let total = playback.duration_secs();
                let underruns = playback.underruns();
                let lost = playback.device_lost();
                let pending_switch = playback.take_pending_rate_switch_track();

                println!(
                    "\r[FIN  ] [{} / {}] L rms {:6.1} pk {:6.1} | R rms {:6.1} pk {:6.1}   ",
                    fmt_time(pos),
                    total.map(fmt_time).unwrap_or_else(|| "--:--".into()),
                    last_meter.rms_db[0],
                    last_meter.peak_db[0],
                    last_meter.rms_db[1],
                    last_meter.peak_db[1],
                );

                if let Err(err) = playback.stop() {
                    eprintln!("Error durante la reproducción: {err}");
                    all_ok = false;
                } else if lost {
                    eprintln!("Aviso: el dispositivo de salida se desconectó durante la reproducción.");
                    all_ok = false;
                } else {
                    println!("Finalizado — underruns: {underruns}");
                }

                if pending_switch.is_some() {
                    println!("Cambio de frecuencia detectado: reabriendo WASAPI Exclusivo...");
                }
            }
            Err(err) => {
                eprintln!("Error al reproducir '{}': {err}", path.display());
                all_ok = false;
            }
        }

        idx += 1;
    }

    Ok(all_ok)
}

fn print_track_banner(
    path: &Path,
    meta: &TrackMetadata,
    sp: &SignalPathInfo,
    buffer_frames: u32,
    is_gapless_continuation: bool,
) {
    if is_gapless_continuation {
        println!(
            "--- Transición True Gapless (sin reabrir WASAPI Exclusivo): {} ---",
            path.display()
        );
    }
    let title = meta.display_title(path);
    let artist = meta.display_artist();
    let album = meta.display_album();
    let mut extras = Vec::new();
    if let Some(y) = meta.year {
        extras.push(format!("{y}"));
    }
    if let Some(g) = &meta.genre {
        extras.push(g.clone());
    }
    if let Some(tn) = meta.track_number {
        extras.push(format!("Pista #{tn}"));
    }
    if let Some(kbps) = meta.bitrate_kbps {
        extras.push(format!("{kbps} kbps"));
    }
    if let Some(tg) = meta.replay_gain.track_gain_db {
        extras.push(format!("RG Pista {tg:+.2} dB"));
    }

    println!("Metadatos: {title} — {artist} | Álbum: {album}");
    if !extras.is_empty() {
        println!("Detalles:  {}", extras.join(" · "));
    }
    println!(
        "WASAPI Exclusivo ({}): {} Hz / {:?} (válidos {} bits) — bit-perfect: {} — buffer {} frames [{}]",
        sp.timing_mode.label(),
        sp.output_sample_rate,
        sp.output_container,
        sp.output_container.valid_bits(),
        if sp.bit_perfect_verified { "sí" } else { "no" },
        buffer_frames,
        sp.output_device_name
    );
    println!("Ruta de señal:");
    for stage in &sp.stages {
        let icon = if stage.lossless { "●" } else { "◐" };
        println!("  {icon} {:<13} {}", stage.stage, stage.detail);
    }
}

fn fmt_time(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let mins = total / 60;
    let rem = total % 60;
    format!("{mins:02}:{rem:02}")
}

fn print_usage() {
    println!(
        "Uso: play [--list-devices] [--device <id-o-nombre>] [--polling] [--dsp] \
         [--replaygain <off|track|album>] [--preamp <dB>] [--analyze-rg] \
         [--fallback-resample] [--dsd-pcm] [--no-input] <archivo>..."
    );
}
