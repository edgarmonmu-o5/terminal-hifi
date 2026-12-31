//! Biblioteca común para terminal, escritorio y control local.
use crate::{
    app::{App, QueueEntry},
    config::{Repeat, Shuffle, database},
};
use music_library::{Result, Track, text::Lyrics};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};
type Scan = Receiver<std::result::Result<usize, String>>;
type Found = Receiver<(String, std::result::Result<Vec<Track>, String>)>;
#[derive(Default)]
pub struct Panel {
    compare: Option<audio_core::equalizer::Settings>,
    pub open: bool,
    pub query: String,
    pub tracks: Vec<Track>,
    pub selected: usize,
    pub message: String,
    pub lyrics: Lyrics,
    pub line: String,
    lyrics_for: Option<PathBuf>,
    text: Option<Receiver<Lyrics>>,
    scan: Option<Scan>,
    last: Option<Instant>,
    search: Option<Found>,
    dirty: bool,
}
impl Panel {
    pub fn move_by(&mut self, d: isize) {
        self.selected = self
            .selected
            .saturating_add_signed(d)
            .min(self.tracks.len().saturating_sub(1));
    }
    pub fn type_char(&mut self, c: char) {
        if c == '\x08' {
            self.query.pop();
        } else if !c.is_control() {
            self.query.push(c);
        }
        self.dirty = !self.query.starts_with(':');
    }
    pub fn rows(&self, n: usize) -> Vec<(usize, String)> {
        let from = self
            .selected
            .saturating_sub(n / 2)
            .min(self.tracks.len().saturating_sub(n));
        self.tracks
            .iter()
            .enumerate()
            .skip(from)
            .take(n)
            .map(|(i, t)| {
                (
                    i,
                    format!(
                        "{}#{}  A{}   {}   ·   {}  {} Hz",
                        if t.available { "" } else { "× " },
                        t.id,
                        t.album_id,
                        t.label(),
                        t.format,
                        t.rate
                    ),
                )
            })
            .collect()
    }
}
fn id(s: &mut std::str::SplitWhitespace<'_>) -> Result<i64> {
    Ok(s.next().ok_or("Falta ID")?.parse()?)
}
fn pos(s: &mut std::str::SplitWhitespace<'_>) -> Result<usize> {
    usize::try_from(id(s)?)
        .ok()
        .and_then(|n| n.checked_sub(1))
        .ok_or_else(|| "Las posiciones empiezan en 1".into())
}
impl App {
    pub fn scan(&mut self) {
        if self.library.scan.is_some() {
            self.library.last = None;
            return;
        }
        let roots = self.state.config.roots.clone();
        self.library.last = Some(Instant::now());
        if roots.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.library.scan = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(
                database()
                    .and_then(|d| d.scan(&roots))
                    .map_err(|e| e.to_string()),
            );
        });
    }
    pub fn poll_library(&mut self) {
        if self.state.db.is_none() {
            return;
        }
        if let Some(rx) = &self.library.scan
            && let Ok(r) = rx.try_recv()
        {
            self.library.scan = None;
            self.library.message = r
                .map(|n| format!("{n} archivos actualizados"))
                .unwrap_or_else(|e| e);
            self.library.dirty = !self.library.query.starts_with(':');
        }
        if self.library.scan.is_none()
            && self
                .library
                .last
                .is_none_or(|x| x.elapsed() > Duration::from_secs(60))
        {
            self.scan();
        }
        if let Some(rx) = &self.library.search
            && let Ok((key, result)) = rx.try_recv()
        {
            self.library.search = None;
            if self.library.query == key {
                match result {
                    Ok(t) => {
                        self.library.tracks = t;
                        self.library.selected = 0;
                    }
                    Err(e) => self.library.message = e,
                }
            }
        }
        if self.library.open && self.library.dirty && self.library.search.is_none() {
            self.library.dirty = false;
            let key = self.library.query.clone();
            let (tx, rx) = mpsc::channel();
            self.library.search = Some(rx);
            std::thread::spawn(move || {
                let r = database()
                    .and_then(|d| d.search(&key, 500, 0))
                    .map_err(|e| e.to_string());
                let _ = tx.send((key, r));
            });
        }
        if let Some(e) = self.queue.get(self.current_idx) {
            if self.library.lyrics_for.as_ref() != Some(&e.path) {
                let p = e.path.clone();
                self.library.lyrics_for = Some(p.clone());
                self.library.lyrics = Lyrics::default();
                let (tx, rx) = mpsc::channel();
                self.library.text = Some(rx);
                std::thread::spawn(move || {
                    let _ = tx.send(Lyrics::load(&p));
                });
            }
            if let Some(rx) = &self.library.text
                && let Ok(l) = rx.try_recv()
            {
                self.library.lyrics = l;
                self.library.text = None;
            }
            let ms = self
                .playback
                .as_ref()
                .map_or(0, |p| (p.position_secs() * 1000.) as u64)
                + e.source.start75 * 1000 / 75;
            self.library.line = self
                .library
                .lyrics
                .active_line(ms)
                .unwrap_or_default()
                .to_owned();
        }
    }
    pub fn open_library(&mut self) {
        self.browser.close();
        self.library.open = true;
        self.library.query.clear();
        self.library.dirty = true;
        self.library.message = ":root ruta  ·  :help  ·  Enter reproducir  ·  Esc cerrar".into();
    }
    pub fn submit(&mut self) {
        let cmd = self.library.query.clone();
        if let Some(command) = cmd.strip_prefix(':') {
            let result = self
                .command(command)
                .unwrap_or_else(|e| format!("Error · {e}"));
            self.library.message = result;
            self.library.query.clear();
            self.library.dirty = false;
        } else if let Some(t) = self.library.tracks.get(self.library.selected).cloned() {
            self.play_tracks(vec![t]);
        }
    }
    fn play_tracks(&mut self, items: Vec<Track>) {
        let queue: Vec<_> = items
            .into_iter()
            .filter(|t| t.available)
            .map(QueueEntry::from_track)
            .collect();
        if queue.is_empty() {
            self.library.message = "Sin pistas disponibles".into();
            return;
        }
        self.cancel_replaygain_job();
        self.queue = queue;
        self.state.order.clear();
        self.mix_from(0);
        self.library.open = false;
        self.browser.close();
        self.start_track(0);
    }
    pub fn command(&mut self, command: &str) -> Result<String> {
        let mut args = command.split_whitespace();
        let op = args.next().unwrap_or("help");
        let rest = command.trim_start().get(op.len()..).unwrap_or("").trim();
        let db = self.state.db.as_ref().ok_or("Biblioteca no disponible")?;
        let mut show = None;
        match op{
 "presets"=>return Ok(self.state.config.presets.keys().cloned().collect::<Vec<_>>().join(" · ")),
 "preset-save"|"preset-delete"=>{
 if rest.is_empty(){return Err("Falta nombre".into())}
 if op=="preset-save"{self.state.config.presets.insert(rest.to_owned(),self.opts.equalizer);}else{self.state.config.presets.remove(rest);}
 self.state.config.capture(&self.opts);self.state.config.save()?;
 }
 "fir"=>{
 let path=if rest=="off"{None}else{let p=PathBuf::from(rest).canonicalize()?;if !p.extension().is_some_and(|s|s.eq_ignore_ascii_case("wav")){return Err("FIR requiere WAV".into())}Some(p)};
 self.opts.impulse=path;
 if self.opts.bit_perfect&&self.opts.impulse.is_some(){self.toggle_bit_perfect();}else{self.reopen();}
 }
 "preset"|"ab"|"apo"|"peq"|"q"|"crossfeed"|"balance"|"preamp"|"flat"=>{
 use audio_core::equalizer::{Settings,Filter,Kind};
 let mut eq=self.opts.equalizer;eq.enabled=true;
 match op{
 "preset"=>eq=*self.state.config.presets.get(rest).ok_or("Preset desconocido")?,
 "ab"=>{
 let mut b=if rest.is_empty(){self.library.compare.ok_or("Indica un preset")?}else{*self.state.config.presets.get(rest).ok_or("Preset desconocido")?};
 let rate=self.playback.as_ref().map_or(48000,|p|p.negotiated().sample_rate);
 if !rest.is_empty(){b.enabled=true;b.preamp=(b.preamp+self.opts.equalizer.level(rate)-b.level(rate)).clamp(-36.,18.);}
 self.library.compare=Some(self.opts.equalizer);eq=b;
 }
 "flat"=>eq=Settings::default(),
 "preamp"=>eq.preamp=rest.parse()?,
 "balance"=>eq.balance=rest.parse()?,
 "crossfeed"=>eq.crossfeed=rest.parse()?,
 "q"=>eq.q=rest.parse()?,
 "apo"=>eq=Settings::parse_apo(&music_library::text::read(std::path::Path::new(rest))?)?,
 "peq"=>{
 let slot=eq.filters.get_mut(pos(&mut args)?).ok_or("Filtro 1–20")?;
 let kind=match args.next(){Some("pk")=>Kind::Peak,Some("ls")=>Kind::LowShelf,Some("hs")=>Kind::HighShelf,_=>return Err("pk | ls | hs".into())};
 *slot=Filter{kind,hz:args.next().ok_or("Hz")?.parse()?,db:args.next().ok_or("dB")?.parse()?,q:args.next().ok_or("Q")?.parse()?};
 }
 _=>unreachable!()}
 if !eq.valid(){return Err("Ajuste fuera de rango".into())}
 self.opts.equalizer=eq;self.sync_eq();
 }
 "help"=>return Ok("root · scan · folders · folder · album · assign · collections · lists · new · add · show · play-list · shuffle · repeat · lyrics".into()),
 "root"=>{if rest.is_empty(){return Err("Falta la carpeta".into())}let p=PathBuf::from(rest).canonicalize()?;if !p.is_dir(){return Err("Elige una carpeta".into())}
 if !self.state.config.roots.contains(&p){self.state.config.roots.push(p);}
 self.state.config.save()?;self.scan();return Ok("Escaneando biblioteca…".into())}
 "roots"=>return Ok(format!("{:?}",self.state.config.roots)),
 "unroot"=>{let i=pos(&mut args)?;if i>=self.state.config.roots.len(){return Err("Raíz inválida".into())}let root=self.state.config.roots.remove(i);db.detach(&root)?;self.scan();}
 "scan"=>self.scan(),
 "search"=>{let t=db.search(rest,500,0)?;self.library.tracks=t;self.library.selected=0;return Ok(self.library.rows(500).into_iter().map(|(_,s)|s).collect::<Vec<_>>().join("\n"))}
 "folders"=>return Ok(db.folders()?.join("\n")),
 "folder"=>show=Some(db.in_folder(rest)?),
 "album"=>show=Some(db.album(id(&mut args)?)?),
 "assign"|"unassign"=>{let a=id(&mut args)?;let name=args.collect::<Vec<_>>().join(" ");db.assign(a,&name,op=="assign")?;}
 "collections"=>return Ok(format!("{:?}",db.collections()?)),
 "collection"=>show=Some(db.collection(id(&mut args)?)?),
 "lists"=>return Ok(format!("{:?}",db.lists()?)),
 "new"=>return Ok(format!("Lista #{}",db.create(rest)?)),
 "rename"=>db.rename(id(&mut args)?,&args.collect::<Vec<_>>().join(" "))?,
 "delete"=>db.delete(id(&mut args)?)?,
 "show"=>show=Some(db.list(id(&mut args)?)?),
 "add"|"add-album"|"remove"|"move"=>{
 let list=id(&mut args)?;let mut items=db.list(list)?;
 match op{"add"=>items.push(db.track(id(&mut args)?)?),"add-album"=>items.extend(db.album(id(&mut args)?)?),_=>{let i=pos(&mut args)?;if i>=items.len(){return Err("Posición inválida".into())}
 let e=items.remove(i);if op=="move"{let j=pos(&mut args)?;if j>items.len(){return Err("Destino inválido".into())}items.insert(j,e);}}}
 db.write_list(list,&items)?;
 }
 "import"=>{let p=PathBuf::from(rest);let n=p.file_stem().ok_or("Ruta inválida")?.to_string_lossy();return Ok(format!("Lista #{}",db.import(&p,&n)?))}
 "export"=>{let k=id(&mut args)?;db.export(k,&PathBuf::from(args.collect::<Vec<_>>().join(" ")))?;}
 "play-list"|"play-album"|"play-collection"|"track"|"play-results"=>{
 let t=match op{"play-list"=>db.list(id(&mut args)?)?,"play-album"=>db.album(id(&mut args)?)?,"play-collection"=>db.collection(id(&mut args)?)?,"track"=>vec![db.track(id(&mut args)?)?],_=>self.library.tracks.clone()};
 self.play_tracks(t);}
 "enqueue"|"play-next"=>{let e=QueueEntry::from_track(db.track(id(&mut args)?)?);let i=if op=="enqueue"{self.queue.len()}else{(self.current_idx+1).min(self.queue.len())};self.queue.insert(i,e);self.refresh();if self.playback.is_none(){self.start_track(i);}}
 "qmove"=>self.edit(pos(&mut args)?,Some(pos(&mut args)?))?,
 "qremove"=>self.edit(pos(&mut args)?,None)?,
 "history"=>return Ok(self.state.history.iter().map(|e|e.display_label.clone()).collect::<Vec<_>>().join("\n")),
 "shuffle"=>{self.state.config.shuffle=match args.next(){Some("off")=>Shuffle::Off,Some("album")=>Shuffle::Album,Some("track")=>Shuffle::Track,_=>return Err("off | track | album".into())};if let Some(seed)=args.next(){self.state.config.seed=seed.parse::<u64>()?&i64::MAX as u64;}self.mix_from(self.current_idx+1);self.refresh();}
 "repeat"=>{self.state.config.repeat=match rest{"off"=>Repeat::Off,"one"=>Repeat::One,"all"=>Repeat::All,_=>return Err("off | one | all".into())};self.refresh();}
 "lyrics"=>return Ok(if self.library.line.is_empty(){self.library.lyrics.plain.clone()}else{self.library.line.clone()}),
 "queue"=>return Ok(self.queue.iter().enumerate().map(|(i,e)|format!("{} {}",i+1,e.display_label)).collect::<Vec<_>>().join("\n")),
 "play"=>{if let Some(p)=&self.playback{p.resume()}else if !self.queue.is_empty(){self.start_track(self.current_idx);}},
 "pause"=>if let Some(p)=&self.playback{p.pause()},
 "next"=>self.next_track(),"prev"=>self.prev_track(),
 "stop"=>if let Some(p)=self.playback.take(){p.stop()?;},
 "status"=>return Ok(format!("{} · {:.3} s · {:?} · {:?}",self.queue.get(self.current_idx).map_or("—",|e|e.display_label.as_str()),self.playback.as_ref().map_or(0.,|p|p.position_secs()),self.state.config.shuffle,self.state.config.repeat)),
 _=>return Err("Comando desconocido. Escribe :help".into())
 }
        if let Some(t) = show {
            self.library.tracks = t;
            self.library.selected = 0;
            return Ok(format!("{} pistas", self.library.tracks.len()));
        }
        Ok("OK".into())
    }
}
