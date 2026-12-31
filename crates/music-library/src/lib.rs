//! Persistent local catalog. Each worker owns its own connection.
use audio_core::Source;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
pub mod lists;
pub mod scan;
pub mod stats;
pub mod text;
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub fn key(s: &str) -> String {
    s.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Track {
    pub id: i64,
    pub album_id: i64,
    pub source: Source,
    #[serde(default)]
    pub genre: String,
    pub album_artist: String,
    pub disc: u32,
    pub year: u32,
    pub format: String,
    pub rate: u32,
    pub bits: u16,
    pub channels: u16,
    pub duration_ms: u64,
    pub cover: Option<String>,
    pub available: bool,
}
impl Track {
    pub fn label(&self) -> String {
        format!(
            "{} — {}",
            self.source.artist.as_deref().unwrap_or("?"),
            self.source.title.clone().unwrap_or_else(|| self
                .source
                .path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned())
        )
    }
}
pub struct Library {
    db: Connection,
}
impl Library {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch("PRAGMA foreign_keys=ON;PRAGMA journal_mode=WAL;")?;
        let version: i32 = db.query_row("pragma user_version", [], |r| r.get(0))?;
        if version > 1 {
            return Err("La biblioteca requiere una versión más reciente".into());
        }
        if version == 0 {
            db.execute_batch(include_str!("schema.sql"))?;
        }
        // Additive migration: v0.16 rejects user_version > 1. Keep the
        // catalog version and independently version the listening journal.
        db.execute_batch(include_str!("listening.sql"))?;
        Ok(Self { db })
    }
    pub fn search(&self, q: &str, limit: usize, offset: usize) -> Result<Vec<Track>> {
        let q = key(q);
        let terms = q
            .split_whitespace()
            .map(|w| format!("\"{}\"*", w.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" ");
        let mut st=self.db.prepare("SELECT t.id,t.album,t.data,f.available FROM tracks t JOIN files f ON f.id=t.file WHERE t.active AND (?1='' OR t.id IN (SELECT rowid FROM lookup WHERE lookup MATCH ?1) OR instr(t.words,?2)>0 OR t.album IN (SELECT album FROM membership m JOIN collections c ON c.id=m.collection WHERE instr(c.words,?2)>0)) ORDER BY t.album,t.disc,t.number,t.id LIMIT ?3 OFFSET ?4")?;
        let rows = st.query_map(params![terms, q, limit, offset], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn track(&self, id: i64) -> Result<Track> {
        Ok(self.db.query_row("SELECT t.id,t.album,t.data,f.available AND t.active FROM tracks t JOIN files f ON t.file=f.id WHERE t.id=?",[id],row)?)
    }
    pub fn album(&self, id: i64) -> Result<Vec<Track>> {
        self.by_ids(
            "SELECT id FROM tracks WHERE album=? AND active ORDER BY disc,number,id",
            id,
        )
    }
    fn by_ids(&self, sql: &str, id: i64) -> Result<Vec<Track>> {
        let mut stmt = self.db.prepare(sql)?;
        let ids = stmt.query_map([id], |r| r.get(0))?;
        ids.map(|i| self.track(i?)).collect()
    }
    pub fn save(&self, name: &str, data: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO state VALUES(?,?) ON CONFLICT(name) DO UPDATE SET data=excluded.data",
            params![name, data],
        )?;
        Ok(())
    }
    pub fn load(&self, name: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row("SELECT data FROM state WHERE name=?", [name], |r| r.get(0))
            .optional()?)
    }
    pub fn collections(&self) -> Result<Vec<(i64, String)>> {
        self.names("SELECT id,name FROM collections ORDER BY words")
    }
    pub fn folders(&self) -> Result<Vec<String>> {
        Ok(self
            .db
            .prepare("SELECT DISTINCT folder FROM files ORDER BY folder")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn in_folder(&self, path: &str) -> Result<Vec<Track>> {
        let mut st=self.db.prepare("SELECT t.id,t.album,t.data,f.available FROM tracks t JOIN files f ON t.file=f.id WHERE f.folder=? AND t.active ORDER BY t.album,t.disc,t.number")?;
        Ok(st
            .query_map([path], row)?
            .collect::<rusqlite::Result<_>>()?)
    }
    fn names(&self, sql: &str) -> Result<Vec<(i64, String)>> {
        Ok(self
            .db
            .prepare(sql)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn assign(&self, album: i64, name: &str, add: bool) -> Result<()> {
        let name = name.trim_matches('/');
        if name.is_empty() {
            return Err("Nombre vacío".into());
        }
        let tx = self.db.unchecked_transaction()?;
        if add {
            tx.execute(
                "INSERT OR IGNORE INTO collections(name,words) VALUES(?,?)",
                params![name, key(name)],
            )?;
            tx.execute("INSERT OR IGNORE INTO membership VALUES(?,(SELECT id FROM collections WHERE name=?))",params![album,name])?;
        } else {
            tx.execute("DELETE FROM membership WHERE album=? AND collection=(SELECT id FROM collections WHERE name=?)",params![album,name])?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn collection(&self, id: i64) -> Result<Vec<Track>> {
        self.by_ids("SELECT t.id FROM tracks t JOIN membership m ON m.album=t.album WHERE m.collection=? AND t.active ORDER BY t.album,t.disc,t.number",id)
    }
}
fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Track> {
    let mut t: Track = serde_json::from_str(&r.get::<_, String>(2)?).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(e))
    })?;
    t.id = r.get(0)?;
    t.album_id = r.get(1)?;
    t.available = r.get(3)?;
    Ok(t)
}

impl Library {
    pub fn new_collection(&self, name: &str) -> Result<i64> {
        let name = name.trim().trim_matches('/');
        if name.is_empty() {
            return Err("Nombre vacío".into());
        }
        self.db.execute(
            "INSERT INTO collections(name,words) VALUES(?,?)",
            params![name, key(name)],
        )?;
        Ok(self.db.last_insert_rowid())
    }
    // Normalize only the distinct labels. Do not deserialize the whole
    // catalog to build the menu or to match accented spelling variants.
    fn genre_labels(&self) -> Result<Vec<String>> {
        let mut stmt = self.db.prepare(
            "SELECT DISTINCT json_extract(data,'$.genre') AS genre
             FROM tracks WHERE active AND trim(genre)<>'' ORDER BY genre",
        )?;
        Ok(stmt
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn genres(&self) -> Result<Vec<String>> {
        let mut names = std::collections::BTreeMap::new();
        for name in self.genre_labels()? {
            names
                .entry(key(name.trim()))
                .or_insert_with(|| name.trim().to_owned());
        }
        Ok(names.into_values().collect())
    }
    pub fn in_genre(&self, genre: &str) -> Result<Vec<Track>> {
        let target = key(genre.trim());
        let labels: Vec<_> = self
            .genre_labels()?
            .into_iter()
            .filter(|name| key(name.trim()) == target)
            .collect();
        let mut st = self.db.prepare(
            "SELECT t.id,t.album,t.data,f.available FROM tracks t JOIN files f ON t.file=f.id
             WHERE t.active AND json_extract(t.data,'$.genre') IN (SELECT value FROM json_each(?))
             ORDER BY t.album,t.disc,t.number",
        )?;
        Ok(st
            .query_map([serde_json::to_string(&labels)?], row)?
            .collect::<rusqlite::Result<_>>()?)
    }
}
