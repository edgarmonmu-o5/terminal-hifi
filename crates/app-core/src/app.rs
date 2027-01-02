//! Estado de aplicación, cola Gapless y manejo de eventos de teclado para **Terminal Hi-Fi**.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};

use audio_core::{
    METER_FLOOR_DB, MeterFrame, Playback, PlaybackOptions, Player, ReplayGainMode, ReplayGainTags,
    SPECTRUM_BANDS, SignalPathInfo, TrackLoudness, TrackMetadata,
    analyze_track_replaygain_cancellable,
};
use crossterm::event::KeyEvent;
use ratatui::widgets::ListState;

use crate::browser::{BrowserAction, FileBrowser, collect_audio_files};
use crate::cover::CoverState;

/// Entrada de la cola de reproducción con metadatos ligeros cacheados para la lista.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct QueueEntry {
    pub source: audio_core::Source,
    pub track: i64,
    pub album: i64,
    pub disc: u32,
    pub path: PathBuf,
    pub display_label: String,
    #[serde(skip)]
    pub analyzed_rg: Option<ReplayGainTags>,
}

/// Trabajo asíncrono de análisis EBU R128 en ejecución en el hilo `"thfi-rg"`.
struct RgAnalysisJob {
    track_idx: usize,
    track_label: String,
    base_rg: ReplayGainTags,
    cancel: Arc<AtomicBool>,
    progress_pct: Arc<AtomicU8>,
    rx: mpsc::Receiver<audio_core::Result<Option<TrackLoudness>>>,
    handle: Option<JoinHandle<()>>,
}

/// Estado reactivo de la TUI.
pub struct App {
    pub(crate) queue_revision: u64,
    #[cfg(windows)]
    pub(crate) output: crate::output::Output,
    pub(crate) listening: crate::stats::Listening,
    pub presence: crate::social::Presence,
    pub system: crate::system::System,
    pub state: crate::queue::State,
    pub library: crate::library::Panel,
    pub player: Player,
    pub opts: PlaybackOptions,
    pub eq_open: bool,
    pub eq_band: usize,
    pub queue: Vec<QueueEntry>,
    pub current_idx: usize,
    pub queue_selected: usize,
    pub queue_state: ListState,
    pub playback: Option<Playback>,
    pub current_meta: TrackMetadata,
    pub current_signal_path: Option<SignalPathInfo>,
    pub current_meter: MeterFrame,
    pub peak_hold_db: [f32; 2],
    pub spectrum: [f32; SPECTRUM_BANDS],
    pub preloaded_idx: Option<usize>,
    pub seen_gapless_transitions: u64,
    pub status_message: String,
    pub should_quit: bool,
    pub cover: CoverState,
    pub browser: FileBrowser,
    rg_job: Option<RgAnalysisJob>,
}

impl App {
    /// Inicializa la aplicación con rutas opcionales; si no se pasan archivos, abre el explorador.
    pub fn new(player: Player, opts: PlaybackOptions, inputs: Vec<PathBuf>) -> Self {
        let initial_hint = inputs.first().cloned();
        let mut expanded = Vec::new();
        for p in inputs {
            collect_audio_files(&p, &mut expanded);
        }

        let queue = build_queue_entries(expanded);
        let open_browser = queue.is_empty();
        let browser = if opts.system_output {
            FileBrowser::empty()
        } else {
            FileBrowser::new(open_browser, initial_hint.as_deref())
        };
        let status_message = if open_browser {
            String::from(
                "Explorador abierto: elige un archivo [Enter] o reproduce una carpeta completa [p]",
            )
        } else {
            String::from("Listo")
        };

        let mut queue_state = ListState::default();
        if !queue.is_empty() {
            queue_state.select(Some(0));
        }

        Self {
            #[cfg(windows)]
            output: Default::default(),
            queue_revision: 0,
            presence: Default::default(),
            listening: Default::default(),
            system: Default::default(),
            state: Default::default(),
            library: Default::default(),
            player,
            opts,
            eq_open: false,
            eq_band: 8,
            queue,
            current_idx: 0,
            queue_selected: 0,
            queue_state,
            playback: None,
            current_meta: TrackMetadata::default(),
            current_signal_path: None,
            current_meter: MeterFrame {
                rms_db: [METER_FLOOR_DB, METER_FLOOR_DB],
                peak_db: [METER_FLOOR_DB, METER_FLOOR_DB],
            },
            peak_hold_db: [METER_FLOOR_DB, METER_FLOOR_DB],
            spectrum: [0.0; SPECTRUM_BANDS],
            preloaded_idx: None,
            seen_gapless_transitions: 0,
            status_message,
            should_quit: false,
            cover: CoverState::new(),
            browser,
            rg_job: None,
        }
    }

    /// Abre o cierra el explorador de música en cualquier momento (`o` / `Tab`).
    pub fn toggle_browser(&mut self) {
        if self.browser.is_open() {
            if !self.queue.is_empty() {
                self.browser.close();
            }
        } else {
            let current_parent = self
                .queue
                .get(self.current_idx)
                .and_then(|e| e.path.parent())
                .map(std::path::Path::to_path_buf);
            self.browser.open_at(current_parent);
        }
    }

    /// Procesa una tecla dirigida al modal del explorador de archivos/carpetas.
    pub fn handle_browser_key(&mut self, key: KeyEvent) {
        match self.browser.handle_key(key, self.queue.is_empty()) {
            BrowserAction::None => {}
            BrowserAction::PlaySingle(path) => {
                self.replace_queue_and_play(vec![path], 0);
            }
            BrowserAction::PlayCollection {
                paths,
                start_idx,
                label,
            } => {
                let count = paths.len();
                self.replace_queue_and_play(paths, start_idx);
                if self.playback.is_some() {
                    self.status_message = format!(
                        "Reproduciendo '{label}' ({count} pistas) · {}",
                        self.status_message
                    );
                }
            }
            BrowserAction::Enqueue { paths, label } => {
                self.enqueue_paths(paths, &label);
            }
            BrowserAction::Close => {
                self.browser.close();
            }
            BrowserAction::QuitApp => {
                self.should_quit = true;
            }
        }
    }

    /// Reemplaza la cola actual por `paths`, cierra el explorador e inicia en `start_idx`.
    pub fn replace_queue_and_play(&mut self, paths: Vec<PathBuf>, start_idx: usize) {
        let new_queue = build_queue_entries(paths);
        if new_queue.is_empty() {
            self.status_message = String::from("No se encontraron archivos de audio soportados");
            return;
        }
        self.cancel_replaygain_job();
        if self.playback.is_some() {
            self.remember();
        }
        self.state.retired = None;
        self.current_idx = start_idx.min(new_queue.len() - 1);
        self.queue = new_queue;
        self.state.order.clear();
        self.mix_from(0);
        self.queue_state = ListState::default();
        self.browser.close();
        let idx = start_idx.min(self.queue.len() - 1);
        self.start_track(idx);
    }

