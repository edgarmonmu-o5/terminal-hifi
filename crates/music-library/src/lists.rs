use super::*;
use std::io::Write;
impl Library {
    pub fn lists(&self) -> Result<Vec<(i64, String)>> {
        self.names("SELECT id,name FROM playlists ORDER BY name")
    }
    pub fn create(&self, name: &str) -> Result<i64> {
        if name.trim().is_empty() {
            return Err("Nombre vacío".into());
        }
        self.db
            .execute("INSERT INTO playlists(name)VALUES(?)", [name])?;
        Ok(self.db.last_insert_rowid())
    }
    pub fn rename(&self, id: i64, name: &str) -> Result<()> {
        if name.trim().is_empty()
            || self
                .db
                .execute("UPDATE playlists SET name=? WHERE id=?", params![name, id])?
                == 0
        {
            return Err("Lista inválida".into());
        }
        Ok(())
    }
    pub fn delete(&self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM playlists WHERE id=?", [id])?;
        Ok(())
    }
    pub fn list(&self, id: i64) -> Result<Vec<Track>> {
        let mut stmt = self
            .db
            .prepare("SELECT track,source FROM items WHERE list=? ORDER BY pos")?;
        let rows = stmt.query_map([id], |r| {
            Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, String>(1)?))
        })?;
        rows.map(|r| {
            let (k, s) = r?;
            if let Some(k) = k {
                return self.track(k);
            }
            let source: Source = serde_json::from_str(&s)?;
            let available = source.path.is_file();
            Ok(Track {
                source,
                available,
                ..Default::default()
            })
        })
        .collect()
    }
    pub fn write_list(&self, id: i64, items: &[Track]) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        tx.execute("DELETE FROM items WHERE list=?", [id])?;
        for (i, t) in items.iter().enumerate() {
            tx.execute(
                "INSERT INTO items VALUES(?,?,?,?)",
                params![
                    id,
                    i,
                    (t.id != 0).then_some(t.id),
                    serde_json::to_string(&t.source)?
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn import(&self, path: &Path, name: &str) -> Result<i64> {
        let mut all = vec![];
        for source in text::playlist(path)? {
            let tid:Option<i64>=self.db.query_row("SELECT t.id FROM tracks t JOIN files f ON f.id=t.file WHERE f.path=? AND t.start=? AND t.active",params![source.path.to_string_lossy(),source.start75],|r|r.get(0)).optional()?;
            all.push(Track {
                id: tid.unwrap_or_default(),
                source,
                ..Default::default()
            });
        }
        let id = self.create(name)?;
        if let Err(e) = self.write_list(id, &all) {
            self.delete(id)?;
            return Err(e);
        }
        Ok(id)
    }
    pub fn export(&self, id: i64, path: &Path) -> Result<()> {
        let mut data = String::from("#EXTM3U\n");
        for t in self.list(id)? {
            let s = &t.source;
            data.push_str(&format!(
                "#EXTINF:{},{}\n",
                t.duration_ms / 1000,
                t.label().replace(['\r', '\n'], " ")
            ));
            if s.start75 > 0 || s.end75.is_some() {
                data.push_str(&format!("#THFI-CUE:{}\n", serde_json::to_string(s)?));
            }
            let path = s.path.to_str().ok_or("Ruta no UTF-8")?;
            if path.contains(['\r', '\n']) {
                return Err("Ruta con salto de línea".into());
            }
            data.push_str(path);
            data.push('\n');
        }
        fs::File::create_new(path)?.write_all(data.as_bytes())?;
        Ok(())
    }
}
