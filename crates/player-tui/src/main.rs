//! Binario principal **Terminal Hi-Fi** (`terminal-hifi`):
//! reproductor de audio Hi-Fi en terminal con `ratatui` + `crossterm` sobre `audio-core`.

mod ui;

use std::env;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use audio_core::{DsdPreference, Player, ReplayGainMode, WasapiTimingMode};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::SetTitle;

use player_tui::app::App;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("Error: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    if env::args().nth(1).as_deref() == Some("--remote") {
        let result = player_tui::ipc::send(env::args().skip(2).collect::<Vec<_>>().join(" "))
            .map_err(|e| e.to_string())?;
        println!("{result}");
        return Ok(());
    }
    let mut args = env::args().skip(1);
    let mut list_devices = false;
    let cfg = player_tui::config::Config::read().map_err(|e| e.to_string())?;
    let mut opts = cfg.options();
    let mut inputs: Vec<PathBuf> = Vec::new();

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
                let val = args.next().ok_or_else(|| {
                    "falta el modo para --replaygain (off|track|album)".to_string()
                })?;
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
                    .ok_or_else(|| "falta el valor en dB para --preamp".to_string())?;
                opts.preamp_db = val
                    .parse::<f32>()
                    .map_err(|_| format!("valor inválido para --preamp: {val}"))?;
            }
            "-h" | "--help" => {
                print_help();
                return Ok(());
            }
            other if other.starts_with("--") => {
                return Err(format!("opción desconocida: {other}"));
            }
            path => inputs.push(PathBuf::from(path)),
        }
    }

    let player = Player::with_default_backend().map_err(|e| e.to_string())?;

    if list_devices {
        let devices = player.list_devices().map_err(|e| e.to_string())?;
        println!("Dispositivos de salida ({}):", player.backend_name());
        for dev in devices {
            let mark = if dev.is_default { "*" } else { " " };
            println!("  [{mark}] {} (id: {})", dev.name, dev.id);
        }
        if inputs.is_empty() {
            return Ok(());
        }
    }

    let had_cli_inputs = !inputs.is_empty();
    let mut app = App::new(player, opts, inputs);
    app.attach(cfg, !had_cli_inputs)
        .map_err(|e| e.to_string())?;
    if had_cli_inputs && app.queue.is_empty() {
        app.status_message = String::from(
            "No se encontró audio en la ruta indicada — elige una carpeta o archivo aquí",
        );
    }

    // Instalar hook de pánico para restaurar siempre la terminal si algo falla.
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        ratatui::restore();
        prev_hook(info);
    }));

    let mut terminal = ratatui::init();
    #[cfg(windows)]
    app.attach_system(Some(unsafe {
        windows_sys::Win32::System::Console::GetConsoleWindow()
    }));
    #[cfg(not(windows))]
    app.attach_system(None);
    let _ = execute!(io::stdout(), SetTitle("Terminal Hi-Fi"));
    if !app.queue.is_empty() {
        app.start_track(app.current_idx);
    }

    let loop_res = run_tui_loop(&mut terminal, &mut app);

    app.shutdown();
    ratatui::restore();
    loop_res
}

