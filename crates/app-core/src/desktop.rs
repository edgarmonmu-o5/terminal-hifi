//! Native controller. All mutations run on the owning UI thread. Read-only
//! queries and thumbnail extraction may run on separate pool threads.
use crate::{
    app::App,
    browser::collect_audio_files,
    config::{self, Config},
};
use audio_core::{Player, ReplayGainMode};
use music_library::Result;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub fn init(hwnd: usize) -> Result<App> {
    let mut cfg = Config::read()?;
    cfg.bit_perfect=false;
    cfg.volume=0.72;
    cfg.theme="dark".into();
    cfg.device=Some("demo".into());
    let mut app = App::new(Player::new(Box::new(crate::null_sink::Sink)), cfg.options(), vec![]);
    app.attach(cfg, true)?;
    app.browser.close();
    if let Some(db)=&app.state.db {
        let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() as i64;
        let albums=[("Luz del Norte","Bosque de niebla"),("Marea Azul","Latitudes"),("Elia Sol","Umbral")];
        for i in 0..363 {
            if i%18==8||i%11==6||i%9==5{continue}
            for j in 0..(3+(i*i*3+i*5+7)%19) {
                let (artist,album)=albums[((i+j)%3) as usize];
                db.listen(now-i*86400000-j*245000,212000,&format!("demo-{i}-{j}"),artist,album)?;
            }
        }
    }
    if hwnd != 0 {
        app.attach_system(Some(hwnd as *mut _));
    }
    if !app.queue.is_empty() {
        app.start_track(app.current_idx);
    }
    Ok(app)
}
fn string(v: &Value, k: &str) -> Result<String> {
    Ok(v[k].as_str().ok_or("Falta texto")?.to_owned())
}
fn num(v: &Value, k: &str) -> Result<f64> {
    v[k].as_f64().ok_or_else(|| "Falta número".into())
}
fn idx(v: &Value) -> Result<usize> {
    Ok(usize::try_from(v["id"].as_u64().ok_or("Falta índice")?)?)
}
fn flag(v: &Value, k: &str) -> Result<bool> {
    v[k].as_bool().ok_or_else(|| "Falta opción".into())
}
fn windows_path(p: &Path) -> String {
    let s = p.to_string_lossy();
    s.strip_prefix(r"\\?\")
        .filter(|v| !v.starts_with("UNC"))
        .unwrap_or(&s)
        .to_string()
}
pub fn query(v: &Value) -> Result<Value> {
    let text = v["text"].as_str().unwrap_or_default();
    // Filesystem queries run on a worker. They do not need the catalog
    // connection or the controller's thread-local browser.
    match v["op"].as_str().unwrap_or_default() {
        "directory" => {
            let mut b = crate::browser::FileBrowser::empty();
            if let Some(n) = v["bookmark"].as_u64() {
                b.jump_bookmark(n as u8);
            } else if text.is_empty() {
                b.jump_bookmark(5);
            } else {
                let path = PathBuf::from(text);
                if !path.is_dir() {
                    return Err("Carpeta no disponible. Revisa la unidad o inicia WSL.".into());
                }
                b.open_at(Some(path));
            }
            return Ok(
                json!({"path":b.current_dir(),"error":b.error_msg(),"items":b.visible_entries().into_iter().map(|e|json!({"name":e.name,"kind":format!("{:?}",e.kind),"path":e.path,"detail":e.badge})).collect::<Vec<_>>()}),
            );
        }
        "resolve-root" => {
            let p = Path::new(text).canonicalize()?;
            if !p.is_dir() {
                return Err("Elige una carpeta".into());
            }
            std::fs::read_dir(&p)?;
            return Ok(json!(p));
        }
        "expand" => {
            let mut paths = Vec::new();
            for path in v["paths"].as_array().ok_or("Faltan rutas")? {
                collect_audio_files(Path::new(path.as_str().ok_or("Ruta inválida")?), &mut paths);
            }
            return Ok(json!(paths));
        }
        _ => {}
    }
    let db = config::database()?;
    let id = || -> Result<i64> { Ok(v["id"].as_i64().ok_or("Falta ID")?) };
    Ok(match v["op"].as_str().unwrap_or_default() {
        "search" => json!(db.search(text, 500, v["offset"].as_u64().unwrap_or(0) as usize)?),
        "stats" => json!(db.summary()?),
        "genres" => json!(db.genres()?),
        "genre" => json!(db.in_genre(text)?),
        "lists" => json!(db.lists()?),
        "list" => json!(db.list(id()?)?),
        "album" => json!(db.album(id()?)?),
        "collections" => json!(db.collections()?),
        "collection" => json!(db.collection(id()?)?),
        "folders" => json!(db.folders()?),
        "folder" => json!(db.in_folder(text)?),
        "cover" => {
            let path = PathBuf::from(text);
            let Some(bytes) = audio_core::read_cover_art(&path) else {
                return Ok(Value::Null);
            };
            let dir = config::directory(true).join("covers");
            std::fs::create_dir_all(&dir)?;
            let file = dir.join(format!(
                "{:x}-{}.png",
                md5::compute(&bytes),
                if v["large"] == true { 1024 } else { 240 }
            ));
            if !file.exists() {
                let size = if v["large"] == true { 1024 } else { 240 };
                let img = image::load_from_memory(&bytes)?.thumbnail(size, size);
                // The shelf, song list and history can request the same cover
                // concurrently. Never hand WinUI a partially written PNG.
                use std::sync::atomic::{AtomicU64, Ordering};
                static NEXT: AtomicU64 = AtomicU64::new(0);
                let temp = file.with_extension(format!(
                    "{}-{}.tmp.png",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                if let Err(e) = img.save(&temp) {
                    let _ = std::fs::remove_file(&temp);
                    return Err(e.into());
                }
                if let Err(e) = std::fs::rename(&temp, &file) {
                    let _ = std::fs::remove_file(&temp);
                    if !file.is_file() {
                        return Err(e.into());
                    }
                }
            }
            json!(windows_path(&file))
        }
        _ => return Err("Consulta desconocida".into()),
    })
}
impl App {
    pub fn create_folder(&mut self, path: &Path) -> Result<()> {
        let name = path.file_name().ok_or("Falta el nombre")?;
        let parent = path
            .parent()
            .ok_or("Falta la carpeta padre")?
            .canonicalize()?;
        if !self
            .state
            .config
            .roots
            .iter()
            .any(|p| parent.starts_with(p))
        {
            return Err("Elige una ubicación dentro de la biblioteca".into());
        }
        std::fs::create_dir(parent.join(name))?;
        self.scan();
        Ok(())
    }
    pub fn telemetry(&mut self, out: &mut [f32; 76]) {
        self.tick();
        out.fill(0.);
        out[..64].copy_from_slice(&self.spectrum);
        out[64..66].copy_from_slice(&self.current_meter.rms_db);
        out[66..68].copy_from_slice(&self.current_meter.peak_db);
        out[71] = self.opts.software_volume;
        out[72] = self.opts.muted as u8 as f32;
        if let Some(p) = &self.playback {
            out[68] = p.position_secs() as f32;
            out[69] = p.duration_secs().unwrap_or_default() as f32;
            out[70] = if p.is_finished() {
                0.
            } else if p.is_paused() {
                1.
            } else {
                2.
            };
            if !p.is_finished() {
                out[71] = p.volume();
            }
            out[72] = p.is_muted() as u8 as f32;
            out[73] = self
                .current_signal_path
                .as_ref()
                .is_some_and(|s| s.bit_perfect_verified) as u8 as f32;
        }
        #[cfg(windows)]
        if let Some(level) = self.endpoint_level() {
            out[71] = level;
            if self.endpoint_muted() {
                out[72] = 1.;
            }
        }
        out[74] = self.current_idx as f32;
        out[75] = self.library.scanning() as u8 as f32;
    }
    pub fn snapshot(&self) -> Value {
        let m = &self.current_meta;
        let item = self.queue.get(self.current_idx);
        let path = item.map(|e| e.path.clone()).unwrap_or_default();
        let stages = self
            .current_signal_path
            .as_ref()
            .map(|s| {
                s.stages
                    .iter()
                    .map(|x| json!({"name":x.stage,"detail":x.detail,"lossless":x.lossless}))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let format = self
            .current_signal_path
            .as_ref()
            .map(|s| {
                if s.output_backend == "ASIO"
                    && s.source_codec.starts_with("DSD")
                    && !s.dsd_to_pcm_active
                {
                    format!(
                        "DSD{} · ASIO nativo · 1 bit",
                        s.source_sample_rate as u64 * 16 / 44100
                    )
                } else if s.is_dop {
                    format!(
                        "DSD{} · DoP · {} Hz",
                        s.source_sample_rate as u64 * 16 / 44100,
                        s.source_sample_rate
                    )
                } else {
                    format!(
                        "{} · {} bit · {} Hz · {} ch",
                        s.source_codec, s.source_bits, s.source_sample_rate, s.source_channels
                    )
                }
            })
            .unwrap_or_default();
        let palette = self.cover.palette;
        json!({
            "title":if item.is_some(){m.display_title(&path)}else{"Elige una pista".into()},
            "artist":m.display_artist(),"album":m.display_album(),"genre":m.genre,
            "albumId":item.map(|e|e.album),"year":m.year,"disc":m.disc_number,"track":m.track_number,"path":path,
            "tint":palette.map(|p|p.primary),"undertone":palette.map(|p|p.secondary),
            "coverPending":self.cover.pending(),"lyricsReady":self.library.lyrics_ready(&path),
            "line":self.library.line,"lineIndex":self.library.line_index,
            "format":format,"signal":stages,"entry":item.map(|i|i.source.entry),
            "shuffle":self.state.config.shuffle,"repeat":self.state.config.repeat,
            "status":self.status_message,"scan":self.library.message,"bit":self.opts.bit_perfect,
            "volumeMode":if self.windows_endpoint() && !self.opts.bit_perfect {Some("Volumen de Windows")} else {self.playback.as_ref().map(|p|p.volume_mode().label())},
            "fixedVolume":self.playback.as_ref().is_some_and(|p|!p.is_finished() && p.volume_mode()==audio_core::VolumeControlMode::LockedBitPerfect),
            "device":self.opts.device,"output":self.playback.as_ref().map(|p|&p.negotiated().device_name),
            "eq":self.eq_enabled(),"band":self.eq_band,
            "revision":self.queue_revision,"queueSize":self.queue.len(),"selection":self.queue_selected
        })
    }
    pub fn request(&mut self, v: Value) -> Result<Value> {
        let text = || string(&v, "text");
        let x = || num(&v, "value");
        match v["op"].as_str().unwrap_or_default() {
            "state" => return Ok(self.snapshot()),
            "browser" => {
                if let Some(n) = v["bookmark"].as_u64() {
                    self.browser.jump_bookmark(n as u8);
                } else if let Some(path) = v["text"].as_str() {
                    self.browser
                        .open_at((!path.is_empty()).then(|| PathBuf::from(path)));
                } else {
                    self.browser.refresh();
                }
                return Ok(
                    json!({"path":self.browser.current_dir(),"error":self.browser.error_msg(),"items":self.browser.visible_entries().iter().map(|e|json!({"name":e.name,"kind":format!("{:?}",e.kind),"path":e.path,"detail":e.badge})).collect::<Vec<_>>()}),
                );
            }
            "palette" => {
                self.open_library();
                self.library.query = text()?;
                self.submit();
                let l = &self.library;
                return Ok(
                    json!({"message":l.message,"items":l.rows(500).into_iter().map(|(i,t)|json!({"id":i,"name":t})).collect::<Vec<_>>() }),
                );
            }
            "pick" => {
                self.library.selected = idx(&v)?;
                self.submit();
                let l = &self.library;
                return Ok(
                    json!({"open":l.open,"message":l.message,"items":l.rows(500).into_iter().map(|(i,t)|json!({"id":i,"name":t})).collect::<Vec<_>>() }),
                );
            }
            "dismiss" => {
                self.library.open = false;
                self.browser.close();
            }
            "list-play" => {
                let list = self
                    .state
                    .db
                    .as_ref()
                    .ok_or("Sin biblioteca")?
                    .list(v["list"].as_i64().ok_or("Falta la lista")?)?;
                let i = idx(&v)?;
                if i >= list.len() {
                    return Err("Pista inválida".into());
                }
                self.play_tracks(list.into_iter().skip(i).collect());
            }
            "queue-next" => {
                let i = idx(&v)?;
                if i != self.current_idx {
                    let to = if i < self.current_idx {
                        self.current_idx
                    } else {
                        self.current_idx + 1
                    };
                    self.edit(i, Some(to))?;
                }
            }
            "clear-filter" => {
                let slot = self
                    .opts
                    .equalizer
                    .filters
                    .get_mut(idx(&v)?)
                    .ok_or("Filtro inválido")?;
                *slot = Default::default();
                self.sync_eq();
            }

            "config" => {
                self.state.config.capture(&self.opts);
                // Expose this window's live choice without overwriting the TUI preference.
                let mut value = serde_json::to_value(&self.state.config)?;
                value["bit_perfect"] = json!(self.opts.bit_perfect);
                return Ok(value);
            }
            "queue" => return Ok(json!(self.queue)),
            "history" => return Ok(json!(self.state.history)),
            "lyrics" => return Ok(json!(self.library.lyrics)),
            "devices" => {
                return Ok(json!(
                    self.player
                        .list_devices()?
                        .iter()
                        .map(|d| json!({"id":d.id,"name":d.name}))
                        .collect::<Vec<_>>()
                ));
            }
            "device" => {
                let dev = text()?;
                self.opts.device = (!dev.is_empty()).then_some(dev);
                #[cfg(windows)]
                {
                    if self.windows_endpoint() {
                        self.opts.bit_perfect = false;
                        self.opts.allow_resample_fallback = true;
                    }
                    self.watch_device();
                }
                self.reopen();
            }
            "register-root" => {
                let path = PathBuf::from(text()?);
                if !path.is_absolute() {
                    return Err("Se requiere una ruta absoluta".into());
                }
                if !self.state.config.roots.contains(&path) {
                    self.state.config.roots.push(path);
                    self.state.config.save()?;
                }
                self.scan();
            }
            "open" | "append" => {
                let mut files = vec![];
                for path in v["paths"].as_array().ok_or("Faltan rutas")? {
                    let path = Path::new(path.as_str().ok_or("Ruta inválida")?);
                    if v["expanded"] == true {
                        if audio_core::is_supported_audio_path(path) {
                            files.push(path.to_path_buf());
                        }
                    } else {
                        collect_audio_files(path, &mut files);
                    }
                }
                if files.is_empty() {
                    return Err("No se encontró audio".into());
                }
                if v["op"] == "open" {
                    self.replace_queue_and_play(files, 0)
                } else {
                    self.enqueue_paths(files, "WinUI")
                }
            }
            "select" => {
                let i = idx(&v)?;
                if i >= self.queue.len() {
                    return Err("Posición inválida".into());
                }
                self.start_track(i)
            }
            "playIds" => {
                let db = self.state.db.as_ref().ok_or("Sin catálogo")?;
                let tracks = v["ids"]
                    .as_array()
                    .ok_or("Faltan pistas")?
                    .iter()
                    .map(|id| db.track(id.as_i64().ok_or("ID")?))
                    .collect::<Result<Vec<_>>>()?;
                self.play_tracks(tracks);
            }
            "seek" => {
                if let Some(p) = &self.playback {
                    p.seek_secs(x()?.max(0.))
                }
            }
            "relative" => self.seek_relative(x()?),
            "toggle" => self.toggle_pause(),
            "mute" => self.toggle_mute(),
            "volume" => {
                let target = x()?.clamp(0., 1.) as f32;
                #[cfg(windows)]
                if self.write_level(target) {
                    return Ok(Value::Null);
                }
                let now = self
                    .playback
                    .as_ref()
                    .filter(|p| !p.is_finished())
                    .map_or(self.opts.software_volume, |p| p.volume());
                self.adjust_volume(target - now);
            }
            "bit" => self.toggle_bit_perfect(),
            "timing" => self.toggle_wasapi_timing(),
            "analyze" => self.analyze_current_replaygain(),
            "rg" => self.cycle_replay_gain(),
            "eq" => self.toggle_eq(),
            "reset" => self.reset_eq(),
            "band" => self.set_band(idx(&v)?, (x()? * 2.).round() / 2.),
            "replay" => {
                self.opts.replay_gain_mode = match text()?.as_str() {
                    "track" => ReplayGainMode::Track,
                    "album" => ReplayGainMode::Album,
                    "off" => ReplayGainMode::Off,
                    _ => return Err("Modo inválido".into()),
                };
                self.opts.preamp_db = x()?.clamp(-15., 15.) as f32;
                self.opts.prevent_clipping = flag(&v, "protect")?;
                if self.opts.bit_perfect && self.opts.replay_gain_mode != ReplayGainMode::Off {
                    self.toggle_bit_perfect()
                } else {
                    self.reopen()
                }
            }
            "settings" => {
                let mut c = self.state.config.clone();
                c.theme = string(&v, "theme")?;
                c.material = string(&v, "material")?;
                c.transparency = x()?.clamp(0., 1.) as f32;
                c.lastfm = flag(&v, "lastfm")?;
                c.listenbrainz = flag(&v, "listenbrainz")?;
                c.discord = flag(&v, "discord")?;
                c.capture(&self.opts);
                c.save()?;
                self.state.config = c;
            }
            "command" => return Ok(json!(self.command(&text()?)?)),
            _ => return Err("Operación desconocida".into()),
        }
        Ok(Value::Null)
    }
}

#[test]
fn directory_query_is_isolated_and_does_not_fall_back_to_another_directory() {
    let base = std::env::temp_dir().join(format!("thfi-dir-{}", std::process::id()));
    std::fs::create_dir_all(base.join("Álbum")).unwrap();
    let data = query(&json!({"op":"directory","text":base})).unwrap();
    assert!(
        data["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["name"] == "Álbum")
    );
    assert!(query(&json!({"op":"directory","text":base.join("absent")})).is_err());
    std::fs::remove_dir_all(base).unwrap();
}