    pub(crate) fn sync_queue_state(&mut self) {
        if self.queue.is_empty() {
            self.queue_selected = 0;
            self.queue_state.select(None);
        } else {
            self.queue_selected = self.queue_selected.min(self.queue.len() - 1);
            self.queue_state.select(Some(self.queue_selected));
        }
    }

    /// Añade `paths` al final de la cola Gapless sin interrumpir la pista actual.
    pub fn enqueue_paths(&mut self, paths: Vec<PathBuf>, label: &str) {
        let new_entries = build_queue_entries(paths);
        if new_entries.is_empty() {
            return;
        }
        let added = new_entries.len();
        let first_new_idx = self.queue.len();
        self.queue.extend(new_entries);
        self.assign_ids();

        if self.playback.as_ref().is_none_or(Playback::is_finished) {
            self.browser.close();
            self.start_track(first_new_idx);
        } else {
            if let Some(pb) = self.playback.as_ref() {
                pb.replace_sequence(self.future());
                self.preloaded_idx = Some(self.current_idx + 1);
            }
            self.sync_queue_state();
            self.status_message = format!(
                "Encoladas {added} pista(s) de '{label}' (total en cola: {})",
                self.queue.len()
            );
        }
    }

    /// Devuelve el porcentaje (`0..=100`) si hay un análisis EBU R128 corriendo en segundo plano.
    pub fn rg_analysis_progress(&self) -> Option<u8> {
        self.rg_job
            .as_ref()
            .map(|job| job.progress_pct.load(Ordering::Relaxed))
    }

    /// Inicia la reproducción de la pista en `index`.
    pub fn start_track(&mut self, index: usize) {
        self.count_audio(true);
        self.play_current(index);
    }
    pub(crate) fn windows_endpoint(&self) -> bool {
        self.opts.system_output
            && !self
                .opts
                .device
                .as_deref()
                .is_some_and(|d| d.starts_with("asio:"))
    }
    pub(crate) fn play_current(&mut self, index: usize) {
        #[cfg(windows)]
        self.cancel_retry();
        if let Some(pb) = self.playback.take() {
            let _ = pb.stop();
        }
        if index >= self.queue.len() {
            self.status_message = String::from("Cola finalizada");
            return;
        }

        self.assign_ids();
        if self.current_idx != index {
            self.remember();
        }
        self.current_idx = index;
        self.retire();
        let index = self.current_idx;
        self.queue_selected = index;
        self.sync_queue_state();
        let path = self.queue[index].path.clone();
        self.current_meta = TrackMetadata::default();
        self.cover.request_for_path(path.clone());

        // El decodificador recibe la cola antes del primer read, incluso con pistas
        // más cortas que el prellenado inicial.
        self.opts.source = Some(self.queue[index].source.clone());
        self.opts.sequence = self.future();
        let mut opened = self.player.play_file(&path, &self.opts);
        let output_failed = |r: &audio_core::Result<Playback>| {
            matches!(
                r,
                Err(audio_core::AudioError::UnsupportedFormat { .. }
                    | audio_core::AudioError::DeviceInUse
                    | audio_core::AudioError::ExclusiveNotAllowed
                    | audio_core::AudioError::Backend(_)
                    | audio_core::AudioError::DeviceNotFound(_)
                    | audio_core::AudioError::StreamFailed(_))
            )
        };
        if self.windows_endpoint() && self.opts.bit_perfect && output_failed(&opened) {
            self.opts.bit_perfect = false;
            self.opts.allow_resample_fallback = true;
            opened = self.player.play_file(&path, &self.opts);
        }
        #[cfg(windows)]
        if output_failed(&opened) {
            self.retry_output();
        }
        self.opts.source = None;
        self.opts.sequence.clear();
        self.opts.start_seconds = 0.0;
        self.opts.start_paused = false;
        match opened {
            Ok(mut pb) => {
                self.current_meta = pb.metadata();
                if let Some(cached_rg) = self.queue[index].analyzed_rg {
                    self.current_meta.replay_gain = cached_rg;
                    pb.update_replay_gain_tags(cached_rg);
                }
                self.current_signal_path = Some(pb.signal_path());
                self.seen_gapless_transitions = 0;
                self.preloaded_idx = (index + 1 < self.queue.len()).then_some(index + 1);

                let neg = pb.negotiated();
                self.status_message = format!(
                    "{} · {} Hz · {:?} · buffer {} frames",
                    if self.windows_endpoint() && !neg.exclusive {
                        "WASAPI compartido"
                    } else if neg.device_name.starts_with("ASIO · ") {
                        &neg.device_name
                    } else {
                        self.player.backend_name()
                    },
                    neg.sample_rate,
                    neg.container,
                    neg.buffer_frames
                );
                self.playback = Some(pb);
            }
            Err(err) => {
                self.status_message = format!("Error: {err}");
                self.current_signal_path = None;
                self.preloaded_idx = None;
            }
        }
    }