fn run_tui_loop(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> Result<(), String> {
    let tick_rate = Duration::from_millis(16); // ~60 FPS para vúmetro y espectro FFT

    let mut overlay = player_tui::cover::Overlay::default();
    while !app.should_quit {
        let frame_start = Instant::now();
        app.tick();
        let mut area = None;
        terminal
            .draw(|frame| area = ui::draw(frame, app))
            .map_err(|e| format!("error dibujando la terminal: {e}"))?;

        overlay.draw(&app.cover, area);
        let wait = tick_rate.saturating_sub(frame_start.elapsed());
        if event::poll(wait).map_err(|e| format!("error leyendo eventos: {e}"))? {
            loop {
                if let Event::Key(key) =
                    event::read().map_err(|e| format!("error de teclado: {e}"))?
                    && key.kind == KeyEventKind::Press
                {
                    if matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
                        && key.modifiers.contains(KeyModifiers::CONTROL)
                    {
                        app.should_quit = true;
                    } else if app.library.open {
                        match key.code {
                            KeyCode::Esc => app.library.open = false,
                            KeyCode::Enter => app.submit(),
                            KeyCode::Up => app.library.move_by(-1),
                            KeyCode::Down => app.library.move_by(1),
                            KeyCode::PageUp => app.library.move_by(-10),
                            KeyCode::PageDown => app.library.move_by(10),
                            KeyCode::Char(c) => app.library.type_char(c),
                            KeyCode::Backspace => app.library.type_char('\x08'),
                            _ => {}
                        }
                    } else if key.code == KeyCode::F(2) {
                        app.open_library();
                    } else if app.browser.is_open() {
                        app.handle_browser_key(key);
                    } else {
                        match key.code {
                            KeyCode::Char('l' | 'L') => app.open_library(),
                            KeyCode::Char('e' | 'E') => app.eq_open = !app.eq_open,
                            KeyCode::Esc if app.eq_open => app.eq_open = false,
                            KeyCode::Left if app.eq_open => app.select_band(-1),
                            KeyCode::Right if app.eq_open => app.select_band(1),
                            KeyCode::Up if app.eq_open => app.change_band(1),
                            KeyCode::Down if app.eq_open => app.change_band(-1),
                            KeyCode::Char('0') if app.eq_open => app.reset_eq(),
                            KeyCode::Char('x' | 'X') if app.eq_open => app.toggle_eq(),
                            KeyCode::Char(' ') => app.toggle_pause(),
                            KeyCode::Left => app.seek_relative(-5.0),
                            KeyCode::Right => app.seek_relative(5.0),
                            KeyCode::Up | KeyCode::Char('k') | KeyCode::Char('K') => {
                                app.queue_move_up()
                            }
                            KeyCode::Down | KeyCode::Char('j') | KeyCode::Char('J') => {
                                app.queue_move_down()
                            }
                            KeyCode::PageUp => app.queue_page_up(),
                            KeyCode::PageDown => app.queue_page_down(),
                            KeyCode::Home => app.queue_home(),
                            KeyCode::End => app.queue_end(),
                            KeyCode::Enter => app.play_selected_queue_track(),
                            KeyCode::Char('n') | KeyCode::Char('N') => app.next_track(),
                            KeyCode::Char('p') | KeyCode::Char('P') => app.prev_track(),
                            KeyCode::Char('+') | KeyCode::Char('=') => app.adjust_volume(0.05),
                            KeyCode::Char('-') => app.adjust_volume(-0.05),
                            KeyCode::Char('m') | KeyCode::Char('M') => app.toggle_mute(),
                            KeyCode::Char('b') | KeyCode::Char('B') => app.toggle_bit_perfect(),
                            KeyCode::Char('r') | KeyCode::Char('R') => app.cycle_replay_gain(),
                            KeyCode::Char('t') | KeyCode::Char('T') => app.toggle_wasapi_timing(),
                            KeyCode::Char('a') | KeyCode::Char('A') => {
                                app.analyze_current_replaygain()
                            }
                            KeyCode::Char('o') | KeyCode::Char('O') | KeyCode::Tab => {
                                app.toggle_browser()
                            }
                            KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc => {
                                app.should_quit = true
                            }
                            _ => {}
                        }
                    }
                }
                if app.should_quit
                    || !event::poll(Duration::ZERO)
                        .map_err(|e| format!("error leyendo eventos: {e}"))?
                {
                    break;
                }
            }
        }
    }

    Ok(())
}

fn print_help() {
    println!(
        "Terminal Hi-Fi — Reproductor audiófilo bit-perfect en terminal (Rust + C++17)\n\n\
         Uso:\n  \
           terminal-hifi [OPCIONES] [archivos-o-carpetas]...\n  \
           (Si no indicas rutas, se abre directamente el Explorador de Música en terminal)\n\n\
         Opciones:\n  \
           --list-devices               Lista los dispositivos WASAPI/ALSA y sus IDs\n  \
           --device <id-o-nombre>       Selecciona el DAC por device_id o subcadena del nombre\n  \
           --polling                    Usa WASAPI PollingExclusive en lugar de EventsExclusive\n  \
           --dsp                        Inicia en modo DSP 64-bit C++ (TPDF dither / ReplayGain / Rubato)\n  \
           --fallback-resample          Permite remuestreo Sinc en exclusivo si el DAC rechaza la tasa\n  \
           --replaygain <off|track|album> Configura ReplayGain 2.0 (EBU R128)\n  \
           --preamp <dB>                Preamplificador ReplayGain [-15.0 .. +15.0] en pasos de 0.5 dB\n  \
           --dsd-pcm                    Fuerza decimación FIR C++ DSD→PCM (88.2 kHz) para archivos .dsf / .dff\n  \
           -h, --help                   Muestra esta ayuda\n\n\
         Atajos durante la reproducción:\n  \
           [F2] Biblioteca | [Espacio] Pausa/Reanudar | [o/Tab] Abrir Explorador | [↑/↓ + Enter] Navegar/Reproducir Cola\n  \
           [←/→] -5s/+5s | [n/p] Sig/Ant | [+/-] Volumen | [m] Silenciar (PCM o DoP) | [b] Bit-Perfect/DSP\n  \
           [e] Ecualizador de 15 bandas | [r] ReplayGain | [t] Events/Polling | [a] Analizar ReplayGain EBU R128 | [q/Esc] Salir"
    );
}
