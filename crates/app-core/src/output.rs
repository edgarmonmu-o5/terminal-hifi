//! Endpoint policy for the Windows desktop. The worker never owns playback.
use crate::app::App;
use audio_core::backend::wasapi::endpoint::{Monitor, Reading};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct Output {
    monitor: Option<Monitor>,
    reading: Option<Reading>,
    last_write: Option<Instant>,
    retry: Option<(u64, f64, bool, Instant)>,
    last_reopen: Option<Instant>,
}
impl App {
    pub(crate) fn watch_device(&mut self) {
        self.output.reading = None;
        self.output.last_write = None;
        if !self.windows_endpoint() {
            self.output.monitor = None;
        } else if let Some(worker) = &self.output.monitor {
            worker.select(self.opts.device.clone());
        } else {
            self.output.monitor = Monitor::start(self.opts.device.clone());
        }
    }
    pub(crate) fn endpoint_level(&self) -> Option<f32> {
        self.output.reading.as_ref()?.level
    }
    pub(crate) fn endpoint_muted(&self) -> bool {
        self.output.reading.as_ref().is_some_and(|r| r.muted)
    }
    pub(crate) fn write_level(&mut self, value: f32) -> bool {
        let (Some(monitor), Some(r)) = (&self.output.monitor, &mut self.output.reading) else {
            return false;
        };
        if r.level.is_none() {
            return false;
        }
        if self.opts.bit_perfect
            && !r.hardware
            && self.playback.as_ref().is_some_and(|p| !p.is_finished())
        {
            self.status_message =
                "Bit-Perfect sin volumen físico. Desactívalo para ajustar el nivel.".into();
            return true;
        }
        r.level = Some(value);
        self.output.last_write = Some(Instant::now());
        monitor.level(&r.id, value);
        true
    }
    pub(crate) fn unmute_endpoint(&mut self) {
        if let (Some(monitor), Some(r)) = (&self.output.monitor, &mut self.output.reading)
            && r.muted
            && (!self.opts.bit_perfect || r.hardware)
        {
            monitor.mute(&r.id, false);
            r.muted = false;
            self.output.last_write = Some(Instant::now());
        }
    }
    pub(crate) fn retry_output(&mut self) {
        if self.windows_endpoint()
            && let Some(entry) = self.queue.get(self.current_idx)
        {
            self.output.retry = Some((
                entry.source.entry,
                self.opts.start_seconds,
                self.opts.start_paused,
                Instant::now(),
            ));
        }
    }
    pub(crate) fn cancel_retry(&mut self) {
        self.output.retry = None;
    }
    pub(crate) fn poll_output(&mut self) {
        let Some(next) = self
            .output
            .monitor
            .as_ref()
            .and_then(|m| m.latest(&self.opts.device))
        else {
            return;
        };
        let Some(next) = next else {
            self.output.reading = None;
            return;
        };
        self.observe_output(next);
    }
    pub(crate) fn observe_output(&mut self, mut next: Reading) {
        let changed = self
            .playback
            .as_ref()
            .and_then(|p| p.endpoint_id())
            .or_else(|| self.output.reading.as_ref().map(|r| r.id.as_str()))
            .is_some_and(|id| id != next.id);
        if next.fallback {
            self.opts.device = None;
            self.watch_device();
        }
        let lost = self.playback.as_ref().is_some_and(|p| p.device_lost());
        let active = self.playback.as_ref().is_some_and(|p| !p.is_finished());
        let recent = self
            .output
            .last_write
            .is_some_and(|t| t.elapsed() < Duration::from_millis(160));
        if !changed
            && recent
            && let Some(prev) = &self.output.reading
        {
            next.level = prev.level;
            next.muted = prev.muted;
        }
        let switch = changed || next.fallback;
        // Returning from a transient endpoint outage must not leave a second,
        // hidden software attenuator in the shared PCM path.
        if next.level.is_some()
            && self.windows_endpoint()
            && let Some(p) = &mut self.playback
            && !p.negotiated().exclusive
            && p.volume() != 1.0
        {
            let _ = p.set_volume(1.0);
        }
        self.output.reading = Some(next);
        if switch || lost {
            // The new default can be a Bluetooth headset. Never carry an
            // exclusive stream over to a different endpoint automatically.
            self.opts.bit_perfect = false;
            self.opts.allow_resample_fallback = true;
            if (active || lost)
                && (switch
                    || self
                        .output
                        .last_reopen
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(2)))
            {
                self.output.last_reopen = Some(Instant::now());
                self.reopen();
                return;
            }
        }
        if let Some((entry, seconds, paused, since)) = self.output.retry
            && (switch || since.elapsed() >= Duration::from_secs(2))
        {
            self.cancel_retry();
            if self.playback.is_none()
                && self
                    .queue
                    .get(self.current_idx)
                    .is_some_and(|e| e.source.entry == entry)
            {
                self.opts.start_seconds = seconds;
                self.opts.start_paused = paused;
                self.play_current(self.current_idx);
            }
        }
    }
}