    /// Actualiza vúmetro, espectro FFT, portada, análisis EBU R128 en segundo plano,
    /// transiciones Gapless y fin de pista en cada tick de UI.
    pub fn tick(&mut self) {
        self.count_audio(false);
        self.poll_library();
        self.poll_system();
        #[cfg(windows)]
        self.poll_output();
        self.poll_presence();
        if self.state.db.is_some()
            && self.state.last_save.elapsed().as_secs() >= 5
            && let Err(e) = self.checkpoint(false)
        {
            self.status_message = e.to_string();
            self.state.last_save = std::time::Instant::now();
        }
        self.cover.poll();
        self.poll_replaygain_job();

        // Decaimiento suave del Peak Hold (~15 dB/s a 60 Hz ≈ 0.25 dB por frame).
        for hold in &mut self.peak_hold_db {
            *hold = (*hold - 0.25).max(METER_FLOOR_DB);
        }

        let mut finished_advance: Option<usize> = None;

        if let Some(pb) = self.playback.as_mut() {
            if let Some(m) = pb.latest_meter() {
                self.current_meter = m;
                for ch in 0..2 {
                    if m.peak_db[ch] > self.peak_hold_db[ch] {
                        self.peak_hold_db[ch] = m.peak_db[ch];
                    }
                }
            }

            self.spectrum = pb.spectrum_bands();

            // Detectar transición True Gapless realizada en caliente sin cerrar WASAPI.
            let finished = pb.is_finished();
            let transitions = pb.gapless_transitions();
            if transitions > self.seen_gapless_transitions {
                let advanced = (transitions - self.seen_gapless_transitions) as usize;
                self.seen_gapless_transitions = transitions;
                let prev = self.current_idx;
                let audible = pb.entry_id();
                self.current_idx = self
                    .queue
                    .iter()
                    .position(|e| e.source.entry == audible)
                    .unwrap_or_else(|| (prev + advanced).min(self.queue.len().saturating_sub(1)));
                for entry in self.queue.iter().take(self.current_idx).skip(prev) {
                    self.state.history.push_back(entry.clone());
                }
                while self.state.history.len() > 1000 {
                    self.state.history.pop_front();
                }
                if self.queue_selected == prev {
                    self.queue_selected = self.current_idx;
                }
                self.preloaded_idx =
                    (self.current_idx + 1 < self.queue.len()).then_some(self.current_idx + 1);
                if self.queue.is_empty() {
                    self.queue_selected = 0;
                    self.queue_state.select(None);
                } else {
                    self.queue_selected = self.queue_selected.min(self.queue.len() - 1);
                    self.queue_state.select(Some(self.queue_selected));
                }
                self.current_meta = pb.metadata();
                if let Some(entry) = self.queue.get(self.current_idx) {
                    self.cover.request_for_path(entry.path.clone());
                }
                if let Some(cached_rg) =
                    self.queue.get(self.current_idx).and_then(|e| e.analyzed_rg)
                {
                    self.current_meta.replay_gain = cached_rg;
                    pb.update_replay_gain_tags(cached_rg);
                }
                self.current_signal_path = Some(pb.signal_path());
                self.status_message =
                    String::from("Transición True Gapless completada sin reabrir el DAC");
            } else {
                // Refrescar ruta de señal por si cambió DSP/RG en caliente.
                self.current_signal_path = Some(pb.signal_path());
            }

            if pb.device_lost() {
                self.status_message =
                    String::from("⚠ Dispositivo de salida desconectado o invalidado");
            }

            // Una solicitud de precarga no garantiza la transición (EOF, error,
            // cambio de formato o pistas añadidas al final). Avanzar una sola vez.
            if finished && !pb.device_lost() {
                use crate::config::Repeat;
                finished_advance = match self.state.config.repeat {
                    Repeat::One if self.state.retired.is_none() => Some(self.current_idx),
                    _ if self.current_idx + 1 < self.queue.len() => Some(self.current_idx + 1),
                    Repeat::All if self.queue.len() > 1 || self.state.retired.is_none() => Some(0),
                    _ => None,
                };
            }
        }

        if let Some(next_idx) = finished_advance {
            self.start_track(next_idx);
        } else {
            self.retire();
            if self.state.retired.is_some()
                && self.playback.as_ref().is_some_and(Playback::is_finished)
            {
                self.playback = None;
                self.state.retired = None;
                let _ = self.edit(self.current_idx, None);
            }
        }
    }

    /// Alterna pausa / reproducción (`Espacio`).
    pub fn toggle_pause(&mut self) {
        if let Some(pb) = self.playback.as_ref()
            && !pb.is_finished()
        {
            let paused = pb.toggle_pause();
            self.status_message = if paused {
                String::from("En pausa")
            } else {
                String::from("Reproduciendo")
            };
        } else if !self.queue.is_empty() {
            self.start_track(self.current_idx);
        }
    }

    /// Salta a la siguiente pista de la cola (`n`).
    pub fn next_track(&mut self) {
        if self.current_idx + 1 < self.queue.len() {
            self.start_track(self.current_idx + 1);
        } else {
            self.status_message = String::from("Ya estás en la última pista de la cola");
        }
    }

    /// Vuelve a la pista anterior o al inicio de la pista actual (`p`).
    pub fn prev_track(&mut self) {
        let pos = self
            .playback
            .as_ref()
            .map(Playback::position_secs)
            .unwrap_or(0.0);
        if self.playback.as_ref().is_some_and(Playback::is_finished) {
            self.start_track(self.current_idx);
        } else if pos > 3.0 {
            if let Some(pb) = self.playback.as_ref() {
                pb.seek_secs(0.0);
                self.status_message = String::from("Reiniciada al principio");
            }
        } else if self.current_idx > 0 {
            self.start_track(self.current_idx - 1);
        }
    }

    /// Desplaza la reproducción de forma relativa (`← / →`).
    pub fn seek_relative(&mut self, delta: f64) {
        if let Some(pb) = self.playback.as_ref() {
            pb.seek_relative(delta);
            self.status_message = format!("Seek {:+.0} s", delta);
        }
    }

    /// Ajusta volumen (`+ / -`), respetando volumen por hardware DAC o bloqueo Bit-Perfect.
    pub fn adjust_volume(&mut self, delta: f32) {
        #[cfg(windows)]
        if let Some(level) = self.endpoint_level()
            && self.write_level((level + delta).clamp(0., 1.))
        {
            return;
        }
        if self.playback.as_ref().is_none_or(Playback::is_finished) {
            self.opts.software_volume = (self.opts.software_volume + delta).clamp(0., 1.);
            return;
        }
        if let Some(pb) = self.playback.as_mut() {
            let target = (pb.volume() + delta).clamp(0.0, 1.0);
            match pb.set_volume(target) {
                Ok((vol, mode)) => {
                    if mode == audio_core::VolumeControlMode::SoftwareDsp {
                        self.opts.software_volume = vol;
                    }
                    self.status_message =
                        format!("Volumen: {:.0}% ({})", vol * 100.0, mode.label());
                }
                Err(err) => {
                    self.status_message = format!("Error ajustando volumen: {err}");
                }
            }
        }
    }

    /// Silencio inmediato a la salida, también en DoP y con audio ya en cola.
    pub fn toggle_mute(&mut self) {
        #[cfg(windows)]
        if self.endpoint_muted() && self.windows_endpoint() {
            self.unmute_endpoint();
            if !self.opts.muted && !self.endpoint_muted() {
                return;
            }
        }
        if self.playback.is_none() {
            self.opts.muted = !self.opts.muted;
        }
        if let Some(pb) = self.playback.as_mut() {
            self.opts.muted = pb.toggle_mute();
            self.status_message = if self.opts.muted {
                "Silenciado"
            } else {
                "Sonido restaurado"
            }
            .into();
        }
    }

    pub(crate) fn reopen(&mut self) {
        if let Some(pb) = self.playback.as_ref() {
            if pb.is_finished() && !pb.device_lost() {
                return;
            }
            self.opts.start_seconds = pb.position_secs();
            self.opts.start_paused = pb.is_paused();
            self.count_audio(false);
            self.listening.restart_counter();
            self.play_current(self.current_idx);
            if self.playback.is_none() {
                self.count_audio(true);
            }
        }
    }

