//! Only the controller persists listening time. The renderer publishes one
//! monotonic frame counter, independent of seek position and pause duration.
use crate::app::App;
use std::time::{SystemTime, UNIX_EPOCH};
#[derive(Default)]
pub struct Listening {
    last: u64,
    entry: Option<u64>,
    play: String,
    source: Option<(i64, audio_core::Source)>,
    artist: String,
    album: String,
    remainder: u64,
    pending: u64,
    end: i64,
}
impl App {
    pub(crate) fn count_audio(&mut self, finalize: bool) {
        let Some(db) = self.state.db.as_ref() else {
            return;
        };
        let Some(p) = &self.playback else {
            if finalize {
                if let Err(e) = self.listening.flush(db) {
                    self.status_message = e.to_string();
                } else {
                    self.listening = Listening::default();
                }
            }
            return;
        };
        let frames = p.rendered_frames();
        let rate = u64::from(p.negotiated().sample_rate).max(1);
        let s = &mut self.listening;
        let id = p.entry_id();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let mut delta = frames.saturating_sub(s.last);
        s.last = frames;
        if s.entry != Some(id) {
            if s.entry.is_some() {
                let current = ((p.position_secs() * rate as f64).round() as u64).min(delta);
                s.credit(
                    delta - current,
                    rate,
                    now.as_millis() as i64 - (current * 1000 / rate) as i64,
                );
                delta = current;
            }
            if let Err(e) = s.flush(db) {
                self.status_message = e.to_string();
                return;
            }
            let m = p.metadata();
            s.source = self.queue.iter().find(|e| e.source.entry == id).map(|e| {
                let mut source = e.source.clone();
                source.title = Some(m.display_title(&e.path));
                (e.track, source)
            });
            s.artist = m.artist.or(m.album_artist).unwrap_or_default();
            s.album = m
                .album
                .or_else(|| s.source.as_ref()?.1.album.clone())
                .unwrap_or_default();
            s.entry = Some(id);
            s.play = format!("{}-{id}-{}", std::process::id(), now.as_nanos());
            s.remainder = 0;
        }
        s.credit(delta, rate, now.as_millis() as i64);
        if (finalize || p.is_paused() || p.is_finished() || s.pending >= 3000)
            && let Err(e) = s.flush(db)
        {
            self.status_message = e.to_string();
        }
        if finalize {
            *s = Listening::default();
        }
    }
}
impl Listening {
    // Reopening the same source for a DAC or DSP change restarts the
    // render counter, but the listener has not started a second play.
    pub(crate) fn restart_counter(&mut self) {
        self.last = 0;
        self.remainder = 0;
    }
    fn credit(&mut self, n: u64, rate: u64, end: i64) {
        if n == 0 {
            return;
        }
        let ticks = n.saturating_mul(1000).saturating_add(self.remainder);
        self.pending += ticks / rate;
        self.remainder = ticks % rate;
        self.end = end;
    }
    fn flush(&mut self, db: &music_library::Library) -> music_library::Result<()> {
        db.log_play(
            self.end,
            self.pending,
            &self.play,
            &self.artist,
            &self.album,
            self.source.as_ref().map(|(id, source)| (*id, source)),
        )?;
        self.pending = 0;
        Ok(())
    }
}
