use crate::{
    app::{App, QueueEntry},
    config::{self, Config, Repeat, Shuffle},
};
use audio_core::Source;
use music_library::{Library, Result, Track};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    time::Instant,
};
#[derive(Default, Serialize, Deserialize)]
struct Session {
    queue: Vec<QueueEntry>,
    cursor: usize,
    frame: u64,
    rate: u32,
    history: VecDeque<QueueEntry>,
    order: Vec<u64>,
}
pub struct State {
    pub config: Config,
    pub db: Option<Library>,
    pub history: VecDeque<QueueEntry>,
    pub order: Vec<u64>,
    pub last_save: Instant,
    pub retired: Option<u64>,
    pub next_id: u64,
    writer: Option<std::thread::JoinHandle<Result<()>>>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            config: Config::default(),
            db: None,
            history: VecDeque::new(),
            order: vec![],
            last_save: Instant::now(),
            retired: None,
            next_id: 1,
            writer: None,
        }
    }
}
impl QueueEntry {
    pub fn from_track(t: Track) -> Self {
        Self {
            path: t.source.path.clone(),
            display_label: t.label(),
            source: t.source,
            track: t.id,
            album: t.album_id,
            disc: t.disc,
            analyzed_rg: None,
        }
    }
    pub fn from_path(path: PathBuf) -> Self {
        let m = audio_core::read_metadata(&path);
        let mut source = Source::from(path.clone());
        source.number = m.track_number;
        source.album = m.album.clone();
        let title = m.display_title(&path);
        let display_label = match m.display_artist() {
            "Artista desconocido" => title,
            a => format!("{a} — {title}"),
        };
        Self {
            path,
            source,
            track: 0,
            disc: m.disc_number.unwrap_or(1),
            album: 0,
            display_label,
            analyzed_rg: None,
        }
    }
}
fn permute<T>(items: &mut [T], seed: u64) {
    let mut v = seed;
    for i in (1..items.len()).rev() {
        v = v.wrapping_add(0x9e3779b97f4a7c15);
        let mut x = v;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
        items.swap(i, ((x ^ (x >> 31)) % ((i + 1) as u64)) as usize)
    }
}
pub fn mix(queue: &mut [QueueEntry], mode: Shuffle, seed: u64) {
    match mode {
        Shuffle::Off => {}
        Shuffle::Track => permute(queue, seed),
        Shuffle::Album => {
            let mut groups = Vec::<Vec<QueueEntry>>::new();
            let mut map = HashMap::new();
            for e in queue.iter() {
                let key = (e.album, e.path.parent(), e.source.album.as_deref());
                let i = *map.entry(key).or_insert_with(|| {
                    groups.push(vec![]);
                    groups.len() - 1
                });
                groups[i].push(e.clone());
            }
            permute(&mut groups, seed);
            for g in &mut groups {
                g.sort_by_key(|e| (e.disc, e.source.number));
            }
            for (e, item) in queue.iter_mut().zip(groups.into_iter().flatten()) {
                *e = item;
            }
        }
    }
}
impl App {
    pub fn attach(&mut self, cfg: Config, restore: bool) -> Result<()> {
        let db = config::database()?;
        self.state.config = cfg;
        if restore
            && self.queue.is_empty()
            && let Some(data) = db.load(&self.state.config.session)?
        {
            let mut s: Session = serde_json::from_str(&data)?;
            for e in &mut s.queue {
                if e.track > 0
                    && let Ok(t) = db.track(e.track)
                {
                    let id = e.source.entry;
                    *e = QueueEntry::from_track(t);
                    e.source.entry = id;
                }
            }
            self.queue = s.queue;
            self.state.history = s.history;
            self.state.order = s.order;
            self.current_idx = s.cursor.min(self.queue.len().saturating_sub(1));
            if !self.queue.is_empty() {
                self.browser.close();
                self.opts.start_paused = true;
                self.opts.start_seconds = s.frame as f64 / s.rate.max(1) as f64;
            }
        }
        self.state.db = Some(db);
        self.assign_ids();
        if !restore {
            self.mix_from(0);
        }
        self.scan();
        Ok(())
    }
    pub fn checkpoint(&mut self, closing: bool) -> Result<()> {
        if !closing && self.state.writer.as_ref().is_some_and(|w| !w.is_finished()) {
            return Ok(());
        }
        let prior = self
            .state
            .writer
            .take()
            .map(|w| w.join().unwrap_or_else(|_| Err("Error de guardado".into())))
            .transpose();
        if !closing {
            prior?;
        }
        let Some(db) = &self.state.db else {
            return Ok(());
        };
        self.state.config.capture(&self.opts);
        self.state.config.save()?;
        let (frame, rate) = self
            .playback
            .as_ref()
            .map(|p| {
                let rate = p.negotiated().sample_rate;
                ((p.position_secs() * rate as f64).round() as u64, rate)
            })
            .unwrap_or((0, 1));
        let s = Session {
            queue: self.queue.clone(),
            cursor: self.current_idx,
            frame,
            rate,
            history: self.state.history.clone(),
            order: self.state.order.clone(),
        };
        // Flush in order at shutdown. Avoid serializing a large queue on each UI tick.
        let name = self.state.config.session.clone();
        if closing {
            db.save(&name, &serde_json::to_string(&s)?)?;
        } else {
            self.state.writer = Some(
                std::thread::Builder::new()
                    .name("thfi-session".into())
                    .spawn(move || config::database()?.save(&name, &serde_json::to_string(&s)?))?,
            );
        }
        self.state.last_save = Instant::now();
        Ok(())
    }
    pub fn assign_ids(&mut self) {
        self.state.next_id = self.state.next_id.max(
            self.queue
                .iter()
                .map(|e| e.source.entry)
                .max()
                .unwrap_or(0)
                .saturating_add(1),
        );
        for e in &mut self.queue {
            if e.source.entry == 0 {
                e.source.entry = self.state.next_id;
                self.state.next_id += 1;
            }
        }
    }
    pub fn mix_from(&mut self, start: usize) {
        self.assign_ids();
        let start = start.min(self.queue.len());
        if self.state.order.is_empty() {
            self.state.order = self.queue.iter().map(|e| e.source.entry).collect();
        }
        let order: HashMap<_, _> = self
            .state
            .order
            .iter()
            .enumerate()
            .map(|(i, id)| (*id, i))
            .collect();
        self.queue[start..]
            .sort_by_key(|e| order.get(&e.source.entry).copied().unwrap_or(usize::MAX));
        mix(
            &mut self.queue[start..],
            self.state.config.shuffle,
            self.state.config.seed,
        );
    }
    pub fn future(&self) -> VecDeque<Source> {
        if self.state.config.repeat == Repeat::One {
            return VecDeque::new();
        }
        self.queue
            .iter()
            .skip(self.current_idx + 1)
            .map(|e| e.source.clone())
            .collect()
    }
    pub fn refresh(&mut self) {
        self.queue_revision = self.queue_revision.wrapping_add(1);
        self.assign_ids();
        self.sync_queue_state();
        if let Some(pb) = &self.playback {
            pb.replace_sequence(self.future());
        }
    }
    pub fn edit(&mut self, from: usize, to: Option<usize>) -> Result<()> {
        if from >= self.queue.len() || to.is_some_and(|i| i >= self.queue.len()) {
            return Err("Posición inválida".into());
        }
        let id = self.queue[self.current_idx].source.entry;
        if from == self.current_idx && to.is_none() && self.playback.is_some() {
            self.state.retired = Some(id);
            return Ok(());
        }
        self.cancel_replaygain_job();
        let item = self.queue.remove(from);
        if let Some(to) = to {
            self.queue.insert(to, item);
        }
        self.current_idx = self
            .queue
            .iter()
            .position(|e| e.source.entry == id)
            .unwrap_or(0);
        self.state.order = self.queue.iter().map(|e| e.source.entry).collect();
        self.refresh();
        Ok(())
    }
    pub fn remember(&mut self) {
        if let Some(e) = self.queue.get(self.current_idx) {
            self.state.history.push_back(e.clone());
            if self.state.history.len() > 1000 {
                self.state.history.pop_front();
            }
        }
    }
    pub fn retire(&mut self) {
        if let Some(id) = self.state.retired.take()
            && let Some(i) = self.queue.iter().position(|e| e.source.entry == id)
        {
            if i == self.current_idx {
                self.state.retired = Some(id);
                return;
            }
            self.queue.remove(i);
            if i < self.current_idx {
                self.current_idx -= 1;
            }
            self.sync_queue_state();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reproducible_shuffle() {
        let orig: Vec<_> = (0..36)
            .map(|i| {
                let mut e = QueueEntry::from_path("a.wav".into());
                e.album = i / 3;
                e.source.entry = i as u64;
                e.source.number = Some((i % 3) as u32);
                e
            })
            .collect();
        for mode in [Shuffle::Track, Shuffle::Album] {
            let (mut a, mut b) = (orig.clone(), orig.clone());
            mix(&mut a, mode, 99);
            mix(&mut b, mode, 99);
            let ids = |v: &[QueueEntry]| v.iter().map(|e| e.source.entry).collect::<Vec<_>>();
            assert_eq!(ids(&a), ids(&b));
            assert_ne!(ids(&a), ids(&orig));
            let mut sorted = ids(&a);
            sorted.sort();
            assert_eq!(sorted, ids(&orig));
            if mode == Shuffle::Album {
                for g in a.chunks(3) {
                    assert_eq!(g[0].album, g[2].album);
                    assert!(g[0].source.number < g[1].source.number);
                }
            }
        }
    }
    #[test]
    fn settings_and_session_roundtrip() {
        let mut cfg = Config::default();
        cfg.roots.push("canción".into());
        cfg.repeat = Repeat::All;
        cfg.presets.insert("A".into(), cfg.eq);
        let r: Config = toml::from_str(&toml::to_string_pretty(&cfg).unwrap()).unwrap();
        assert_eq!(r.repeat, Repeat::All);
        assert_eq!(r.roots, cfg.roots);
        let mut s = Session {
            frame: 9001,
            rate: 48000,
            ..Default::default()
        };
        s.history.push_back(QueueEntry::from_path("a.wav".into()));
        let db = Library::open(std::path::Path::new(":memory:")).unwrap();
        db.save("last", &serde_json::to_string(&s).unwrap())
            .unwrap();
        let restored: Session = serde_json::from_str(&db.load("last").unwrap().unwrap()).unwrap();
        assert_eq!(restored.frame, 9001);
        assert_eq!(restored.history.len(), 1);
    }
}