    pub fn eq_enabled(&self) -> bool {
        !self.opts.bit_perfect && self.opts.equalizer.enabled
    }
    pub(crate) fn sync_eq(&mut self) {
        if self.opts.equalizer.enabled && self.opts.bit_perfect {
            self.toggle_bit_perfect();
        } else if let Some(p) = self.playback.as_mut() {
            p.set_equalizer(self.opts.equalizer);
        }
    }
    pub fn toggle_eq(&mut self) {
        self.opts.equalizer.enabled = !self.eq_enabled();
        self.sync_eq();
    }
    pub fn reset_eq(&mut self) {
        self.opts.equalizer.db = [0.; 15];
        if !self.opts.bit_perfect {
            self.sync_eq();
        }
    }
    pub fn select_band(&mut self, step: isize) {
        self.eq_band = self.eq_band.saturating_add_signed(step).min(14);
    }
    pub fn change_band(&mut self, step: i8) {
        self.set_band(
            self.eq_band,
            self.opts.equalizer.db[self.eq_band] + f64::from(step) * 0.5,
        );
    }
    pub fn set_band(&mut self, i: usize, db: f64) {
        if i >= 15 {
            return;
        }
        self.eq_band = i;
        let db = db.clamp(-12., 12.);
        if self.opts.equalizer.db[i] == db {
            return;
        }
        self.opts.equalizer.db[i] = db;
        self.opts.equalizer.enabled = true;
        self.sync_eq();
    }
    pub fn toggle_bit_perfect(&mut self) {
        self.opts.bit_perfect = !self.opts.bit_perfect;
        self.opts.allow_resample_fallback = !self.opts.bit_perfect;
        // Renegociar DoP/PCM y evitar audio anterior con otra ganancia en el búfer.
        self.reopen();
    }

    /// Cicla ReplayGain 2.0 (`r`: Off -> Pista -> Álbum -> Off).
    pub fn cycle_replay_gain(&mut self) {
        self.opts.replay_gain_mode = self.opts.replay_gain_mode.next();
        if self.opts.replay_gain_mode != audio_core::ReplayGainMode::Off && self.opts.bit_perfect {
            self.toggle_bit_perfect();
            if self.playback.is_none() {
                return;
            }
        } else if let Some(pb) = self.playback.as_mut() {
            pb.set_replay_gain_mode(self.opts.replay_gain_mode);
        }
        self.status_message = format!("ReplayGain 2.0: {}", self.opts.replay_gain_mode.label());
    }

    /// Mueve la selección hacia arriba en el panel de Cola (`↑` / `k`).
    pub fn queue_move_up(&mut self) {
        if !self.queue.is_empty() {
            self.queue_selected = self.queue_selected.saturating_sub(1);
            self.sync_queue_state();
        }
    }

    /// Mueve la selección hacia abajo en el panel de Cola (`↓` / `j`).
    pub fn queue_move_down(&mut self) {
        if !self.queue.is_empty() {
            self.queue_selected = (self.queue_selected + 1).min(self.queue.len() - 1);
            self.sync_queue_state();
        }
    }

    /// Desplaza la selección de la Cola 8 posiciones hacia arriba (`PgUp`).
    pub fn queue_page_up(&mut self) {
        if !self.queue.is_empty() {
            self.queue_selected = self.queue_selected.saturating_sub(8);
            self.sync_queue_state();
        }
    }

    /// Desplaza la selección de la Cola 8 posiciones hacia abajo (`PgDn`).
    pub fn queue_page_down(&mut self) {
        if !self.queue.is_empty() {
            self.queue_selected = (self.queue_selected + 8).min(self.queue.len() - 1);
            self.sync_queue_state();
        }
    }

    /// Salta a la primera pista de la Cola (`Home`).
    pub fn queue_home(&mut self) {
        if !self.queue.is_empty() {
            self.queue_selected = 0;
            self.sync_queue_state();
        }
    }

    /// Salta a la última pista de la Cola (`End`).
    pub fn queue_end(&mut self) {
        if !self.queue.is_empty() {
            self.queue_selected = self.queue.len() - 1;
            self.sync_queue_state();
        }
    }

    /// Reproduce la pista actualmente seleccionada en la Cola (`Enter`).
    pub fn play_selected_queue_track(&mut self) {
        if self.queue_selected < self.queue.len() {
            self.start_track(self.queue_selected);
        }
    }

    /// Alterna WASAPI `Events` ↔ `Polling` y reabre el flujo actual en el mismo punto (`t`).
    pub fn toggle_wasapi_timing(&mut self) {
        if cfg!(windows) {
            self.opts.wasapi_timing = self.opts.wasapi_timing.toggle();
            self.reopen();
        } else {
            self.status_message = "La selección Events/Polling solo corresponde a WASAPI".into();
        }
    }

    /// Lanza análisis EBU R128 asíncrono en segundo plano sobre la pista actual sin bloquear la TUI (`a`).
    pub fn analyze_current_replaygain(&mut self) {
        let Some(entry) = self.queue.get(self.current_idx) else {
            return;
        };

        if let Some(existing) = &self.rg_job {
            if existing.track_idx == self.current_idx {
                let pct = existing.progress_pct.load(Ordering::Relaxed);
                self.status_message = format!(
                    "Análisis EBU R128 ya en curso ({pct}%) — {}",
                    existing.track_label
                );
                return;
            }
            if let Some(old) = self.rg_job.take() {
                // Cancelar trabajo de otra pista sin bloquear el hilo de interfaz.
                old.cancel.store(true, Ordering::Relaxed);
            }
        }

        let track_idx = self.current_idx;
        let path = entry.path.clone();
        let track_label = entry.display_label.clone();
        let base_rg = self.current_meta.replay_gain;
        let cancel = Arc::new(AtomicBool::new(false));
        let progress_pct = Arc::new(AtomicU8::new(0));
        let (tx, rx) = mpsc::channel();

        let worker_cancel = Arc::clone(&cancel);
        let worker_progress = Arc::clone(&progress_pct);

        match thread::Builder::new()
            .name("thfi-rg".into())
            .spawn(move || {
                let res = analyze_track_replaygain_cancellable(
                    &path,
                    &worker_cancel,
                    Some(&worker_progress),
                );
                let _ = tx.send(res);
            }) {
            Ok(handle) => {
                self.rg_job = Some(RgAnalysisJob {
                    track_idx,
                    track_label: track_label.clone(),
                    base_rg,
                    cancel,
                    progress_pct,
                    rx,
                    handle: Some(handle),
                });
                self.status_message =
                    format!("Analizando EBU R128 en segundo plano — {track_label}");
            }
            Err(err) => {
                self.status_message = format!("No se pudo iniciar hilo EBU R128: {err}");
            }
        }
    }

