use crate::{app::App, config, ipc};
use souvlaki::{
    MediaControlEvent as Event, MediaControls, MediaMetadata, MediaPlayback, MediaPosition,
    PlatformConfig,
};
use std::{
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};
#[derive(Default)]
pub struct System {
    inbox: Option<Receiver<ipc::Message>>,
    media: Option<MediaControls>,
    events: Option<Receiver<Event>>,
    last: Option<(u64, bool, u64)>,
    art: Option<String>,
    last_poll: Option<Instant>,
}
impl App {
    pub fn attach_system(&mut self, hwnd: Option<*mut std::ffi::c_void>) {
        self.system.inbox = Some(ipc::start());
        if cfg!(windows) && hwnd.is_none_or(|p| p.is_null()) {
            return;
        }
        if cfg!(target_os = "linux") && std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
            return;
        }
        let Ok(mut media) = MediaControls::new(PlatformConfig {
            display_name: "Terminal Hi-Fi",
            dbus_name: "TerminalHiFi",
            hwnd,
        }) else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        if media
            .attach(move |event| {
                let _ = tx.send(event);
            })
            .is_ok()
        {
            self.system.media = Some(media);
            self.system.events = Some(rx);
        }
    }
    pub fn poll_system(&mut self) {
        while let Some((cmd, tx)) = self.system.inbox.as_ref().and_then(|r| r.try_recv().ok()) {
            let reply = if let Some(query) = cmd.strip_prefix("search ") {
                self.state
                    .db
                    .as_ref()
                    .and_then(|d| d.search(query, 500, 0).ok())
                    .unwrap_or_default()
                    .into_iter()
                    .map(|t| format!("{} {}", t.id, t.label()))
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                self.command(&cmd)
                    .unwrap_or_else(|e| format!("Error · {e}"))
            };
            let _ = tx.send(reply);
        }
        while let Some(event) = self.system.events.as_ref().and_then(|r| r.try_recv().ok()) {
            match event {
                Event::Play => {
                    let _ = self.command("play");
                }
                Event::Pause => {
                    let _ = self.command("pause");
                }
                Event::Toggle => self.toggle_pause(),
                Event::Previous => self.prev_track(),
                Event::Next => self.next_track(),
                Event::Stop => {
                    let _ = self.command("stop");
                }
                Event::SetPosition(p) => {
                    if let Some(pb) = &self.playback {
                        pb.seek_secs(p.0.as_secs_f64())
                    }
                }
                _ => {}
            }
        }
        if self
            .system
            .last_poll
            .is_some_and(|t| t.elapsed() < Duration::from_millis(350))
        {
            return;
        }
        self.system.last_poll = Some(Instant::now());
        let Some(media) = self.system.media.as_mut() else {
            return;
        };
        let Some(pb) = self.playback.as_ref().filter(|p| !p.is_finished()) else {
            if self.system.last.take().is_some() {
                let _ = media.set_playback(MediaPlayback::Stopped);
            }
            return;
        };
        let entry = pb.entry_id();
        let sec = pb.position_secs().max(0.);
        let key = (entry, pb.is_paused(), sec as u64);
        let changed = self.system.last.is_none_or(|v| v.0 != entry);
        if changed {
            self.system.art = None;
        }
        let got_art = self.system.art.is_none() && self.cover.image().is_some();
        if !got_art && self.system.last == Some(key) {
            return;
        }
        if got_art && let Some(img) = self.cover.image() {
            let dir = config::directory(true).join("covers");
            let _ = std::fs::create_dir_all(&dir);
            let p = dir.join(format!("{:x}.png", md5::compute(img.as_raw())));
            if p.exists() || img.save(&p).is_ok() {
                self.system.art = Some(file_url(&p));
            }
        }
        if changed || got_art {
            let meta = pb.metadata();
            let title = meta.display_title(&pb.current_path());
            let _ = media.set_metadata(MediaMetadata {
                title: Some(&title),
                album: meta.album.as_deref(),
                artist: meta.artist.as_deref(),
                cover_url: self.system.art.as_deref(),
                duration: pb.duration_secs().map(Duration::from_secs_f64),
            });
        }
        let progress = Some(MediaPosition(Duration::from_secs_f64(sec)));
        let _ = media.set_playback(if pb.is_paused() {
            MediaPlayback::Paused { progress }
        } else {
            MediaPlayback::Playing { progress }
        });
        self.system.last = Some(key);
    }
}

fn file_url(p: &std::path::Path) -> String {
    let path = p.to_string_lossy().replace(char::from(92), "/");
    let path = path.strip_prefix("//?/").unwrap_or(&path);
    let mut url = String::from(if path.starts_with('/') {
        "file://"
    } else {
        "file:///"
    });
    for c in path.bytes() {
        if c.is_ascii_alphanumeric() || b"/:-_.~".contains(&c) {
            url.push(c as char)
        } else {
            use std::fmt::Write;
            let _ = write!(url, "%{c:02X}");
        }
    }
    url
}
#[test]
fn local_art_paths() {
    assert_eq!(
        file_url(std::path::Path::new("C:/Mi música/a.png")),
        "file:///C:/Mi%20m%C3%BAsica/a.png"
    );
    assert_eq!(
        file_url(std::path::Path::new("/a b/a.png")),
        "file:///a%20b/a.png"
    );
}
