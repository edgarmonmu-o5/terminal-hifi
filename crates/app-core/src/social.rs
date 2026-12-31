//! Opt-in only. No remote requests or credential lookups with default settings.
use crate::app::App;
use serde_json::json;
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Default)]
pub struct Presence {
    entry: Option<u64>,
    since: u64,
    heard: f64,
    tick: Option<Instant>,
    sent: bool,
    discord: Option<std::sync::mpsc::Sender<Activity>>,
    playing: bool,
}
fn epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn encode(v: &str) -> String {
    v.bytes()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                (c as char).to_string()
            } else {
                format!("%{c:02X}")
            }
        })
        .collect()
}
fn post(url: &str, header: &str, data: &str) {
    let mut c = Command::new("curl");
    c.args([
        "-q",
        "--fail",
        "--silent",
        "--max-time",
        "10",
        "--config",
        "-",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x08000000);
    }
    if header.contains(['\r', '\n', '"', '\\']) {
        return;
    }
    if let Ok(mut child) = c.spawn() {
        if let Some(mut input) = child.stdin.take() {
            let _ = writeln!(
                input,
                "url = {url}\nheader = {}\ndata-binary = {}",
                json!(header),
                json!(data)
            );
        }
        let _ = child.wait();
    }
}
fn scrobble(last: bool, listen: bool, artist: &str, title: &str, when: u64) {
    use std::env::var;
    if listen && let Ok(token) = var("LISTENBRAINZ_TOKEN") {
        let body = json!({"listen_type":"single","payload":[{"listened_at":when,"track_metadata":{"artist_name":artist,"track_name":title}}]});
        if !token.is_empty() && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            let mut c = Command::new("curl");
            c.args([
                "-q",
                "--fail",
                "--silent",
                "--max-time",
                "10",
                "--header",
                "Content-Type: application/json",
                "--config",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(0x08000000);
            }
            if let Ok(mut child) = c.spawn() {
                if let Some(mut input) = child.stdin.take() {
                    let _ = writeln!(
                        input,
                        "url = https://api.listenbrainz.org/1/submit-listens\nheader = \"Authorization: Token {token}\"\ndata-binary = {}",
                        json!(body.to_string())
                    );
                }
                let _ = child.wait();
            }
        }
    }
    if last
        && let (Ok(api), Ok(secret), Ok(session)) = (
            var("LASTFM_API_KEY"),
            var("LASTFM_SECRET"),
            var("LASTFM_SESSION"),
        )
    {
        let ts = when.to_string();
        let fields = [
            ("api_key", api.as_str()),
            ("artist", artist),
            ("method", "track.scrobble"),
            ("sk", session.as_str()),
            ("timestamp", &ts),
            ("track", title),
        ];
        let signature = fields
            .iter()
            .map(|(k, v)| format!("{k}{v}"))
            .collect::<String>()
            + &secret;
        let body = fields
            .iter()
            .map(|(k, v)| format!("{k}={}", encode(v)))
            .collect::<Vec<_>>()
            .join("&");
        post(
            "https://ws.audioscrobbler.com/2.0/",
            "Content-Type: application/x-www-form-urlencoded",
            &format!("{body}&api_sig={:x}", md5::compute(signature)),
        );
    }
}
fn packet(s: &mut impl Write, op: u32, payload: serde_json::Value) -> std::io::Result<()> {
    let data = payload.to_string();
    s.write_all(&op.to_le_bytes())?;
    s.write_all(&(data.len() as u32).to_le_bytes())?;
    s.write_all(data.as_bytes())
}
fn ack(s: &mut impl Read) -> std::io::Result<()> {
    let mut header = [0; 8];
    s.read_exact(&mut header)?;
    let n = u32::from_le_bytes(header[4..].try_into().unwrap());
    if n > 65536 {
        return Err(std::io::Error::other("Discord RPC"));
    }
    s.read_exact(&mut vec![0; n as usize])
}
type Activity = Option<(String, String)>;
fn discord(rx: std::sync::mpsc::Receiver<Activity>) -> std::io::Result<()> {
    let Ok(id) = std::env::var("DISCORD_CLIENT_ID") else {
        return Ok(());
    };
    #[cfg(unix)]
    let mut s = {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .ok_or_else(|| std::io::Error::other("XDG_RUNTIME_DIR"))?;
        let s = std::os::unix::net::UnixStream::connect(
            std::path::PathBuf::from(base).join("discord-ipc-0"),
        )?;
        s.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
        s
    };
    #[cfg(windows)]
    let mut s = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(r"\\.\pipe\discord-ipc-0")?;
    packet(&mut s, 0, json!({"v":1,"client_id":id}))?;
    ack(&mut s)?;
    for (i, item) in rx.into_iter().enumerate() {
        let activity = item.map(|(artist, title)| json!({"details":title,"state":artist,"type":2}));
        packet(
            &mut s,
            1,
            json!({"cmd":"SET_ACTIVITY","args":{"pid":std::process::id(),"activity":activity},"nonce":i.to_string()}),
        )?;
        ack(&mut s)?;
    }
    Ok(())
}
impl App {
    pub fn poll_presence(&mut self) {
        let cfg = &self.state.config;
        if !(cfg.discord || cfg.lastfm || cfg.listenbrainz) {
            return;
        }
        let p = &mut self.presence;
        let pb = self
            .playback
            .as_ref()
            .filter(|pb| !pb.is_finished() && !pb.is_paused());
        let Some(pb) = pb else {
            if p.playing
                && let Some(tx) = &p.discord
            {
                let _ = tx.send(None);
            }
            p.playing = false;
            p.tick = None;
            return;
        };
        let id = pb.entry_id();
        let changed = p.entry != Some(id);
        if changed {
            p.entry = Some(id);
            p.since = epoch();
            p.sent = false;
            p.heard = 0.;
            p.tick = None;
        }
        if cfg.discord && (changed || !p.playing) {
            let sender = p.discord.get_or_insert_with(|| {
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _ = discord(rx);
                });
                tx
            });
            let _ = sender.send(Some((
                self.current_meta.display_artist().into(),
                self.current_meta.display_title(&pb.current_path()),
            )));
        }
        p.playing = true;
        if let Some(t) = p.tick.replace(Instant::now()) {
            p.heard += t.elapsed().as_secs_f64().min(2.);
        }
        if !p.sent
            && (cfg.lastfm || cfg.listenbrainz)
            && let Some(d) = pb.duration_secs()
            && d >= 30.
            && p.heard >= (d / 2.).min(240.)
            && let (Some(artist), Some(title)) = (
                self.current_meta.artist.clone(),
                self.current_meta.title.clone(),
            )
        {
            p.sent = true;
            let (last, listen, when) = (cfg.lastfm, cfg.listenbrainz, p.since);
            std::thread::spawn(move || scrobble(last, listen, &artist, &title, when));
        }
    }
}