    fn poll_replaygain_job(&mut self) {
        let recv_result = match self.rg_job.as_ref() {
            Some(job) => job.rx.try_recv(),
            None => return,
        };

        match recv_result {
            Err(mpsc::TryRecvError::Empty) => {}
            Ok(Ok(Some(rg))) => {
                if let Some(mut job) = self.rg_job.take() {
                    if let Some(handle) = job.handle.take() {
                        let _ = handle.join();
                    }

                    let base_rg = if self.current_idx == job.track_idx {
                        self.current_meta.replay_gain
                    } else {
                        job.base_rg
                    };
                    let tags = ReplayGainTags {
                        track_gain_db: Some(rg.track_gain_db),
                        track_peak: Some(rg.track_peak),
                        album_gain_db: base_rg.album_gain_db,
                        album_peak: base_rg.album_peak,
                    };

                    if let Some(entry) = self.queue.get_mut(job.track_idx) {
                        entry.analyzed_rg = Some(tags);
                    }

                    if self.current_idx == job.track_idx {
                        self.current_meta.replay_gain = tags;
                        if let Some(pb) = self.playback.as_mut() {
                            pb.update_replay_gain_tags(tags);
                        }
                        if let Some(pb) = self.playback.as_ref() {
                            self.current_signal_path = Some(pb.signal_path());
                        }
                    }

                    let hint = if self.opts.replay_gain_mode == ReplayGainMode::Off {
                        " (pulsa [r] para activar RG)"
                    } else {
                        ""
                    };
                    self.status_message = format!(
                        "EBU R128: {:.1} LUFS · Gain {:+.2} dB · True Peak {:.4}{hint}",
                        rg.loudness_lufs, rg.track_gain_db, rg.track_peak
                    );
                }
            }
            Ok(Ok(None)) => {
                if let Some(mut job) = self.rg_job.take()
                    && let Some(handle) = job.handle.take()
                {
                    let _ = handle.join();
                }
            }
            Ok(Err(err)) => {
                if let Some(mut job) = self.rg_job.take()
                    && let Some(handle) = job.handle.take()
                {
                    let _ = handle.join();
                }
                self.status_message = format!("Error analizando EBU R128: {err}");
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                let _ = self.rg_job.take();
                self.status_message = String::from("Error: hilo EBU R128 finalizó inesperadamente");
            }
        }
    }

    pub(crate) fn cancel_replaygain_job(&mut self) {
        if let Some(mut job) = self.rg_job.take() {
            job.cancel.store(true, Ordering::Relaxed);
            if let Some(handle) = job.handle.take() {
                let _ = handle.join();
            }
        }
    }
    pub fn shutdown(&mut self) {
        self.count_audio(true);
        if let Err(e) = self.checkpoint(true) {
            eprintln!("{e}");
        }
        self.cancel_replaygain_job();
        if let Some(pb) = self.playback.take() {
            let _ = pb.stop();
        }
    }
}

