//! Estado de aplicación, cola Gapless y manejo de eventos de teclado para **Terminal Hi-Fi**.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};

use audio_core::{
    METER_FLOOR_DB, MeterFrame, Playback, PlaybackOptions, Player, ReplayGainMode, ReplayGainTags,
    SPECTRUM_BANDS, SignalPathInfo, TrackLoudness, TrackMetadata,
    analyze_track_replaygain_cancellable, read_metadata,
};
use crossterm::event::KeyEvent;
use ratatui::widgets::ListState;

use crate::browser::{BrowserAction, FileBrowser, collect_audio_files};
use crate::cover::CoverState;

/// Entrada de la cola de reproducción con metadatos ligeros cacheados para la lista.
#[derive(Clone, Debug)]
pub struct QueueEntry {
    pub path: PathBuf,
    pub display_label: String,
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
    pub player: Player,
    pub opts: PlaybackOptions,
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
        let browser = FileBrowser::new(open_browser, initial_hint.as_deref());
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
            player,
            opts,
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
            self.status_message =
                String::from("No se encontraron archivos de audio soportados");
            return;
        }
        self.queue = new_queue;
        self.queue_state = ListState::default();
        self.browser.close();
        let idx = start_idx.min(self.queue.len() - 1);
        self.start_track(idx);
    }

    fn sync_queue_state(&mut self) {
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

        if self.playback.is_none() {
            self.browser.close();
            self.start_track(first_new_idx);
        } else {
            if self.preloaded_idx.is_none()
                && self.current_idx + 1 < self.queue.len()
                && let Some(pb) = self.playback.as_ref()
            {
                pb.preload_next(self.queue[self.current_idx + 1].path.clone());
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
        if let Some(pb) = self.playback.take() {
            let _ = pb.stop();
        }
        if index >= self.queue.len() {
            self.status_message = String::from("Cola finalizada");
            return;
        }

        self.current_idx = index;
        self.queue_selected = index;
        self.sync_queue_state();
        let path = self.queue[index].path.clone();
        self.cover.request_for_path(path.clone());

        match self.player.play_file(&path, &self.opts) {
            Ok(mut pb) => {
                self.current_meta = pb.metadata();
                if let Some(cached_rg) = self.queue[index].analyzed_rg {
                    self.current_meta.replay_gain = cached_rg;
                    pb.update_replay_gain_tags(cached_rg);
                }
                self.current_signal_path = Some(pb.signal_path());
                self.seen_gapless_transitions = pb.gapless_transitions();

                if index + 1 < self.queue.len() {
                    pb.preload_next(self.queue[index + 1].path.clone());
                    self.preloaded_idx = Some(index + 1);
                } else {
                    self.preloaded_idx = None;
                }

                let neg = pb.negotiated();
                self.status_message = format!(
                    "WASAPI Exclusivo ({}) · {} Hz · {:?} · buffer {} frames",
                    neg.timing_mode.label(),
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
            let transitions = pb.gapless_transitions();
            if transitions > self.seen_gapless_transitions {
                self.seen_gapless_transitions = transitions;
                if let Some(next_i) = self.preloaded_idx {
                    let prev_idx = self.current_idx;
                    self.current_idx = next_i;
                    if self.queue_selected == prev_idx {
                        self.queue_selected = self.current_idx;
                    }
                    if self.current_idx + 1 < self.queue.len() {
                        pb.preload_next(self.queue[self.current_idx + 1].path.clone());
                        self.preloaded_idx = Some(self.current_idx + 1);
                    } else {
                        self.preloaded_idx = None;
                    }
                }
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
                if let Some(cached_rg) = self.queue.get(self.current_idx).and_then(|e| e.analyzed_rg) {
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

            if pb.is_finished() {
                let pending = pb.take_pending_rate_switch_track();
                if (pending.is_some() || self.preloaded_idx.is_none())
                    && self.current_idx + 1 < self.queue.len()
                {
                    finished_advance = Some(self.current_idx + 1);
                }
            }
        }

        if let Some(next_idx) = finished_advance {
            self.start_track(next_idx);
        }
    }

    /// Alterna pausa / reproducción (`Espacio`).
    pub fn toggle_pause(&mut self) {
        if let Some(pb) = self.playback.as_ref() {
            let paused = pb.toggle_pause();
            self.status_message = if paused {
                String::from("En pausa (flujo exclusivo retenido)")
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
        if pos > 3.0 {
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
        if let Some(pb) = self.playback.as_mut() {
            let target = (pb.volume() + delta).clamp(0.0, 1.0);
            match pb.set_volume(target) {
                Ok((vol, mode)) => {
                    self.status_message =
                        format!("Volumen: {:.0}% ({})", vol * 100.0, mode.label());
                }
                Err(err) => {
                    self.status_message = format!("Error ajustando volumen: {err}");
                }
            }
        }
    }

    /// Alterna silencio (`m`, solo en modo DSP).
    pub fn toggle_mute(&mut self) {
        if let Some(pb) = self.playback.as_mut() {
            if pb.is_bit_perfect_enabled() {
                self.status_message = String::from(
                    "Mute digital deshabilitado en Bit-Perfect (pulsa [b] para modo DSP)",
                );
            } else {
                let muted = pb.toggle_mute();
                self.status_message = if muted {
                    String::from("Silenciado (DSP)")
                } else {
                    String::from("Sonido restaurado (DSP)")
                };
            }
        }
    }

    /// Alterna entre modo Bit-Perfect y modo DSP 64-bit C++ (`b`).
    pub fn toggle_bit_perfect(&mut self) {
        self.opts.bit_perfect = !self.opts.bit_perfect;
        self.opts.allow_resample_fallback = !self.opts.bit_perfect;
        if let Some(pb) = self.playback.as_mut() {
            pb.set_bit_perfect(self.opts.bit_perfect);
        }
        self.status_message = if self.opts.bit_perfect {
            String::from("Modo Bit-Perfect activado (bypass DSP total)")
        } else {
            String::from("Modo DSP 64-bit C++ activado (ReplayGain / Volumen TPDF)")
        };
    }

    /// Cicla ReplayGain 2.0 (`r`: Off -> Pista -> Álbum -> Off).
    pub fn cycle_replay_gain(&mut self) {
        self.opts.replay_gain_mode = self.opts.replay_gain_mode.next();
        if self.opts.replay_gain_mode != audio_core::ReplayGainMode::Off && self.opts.bit_perfect {
            self.opts.bit_perfect = false;
            if let Some(pb) = self.playback.as_mut() {
                pb.set_bit_perfect(false);
            }
        }
        if let Some(pb) = self.playback.as_mut() {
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
        self.opts.wasapi_timing = self.opts.wasapi_timing.toggle();
        let pos = self
            .playback
            .as_ref()
            .map(Playback::position_secs)
            .unwrap_or(0.0);
        let idx = self.current_idx;
        if self.playback.is_some() {
            self.start_track(idx);
            if pos > 0.2
                && let Some(pb) = self.playback.as_ref()
            {
                pb.seek_secs(pos);
            }
        }
        self.status_message = format!(
            "Temporización WASAPI cambiada a {}",
            self.opts.wasapi_timing.label()
        );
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

        match thread::Builder::new().name("thfi-rg".into()).spawn(move || {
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
                self.status_message =
                    String::from("Error: hilo EBU R128 finalizó inesperadamente");
            }
        }
    }

    /// Cierra limpiamente el análisis en curso y el flujo activo antes de restaurar la terminal.
    pub fn shutdown(&mut self) {
        if let Some(mut job) = self.rg_job.take() {
            job.cancel.store(true, Ordering::Relaxed);
            if let Some(handle) = job.handle.take() {
                let _ = handle.join();
            }
        }
        if let Some(pb) = self.playback.take() {
            let _ = pb.stop();
        }
    }
}

fn build_queue_entries(paths: Vec<PathBuf>) -> Vec<QueueEntry> {
    paths
        .into_iter()
        .map(|path| {
            let meta = read_metadata(&path);
            let title = meta.display_title(&path);
            let artist = meta.display_artist();
            let display_label = if artist == "Artista desconocido" {
                title
            } else {
                format!("{artist} — {title}")
            };
            QueueEntry {
                path,
                display_label,
                analyzed_rg: None,
            }
        })
        .collect()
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
}
