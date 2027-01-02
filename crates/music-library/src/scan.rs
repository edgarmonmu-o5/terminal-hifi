use super::*;
use lofty::prelude::AudioFile;
fn walk(
    dir: &Path,
    files: &mut HashSet<PathBuf>,
    sheets: &mut Vec<PathBuf>,
) -> std::io::Result<()> {
    for item in fs::read_dir(dir)? {
        let Ok(item) = item else {
            continue;
        };
        let Ok(kind) = item.file_type() else {
            continue;
        };
        let path = item.path();
        if kind.is_dir() {
            // A protected or unreachable sibling should not hide the rest of a drive.
            let _ = walk(&path, files, sheets);
        } else if kind.is_file() {
            if audio_core::is_supported_audio_path(&path) {
                files.insert(path);
            } else if path
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("cue"))
            {
                sheets.push(path)
            }
        }
    }
    Ok(())
}
fn digest(path: &Path) -> Result<String> {
    let mut f = fs::File::open(path)?;
    let mut h = blake3::Hasher::new();
    let mut buf = [0; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().to_string())
}
fn inspect(path: &Path, mut parts: Vec<Source>, folder_cover: Option<String>) -> Vec<Track> {
    let m = audio_core::read_metadata(path);
    let mut t = Track {
        genre: m.genre.clone().unwrap_or_default(),
        disc: m.disc_number.unwrap_or(1),
        year: m.year.unwrap_or(0),
        format: m.codec.clone(),
        album_artist: m
            .album_artist
            .clone()
            .or_else(|| m.artist.clone())
            .unwrap_or_default(),
        cover: audio_core::metadata::read_embedded_cover_art(path)
            .map(|v| blake3::hash(&v).to_string())
            .or(folder_cover),
        available: true,
        ..Default::default()
    };
    if let Ok(f) = lofty::read_from_path(path) {
        let props = f.properties();
        t.rate = props.sample_rate().unwrap_or_default();
        t.bits = props.bit_depth().unwrap_or_default().into();
        t.channels = props.channels().unwrap_or_default().into();
        t.duration_ms = props.duration().as_millis() as u64;
    }
    if let Some(rate) = audio_core::peek_dsd_rate(path) {
        t.rate = rate;
        t.bits = 1;
    }
    if (t.rate == 0 || t.channels == 0 || t.duration_ms == 0 || t.bits == 1)
        && let Ok(decoder) = audio_core::open_decoder(path)
    {
        let f = decoder.format();
        let c = decoder.codec_info();
        t.channels = f.channels;
        t.rate = c.dsd_native_rate.unwrap_or(f.sample_rate);
        t.format = c.codec_name;
        if c.dsd_native_rate.is_some() {
            t.bits = 1;
        } else if !f.is_float {
            t.bits = f.bits_per_sample;
        }
        if let Some(frames) = decoder.total_frames() {
            t.duration_ms = frames.saturating_mul(1000) / u64::from(f.sample_rate.max(1));
        }
    }
    if parts.is_empty() {
        parts.push(path.to_owned().into())
    }
    let mut out = vec![];
    for mut s in parts {
        let mut item = t.clone();
        s.path = path.to_owned();
        if s.title.is_none() {
            s.title = Some(m.display_title(path));
        }
        if s.artist.is_none() {
            s.artist = m.artist.clone().or_else(|| m.album_artist.clone());
        }
        if s.album.is_none() {
            s.album = m.album.clone().or_else(|| {
                path.parent()?
                    .file_name()
                    .map(|v| v.to_string_lossy().to_string())
            });
        }
        s.number = s.number.or(m.track_number);
        item.duration_ms = s
            .end75
            .map(|v| v * 1000 / 75)
            .unwrap_or(t.duration_ms)
            .saturating_sub(s.start75 * 1000 / 75);
        item.source = s;
        out.push(item);
    }
    out
}
impl Library {
    pub fn detach(&self, root: &Path) -> Result<()> {
        self.db.execute(
            "UPDATE files SET available=0 WHERE root=?",
            [root.to_string_lossy()],
        )?;
        Ok(())
    }
    pub fn scan(&self, roots: &[PathBuf]) -> Result<usize> {
        let mut files = HashSet::new();
        let mut sheets = vec![];
        let mut online = Vec::new();
        for r in roots {
            let Ok(root) = r.canonicalize() else {
                self.db.execute(
                    "UPDATE files SET available=0 WHERE root=?",
                    [r.to_string_lossy()],
                )?;
                continue;
            };
            if walk(&root, &mut files, &mut sheets).is_ok() {
                online.push(root)
            }
        }
        let mut cues: HashMap<PathBuf, Vec<Source>> = HashMap::new();
        sheets.sort();
        for sheet in sheets {
            if let Ok(tracks) = text::cue(&sheet) {
                for t in tracks {
                    if let Ok(path) = t.path.canonicalize() {
                        cues.entry(path).or_default().push(t);
                    }
                }
            }
        }
        let mut paths: Vec<_> = files.iter().collect();
        paths.sort();
        // Inspect the directory once per album. New unrelated siblings must not
        // trigger a full rehash of all existing (possibly multi-GB) audio files.
        let mut covers = HashMap::new();
        let mut count = 0;
        for path in paths {
            let Some(root) = online.iter().find(|r| path.starts_with(r)) else {
                continue;
            };
            let Some(name) = path.to_str() else { continue };
            let Some(folder) = path.parent() else {
                continue;
            };
            let Ok(meta) = path.metadata() else { continue };
            let parts = cues.remove(path).unwrap_or_default();
            let (art_stamp, art_path, art_hash) = covers.entry(folder).or_insert_with(|| {
                let art = audio_core::metadata::folder_cover_path(path);
                let stamp = art.as_ref().and_then(|p| {
                    p.metadata()
                        .ok()
                        .map(|m| (p.clone(), m.len(), m.modified().ok()))
                });
                (stamp, art, std::sync::OnceLock::new())
            });
            let stamp = format!(
                "genre1:{}:{:?}:{:?}:{}",
                meta.len(),
                meta.modified().ok(),
                art_stamp,
                serde_json::to_string(&parts)?
            );
            let old = self
                .db
                .query_row(
                    "SELECT id,stamp,available,root FROM files WHERE path=?",
                    [name],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, bool>(2)?,
                            r.get::<_, String>(3)?,
                        ))
                    },
                )
                .optional()?;
            if let Some((_, saved, available, oldroot)) = &old
                && *saved == stamp
            {
                if !available || Path::new(oldroot) != root {
                    self.db.execute(
                        "UPDATE files SET available=1,root=? WHERE path=?",
                        params![root.to_string_lossy(), name],
                    )?;
                }
                continue;
            }
            let Ok(hash) = digest(path) else { continue };
            let folder_cover = art_hash
                .get_or_init(|| art_path.as_ref().and_then(|p| digest(p).ok()))
                .clone();
            let tracks = inspect(path, parts, folder_cover);
            let tx = self.db.unchecked_transaction()?;
            if old.is_none() {
                let other = tx
                    .prepare("SELECT id,path FROM files WHERE hash=?")?
                    .query_map([&hash], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                if let [(id, prior)] = other.as_slice()
                    && online.iter().any(|r| Path::new(prior).starts_with(r))
                    && !files.contains(Path::new(prior))
                    && matches!(Path::new(prior).try_exists(), Ok(false))
                {
                    tx.execute("UPDATE files SET path=? WHERE id=?", params![name, id])?;
                }
            }
            let id:i64=tx.query_row("INSERT INTO files(path,folder,root,stamp,hash,available) VALUES(?,?,?,?,?,1) ON CONFLICT(path) DO UPDATE SET folder=excluded.folder, root=excluded.root, stamp=excluded.stamp, hash=excluded.hash, available=1 RETURNING id",params![name,folder.to_string_lossy(),root.to_string_lossy(),stamp,hash],|r|r.get(0))?;
            let prior: Option<i64> = tx
                .query_row("SELECT album FROM tracks WHERE file=? LIMIT 1", [id], |r| {
                    r.get(0)
                })
                .optional()?;
            tx.execute("UPDATE tracks SET active=0 WHERE file=?", [id])?;
            for t in tracks {
                let s = &t.source;
                let identity = serde_json::to_string(&(folder, s.album.as_ref()))?;
                let album:i64=tx.query_row("INSERT INTO albums(identity) VALUES(?) ON CONFLICT(identity) DO UPDATE SET identity=excluded.identity RETURNING id",[identity],|r|r.get(0))?;
                if let Some(a) = prior
                    && a != album
                {
                    tx.execute("INSERT OR IGNORE INTO membership SELECT ?,collection FROM membership WHERE album=?",params![album,a])?;
                }
                let words = key(&format!(
                    "{} {} {} {} {} {} {} {} {} {}",
                    t.genre,
                    t.label(),
                    t.album_artist,
                    s.album.as_deref().unwrap_or(""),
                    name,
                    t.year,
                    t.format,
                    t.rate,
                    t.bits,
                    t.channels
                ));
                let tid:i64=tx.query_row("INSERT INTO tracks(file,album,start,disc,number,words,data,active) VALUES(?,?,?,?,?,?,?,1) ON CONFLICT(file,start) DO UPDATE SET album=excluded.album,disc=excluded.disc,number=excluded.number,words=excluded.words,data=excluded.data,active=1 RETURNING id",params![id,album,s.start75,t.disc,s.number,&words,serde_json::to_string(&t)?],|r|r.get(0))?;
                tx.execute(
                    "INSERT OR REPLACE INTO lookup(rowid,words) VALUES(?,?)",
                    params![tid, words],
                )?;
            }
            tx.commit()?;
            count += 1;
        }
        let mut q = self
            .db
            .prepare("SELECT id,path,root FROM files WHERE available=1")?;
        let existing = q
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, path, root) in existing {
            if online.contains(&PathBuf::from(root)) && !files.contains(Path::new(&path)) {
                self.db
                    .execute("UPDATE files SET available=0 WHERE id=?", [id])?;
            }
        }
        Ok(count)
    }
}