fn build_queue_entries(paths: Vec<PathBuf>) -> Vec<QueueEntry> {
    paths.into_iter().map(QueueEntry::from_path).collect()
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;
    use std::fs::{self, File};
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use audio_core::{
        AudioBackend, AudioError, DeviceInfo, OutputStream, RenderSource, Result as AudioResult,
        StreamRequest,
    };

    use super::*;

    static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct DummyBackend;

    impl AudioBackend for DummyBackend {
        fn name(&self) -> &'static str {
            "Dummy"
        }

        fn list_devices(&self) -> AudioResult<Vec<DeviceInfo>> {
            Ok(Vec::new())
        }

        fn open(
            &mut self,
            _req: &StreamRequest,
            _src: RenderSource,
        ) -> AudioResult<Box<dyn OutputStream>> {
            Err(AudioError::Unsupported("dummy backend de prueba"))
        }
    }

    fn write_test_wav(sample_rate: u32, frames: usize) -> PathBuf {
        let id = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "thfi_tui_rg_test_{}_{}.wav",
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
            let s = 0.25 * (TAU * 1000.0 * (i as f64) / f64::from(sample_rate)).sin();
            let q = (s * 32_767.0).round() as i16;
            pcm.extend_from_slice(&q.to_le_bytes());
            pcm.extend_from_slice(&q.to_le_bytes());
        }
        f.write_all(&pcm).unwrap();
        path
    }

    #[test]
    fn async_replaygain_analysis_completes_without_blocking_ui_and_caches_tags() {
        let wav = write_test_wav(48_000, 96_000);
        let player = Player::new(Box::new(DummyBackend));
        let mut app = App::new(player, PlaybackOptions::default(), vec![wav.clone()]);

        let start = Instant::now();
        app.analyze_current_replaygain();
        assert!(
            start.elapsed() < Duration::from_millis(200),
            "analyze_current_replaygain no debe bloquear el hilo de la TUI"
        );
        assert!(app.rg_analysis_progress().is_some());

        let deadline = Instant::now() + Duration::from_secs(10);
        while app.rg_analysis_progress().is_some() && Instant::now() < deadline {
            app.tick();
            thread::sleep(Duration::from_millis(5));
        }

        assert!(
            app.rg_analysis_progress().is_none(),
            "el análisis en segundo plano debe finalizar antes del timeout"
        );
        assert!(app.current_meta.replay_gain.track_gain_db.is_some());
        assert!(app.queue[0].analyzed_rg.is_some());

        // Probar cancelación limpia al apagar inmediatamente tras relanzar el análisis.
        app.analyze_current_replaygain();
        app.shutdown();
        assert!(app.rg_analysis_progress().is_none());

        let _ = fs::remove_file(&wav);
    }

    #[test]
    fn desktop_idle_volume_and_mute_survive_telemetry() {
        let mut app = App::new(
            Player::new(Box::new(DummyBackend)),
            Default::default(),
            vec![],
        );
        app.request(serde_json::json!({"op":"volume","value":0.32}))
            .unwrap();
        app.request(serde_json::json!({"op":"mute"})).unwrap();
        let mut frame = [0.; 76];
        app.telemetry(&mut frame);
        assert!((frame[71] - 0.32).abs() < 0.001);
        assert_eq!((frame[70], frame[72]), (0., 1.));
    }
    #[test]
    fn album_next_inserts_once_in_order_and_preserves_stream() {
        let path = write_test_wav(48000, 48000);
        let (mut a, sink) = session(vec![path.clone(), path.clone()], false);
        let entries = |ids: &[i64]| {
            ids.iter()
                .map(|id| music_library::Track {
                    id: *id,
                    source: path.clone().into(),
                    available: *id > 0,
                    ..Default::default()
                })
                .collect()
        };
        let prior = sink.lock().unwrap().as_ref().unwrap().shared.clone();
        a.queue_tracks(entries(&[6, -1, 7]), true).unwrap();
        a.queue_tracks(entries(&[10, 11]), false).unwrap();
        assert_eq!(
            a.queue.iter().map(|q| q.track).collect::<Vec<_>>(),
            [0, 6, 7, 0, 10, 11]
        );
        assert!(Arc::ptr_eq(
            &prior,
            &sink.lock().unwrap().as_ref().unwrap().shared
        ));
        assert_eq!(a.current_idx, 0);
        drop(a);
        let _ = std::fs::remove_file(path);
    }
    #[test]
    fn starts_with_empty_inputs_opening_browser_and_enqueues_tracks() {
        let wav = write_test_wav(48_000, 4_800);
        let player = Player::new(Box::new(DummyBackend));
        let mut app = App::new(player, PlaybackOptions::default(), Vec::new());

        assert!(app.queue.is_empty());
        assert!(app.browser.is_open());

        app.enqueue_paths(vec![wav.clone()], "prueba");
        assert_eq!(app.queue.len(), 1);
        assert!(!app.browser.is_open());

        let _ = fs::remove_file(&wav);
    }

    #[test]
    fn queue_navigation_moves_selection_within_bounds_and_updates_list_state() {
        let wav1 = write_test_wav(48_000, 4_800);
        let wav2 = write_test_wav(48_000, 4_800);
        let wav3 = write_test_wav(48_000, 4_800);
        let player = Player::new(Box::new(DummyBackend));
        let mut app = App::new(
            player,
            PlaybackOptions::default(),
            vec![wav1.clone(), wav2.clone(), wav3.clone()],
        );

        assert_eq!(app.queue_selected, 0);
        assert_eq!(app.queue_state.selected(), Some(0));

        // No debe bajar de 0 al subir desde el inicio.
        app.queue_move_up();
        assert_eq!(app.queue_selected, 0);
        assert_eq!(app.queue_state.selected(), Some(0));

        // Mover hacia abajo paso a paso y validar límite superior.
        app.queue_move_down();
        assert_eq!(app.queue_selected, 1);
        assert_eq!(app.queue_state.selected(), Some(1));
        app.queue_move_down();
        assert_eq!(app.queue_selected, 2);
        app.queue_move_down();
        assert_eq!(app.queue_selected, 2);

        // Home / End y retroceso.
        app.queue_home();
        assert_eq!(app.queue_selected, 0);
        assert_eq!(app.queue_state.selected(), Some(0));
        app.queue_end();
        assert_eq!(app.queue_selected, 2);
        assert_eq!(app.queue_state.selected(), Some(2));
        app.queue_move_up();
        assert_eq!(app.queue_selected, 1);
        assert_eq!(app.queue_state.selected(), Some(1));

        let _ = fs::remove_file(&wav1);
        let _ = fs::remove_file(&wav2);
        let _ = fs::remove_file(&wav3);
    }

    // Reloj manual: el decodificador puede adelantarse sin que el dispositivo
    // consuma nada. Cada lectura representa un envío real al dispositivo.
    type Sink = Arc<std::sync::Mutex<Option<RenderSource>>>;
    struct ManualBackend(Sink);
    struct ManualStream(Sink, audio_core::NegotiatedFormat);
    impl AudioBackend for ManualBackend {
        fn name(&self) -> &'static str {
            "Manual"
        }
        fn list_devices(&self) -> AudioResult<Vec<DeviceInfo>> {
            Ok(vec![])
        }
        fn open(
            &mut self,
            r: &StreamRequest,
            src: RenderSource,
        ) -> AudioResult<Box<dyn OutputStream>> {
            if r.device.as_deref() == Some("shared-only") && !r.shared_mode {
                return Err(AudioError::ExclusiveNotAllowed);
            }
            *self.0.lock().unwrap() = Some(src);
            Ok(Box::new(ManualStream(
                self.0.clone(),
                audio_core::NegotiatedFormat {
                    sample_rate: r.format.sample_rate,
                    channels: r.format.channels,
                    container: audio_core::ContainerFormat::S32,
                    bit_perfect: !r.shared_mode,
                    exclusive: !r.shared_mode,
                    timing_mode: r.timing_mode,
                    hardware_volume_supported: false,
                    buffer_frames: 128,
                    device_name: "Control".into(),
                },
            )))
        }
    }
    impl OutputStream for ManualStream {
        fn negotiated(&self) -> &audio_core::NegotiatedFormat {
            &self.1
        }
        fn is_finished(&self) -> bool {
            let guard = self.0.lock().unwrap();
            let src = guard.as_ref().unwrap();
            src.shared.eos.load(Ordering::Acquire) && src.samples.is_empty()
        }
        fn stop(self: Box<Self>) -> AudioResult<()> {
            Ok(())
        }
    }

    #[test]
    fn windows_automatic_mode_preserves_terminal_preference() {
        let mut app = App::new(
            Player::new(Box::new(DummyBackend)),
            PlaybackOptions {
                system_output: true,
                bit_perfect: false,
                ..Default::default()
            },
            vec![],
        );
        let current = app.request(serde_json::json!({"op":"config"})).unwrap();
        assert_eq!(current["bit_perfect"], false);
        assert_eq!(app.state.config.winui_bit_perfect, Some(false));
        assert!(app.state.config.options().bit_perfect);
    }

    #[cfg(windows)]
    #[test]
    fn windows_default_handoff_preserves_time_pause_and_queue() {
        use audio_core::backend::wasapi::endpoint::Reading;
        let path = write_test_wav(48000, 48000);
        let (mut app, sink) = session(vec![path.clone()], true);
        app.opts.system_output = true;
        let report = |id: &str, level| Reading {
            id: id.into(),
            level: Some(level),
            muted: false,
            hardware: false,
            fallback: false,
        };
        app.observe_output(report("speakers", 0.28));
        let _ = read(&sink, 4800);
        let before = app.playback.as_ref().unwrap();
        before.pause();
        let position = before.position_secs();
        let entry = app.queue[0].source.entry;
        let old = sink.lock().unwrap().as_ref().unwrap().shared.clone();
        app.observe_output(report("speakers", 0.65));
        assert!(Arc::ptr_eq(
            &old,
            &sink.lock().unwrap().as_ref().unwrap().shared
        ));
        app.observe_output(report("headset", 0.45));
        assert!(!Arc::ptr_eq(
            &old,
            &sink.lock().unwrap().as_ref().unwrap().shared
        ));
        let after = app.playback.as_ref().unwrap();
        assert!(after.is_paused() && !after.negotiated().exclusive);
        assert!((after.position_secs() - position).abs() < 0.005);
        assert_eq!(app.endpoint_level(), Some(0.45));
        assert_eq!(app.queue[app.current_idx].source.entry, entry);
        drop(app);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn shared_only_output_reopens_on_pcm_keeps_pause_and_never_reports_bit_perfect() {
        let path = write_test_wav(48000, 48000);
        let sink = Arc::new(std::sync::Mutex::new(None));
        let mut app = App::new(
            Player::new(Box::new(ManualBackend(sink.clone()))),
            PlaybackOptions {
                system_output: true,
                device: Some("shared-only".into()),
                bit_perfect: true,
                software_volume: 0.23,
                ..Default::default()
            },
            vec![path.clone()],
        );
        app.start_track(0);
        assert!(!app.opts.bit_perfect);
        let _ = read(&sink, 4800);
        let p = app.playback.as_ref().unwrap();
        assert!(!p.negotiated().exclusive && !p.signal_path().bit_perfect_verified);
        assert_eq!(p.volume(), 1.0);
        p.pause();
        let position = p.position_secs();
        assert!(position >= 0.09);
        app.toggle_bit_perfect();
        let p = app.playback.as_ref().unwrap();
        assert!(p.is_paused() && !p.negotiated().exclusive);
        assert!((p.position_secs() - position).abs() < 0.005);
        drop(app);
        let _ = fs::remove_file(path);
    }
    #[cfg(windows)]
    #[test]
    fn windows_endpoint_keys_and_reconnect_update_telemetry_without_a_dac() {
        use audio_core::backend::wasapi::endpoint::Reading;
        let mut app = App::new(
            Player::new(Box::new(DummyBackend)),
            PlaybackOptions {
                system_output: true,
                ..Default::default()
            },
            vec![],
        );
        let mut frame = [0.; 76];
        for (id, level, muted) in [
            ("speakers", 0.5, false),
            ("speakers", 0.85, true),
            ("headset", 0.33, false),
        ] {
            app.observe_output(Reading {
                id: id.into(),
                level: Some(level),
                muted,
                hardware: false,
                fallback: false,
            });
            app.telemetry(&mut frame);
            assert_eq!((frame[71], frame[72]), (level, muted as u8 as f32));
        }
        assert!(!app.opts.bit_perfect);
    }
    fn session(paths: Vec<PathBuf>, bit_perfect: bool) -> (App, Sink) {
        let sink = Arc::new(std::sync::Mutex::new(None));
        let mut app = App::new(
            Player::new(Box::new(ManualBackend(sink.clone()))),
            PlaybackOptions {
                bit_perfect,
                ..Default::default()
            },
            paths,
        );
        app.start_track(0);
        (app, sink)
    }
    fn read(sink: &Sink, frames: usize) -> Vec<i32> {
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut out = vec![0; frames * 2];
        loop {
            {
                let mut guard = sink.lock().unwrap();
                let src = guard.as_mut().unwrap();
                if src.samples.slots() >= out.len() {
                    assert_eq!(src.fill(&mut out, 2), frames);
                    src.shared
                        .frames_played
                        .fetch_add(frames as u64, Ordering::Release);
                    return out;
                }
            }
            assert!(Instant::now() < deadline, "la cola dejó de producir audio");
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn stop_after_eq_counts_rendered_audio_once() {
        let path = write_test_wav(48000, 48000);
        let (mut app, sink) = session(vec![path.clone()], true);
        app.state.db =
            Some(music_library::Library::open(std::path::Path::new(":memory:")).unwrap());
        read(&sink, 480);
        app.set_band(4, 2.5);
        read(&sink, 960);
        app.command("stop").unwrap();
        app.command("stop").unwrap();
        let stats = app.state.db.take().unwrap().summary().unwrap();
        assert_eq!(stats.total_ms, 30);
        assert!(stats.days.iter().all(|day| day.tracks == 1));
        app.shutdown();
        let _ = fs::remove_file(path);
    }

    #[test]
    fn equalizer_changes_pcm_and_bit_perfect_bypasses_it_after_reopen() {
        let path = write_test_wav(48000, 48000);
        let (mut a, sink) = session(vec![path.clone()], true);
        let original = read(&sink, 480);
        a.set_band(8, 6.);
        assert!(a.eq_enabled());
        let boosted = read(&sink, 480);
        let peak = |s: &[i32]| s.iter().map(|v| v.unsigned_abs()).max().unwrap() as f64;
        assert!((1.98..2.02).contains(&(peak(&boosted) / peak(&original))));
        a.toggle_bit_perfect();
        assert!(!a.eq_enabled());
        assert_eq!(read(&sink, 480), original);
        assert_eq!(a.opts.equalizer.db[8], 6.);
        a.change_band(20);
        assert_eq!(a.opts.equalizer.db[8], 12.);
        a.toggle_eq();
        assert!(!a.eq_enabled());
        a.reset_eq();
        assert_eq!(a.opts.equalizer.db, [0.; 15]);
        a.shutdown();
        let _ = fs::remove_file(path);
    }

    #[test]
    fn replace_predecoded_successor_preserves_current_frame() {
        let paths: Vec<_> = (0..3).map(|_| write_test_wav(48000, 960)).collect();
        let (mut a, sink) = session(paths.clone(), true);
        read(&sink, 120);
        // Exercise replacement of an already decoded successor, even on
        // a slow runner. Wait for actual PCM, not a guessed decode time.
        let wait_for_frames = |n: usize| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while sink.lock().unwrap().as_ref().unwrap().samples.slots() < n * 2 {
                assert!(
                    Instant::now() < deadline,
                    "missing buffered PCM at {n} frames"
                );
                thread::sleep(Duration::from_millis(2));
            }
        };
        wait_for_frames(3 * 960 - 120);
        a.edit(2, Some(1)).unwrap();
        // Stale data stays in the FIFO until the boundary, followed by
        // the first newly decoded replacement packet.
        wait_for_frames(4 * 960 - 120);
        assert_eq!(a.playback.as_ref().unwrap().current_path(), paths[0]);
        read(&sink, 850);
        a.tick();
        assert_eq!(a.playback.as_ref().unwrap().current_path(), paths[2]);
        assert_eq!(a.current_idx, 1);
        assert_eq!(a.state.history.back().unwrap().path, paths[0]);
        a.shutdown();
        for p in paths {
            let _ = fs::remove_file(p);
        }
    }
    #[test]
    fn repeat_single_and_whole_queue() {
        let paths = vec![write_test_wav(48000, 480), write_test_wav(48000, 480)];
        let (mut a, sink) = session(paths.clone(), true);
        a.state.config.repeat = crate::config::Repeat::One;
        a.start_track(0);
        read(&sink, 480);
        sink.lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .shared
            .finished
            .store(true, Ordering::Release);
        a.tick();
        assert_eq!(a.current_idx, 0);
        a.state.config.repeat = crate::config::Repeat::All;
        a.start_track(1);
        read(&sink, 480);
        sink.lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .shared
            .finished
            .store(true, Ordering::Release);
        a.tick();
        assert_eq!(a.current_idx, 0);
        a.shutdown();
        for p in paths {
            let _ = fs::remove_file(p);
        }
    }

    #[test]
    fn very_short_tracks_advance_only_at_the_output_boundary() {
        let paths: Vec<_> = (0..3).map(|_| write_test_wav(48_000, 960)).collect();
        let (mut a, sink) = session(paths.clone(), true);
        read(&sink, 959);
        a.tick();
        assert_eq!(a.current_idx, 0);
        assert_eq!(a.playback.as_ref().unwrap().current_path(), paths[0]);
        read(&sink, 1);
        a.tick();
        assert_eq!(a.current_idx, 1);
        assert_eq!(a.playback.as_ref().unwrap().position_secs(), 0.0);
        read(&sink, 970);
        a.tick();
        assert_eq!(a.current_idx, 2);
        assert_eq!(a.playback.as_ref().unwrap().current_path(), paths[2]);
        assert_eq!(a.playback.as_ref().unwrap().position_secs(), 10.0 / 48000.0);
        a.shutdown();
        for p in paths {
            let _ = fs::remove_file(p);
        }
    }

    #[test]
    fn next_previous_and_reopen_keep_gain_and_mute_before_first_frame() {
        let paths = vec![write_test_wav(48000, 48000), write_test_wav(44100, 44100)];
        let (mut a, sink) = session(paths.clone(), false);
        a.adjust_volume(-0.75);
        a.toggle_mute();
        for action in [App::next_track, App::prev_track, App::reopen] {
            action(&mut a);
            let pb = a.playback.as_ref().unwrap();
            assert!(pb.is_muted());
            assert_eq!(pb.volume(), 0.25);
            assert!(read(&sink, 128).iter().all(|&v| v == 0));
        }
        a.toggle_mute();
        let peak = read(&sink, 256)
            .into_iter()
            .map(i32::unsigned_abs)
            .max()
            .unwrap();
        assert!((130_000_000..=136_000_000).contains(&peak));
        a.shutdown();
        for p in paths {
            let _ = fs::remove_file(p);
        }
    }

    #[test]
    fn appended_tracks_survive_end_of_decode_and_slow_ui() {
        let paths: Vec<_> = (0..4).map(|_| write_test_wav(48_000, 480)).collect();
        let (mut a, sink) = session(vec![paths[0].clone()], true);
        a.enqueue_paths(paths[1..].to_vec(), "en vivo");
        // Un único tick puede atravesar varias fronteras.
        read(&sink, 480 * 3 + 3);
        a.tick();
        assert_eq!(a.current_idx, 3);
        let p = a.playback.as_ref().unwrap();
        assert_eq!(p.current_path(), paths[3]);
        assert_eq!(p.gapless_transitions(), 3);
        assert_eq!(p.position_secs(), 3.0 / 48000.0);
        a.shutdown();
        for p in paths {
            let _ = fs::remove_file(p);
        }
    }

    #[test]
    fn format_switch_reopens_once_and_preserves_mute() {
        let paths = vec![write_test_wav(48_000, 480), write_test_wav(44_100, 441)];
        let (mut a, sink) = session(paths.clone(), true);
        a.toggle_mute();
        read(&sink, 480);
        a.tick();
        a.tick();
        assert_eq!(a.current_idx, 1);
        let p = a.playback.as_ref().unwrap();
        assert_eq!(p.negotiated().sample_rate, 44_100);
        assert!(p.is_muted());
        assert_eq!(p.position_secs(), 0.0);
        assert!(read(&sink, 441).iter().all(|&x| x == 0));
        a.shutdown();
        for p in paths {
            let _ = fs::remove_file(p);
        }
    }
    #[test]
    fn restore_real_database_at_exact_frame_and_navigate() {
        // A private process keeps this test independent of user data and
        // avoids changing environment variables on other Rust test threads.
        if std::env::var_os("THFI_RESTORE_CHILD").is_none() {
            let home = std::env::temp_dir().join(format!("thfi-test-home-{}", std::process::id()));
            fs::create_dir(&home).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "app::tests::restore_real_database_at_exact_frame_and_navigate",
                ])
                .env("THFI_HOME", &home)
                .env("THFI_RESTORE_CHILD", "1")
                .status()
                .unwrap();
            fs::remove_dir_all(home).unwrap();
            assert!(status.success());
            return;
        }
        let home = crate::config::directory(true);
        let root = home.join("música");
        let album = root.join("directo");
        fs::create_dir_all(&album).unwrap();
        let tmp = write_test_wav(48000, 48000);
        let path = album.join("Señal.wav");
        fs::rename(tmp, &path).unwrap();
        let (mut a, sink) = session(vec![path.clone()], true);
        a.attach(Default::default(), false).unwrap();
        a.state.config.roots = vec![root.canonicalize().unwrap()];
        a.state
            .db
            .as_ref()
            .unwrap()
            .scan(&a.state.config.roots)
            .unwrap();
        a.open_library();
        a.library.query = ":folders".into();
        a.submit();
        a.submit();
        a.library.move_by(1);
        a.submit();
        a.library.move_by(1);
        a.submit();
        assert_eq!(a.library.tracks.len(), 1);
        a.command("new Vivo").unwrap();
        a.command("add 1 1").unwrap();
        let playlist = root.join("Vivo.m3u8");
        a.command(&format!("export 1 {}", playlist.display()))
            .unwrap();
        a.command(&format!("import {}", playlist.display()))
            .unwrap();
        assert_eq!(
            a.state.db.as_ref().unwrap().lists().unwrap()[1].1,
            "Vivo (2)"
        );
        a.command("assign 1 Favoritas").unwrap();
        a.command("repeat all").unwrap();
        a.command("preset-save Referencia").unwrap();
        read(&sink, 9001);
        a.shutdown();
        drop(a);
        let cfg = crate::config::Config::read().unwrap();
        assert!(cfg.presets.contains_key("Referencia"));
        assert_eq!(cfg.repeat, crate::config::Repeat::All);
        let mut b = App::new(
            Player::new(Box::new(ManualBackend(sink.clone()))),
            cfg.options(),
            vec![],
        );
        b.attach(cfg, true).unwrap();
        b.start_track(b.current_idx);
        let pb = b.playback.as_ref().unwrap();
        assert!(pb.is_paused());
        assert_eq!((pb.position_secs() * 48000.).round() as u64, 9001);
        b.command("show 1").unwrap();
        assert_eq!(
            b.library.tracks[0].source.path,
            path.canonicalize().unwrap()
        );
        b.command("collection 1").unwrap();
        assert_eq!(b.library.tracks.len(), 1);
        b.shutdown();
    }
}
