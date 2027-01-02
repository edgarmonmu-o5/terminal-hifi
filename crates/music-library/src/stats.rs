//! Store elapsed output time, never wall time spent paused or seeking.
use super::*;
#[derive(Serialize, Debug, PartialEq)]
pub struct Day {
    pub day: String,
    pub ms: u64,
    pub tracks: u64,
}
#[derive(Serialize, Debug)]
pub struct Summary {
    pub days: Vec<Day>,
    pub active_days: usize,
    pub streak: usize,
    pub total_ms: u64,
    pub total_tracks: u64,
    pub total_artists: u64,
    pub artists: Vec<(String, u64)>,
    pub albums: Vec<(String, u64)>,
    pub favourite: Option<Favourite>,
    pub songs: Vec<MostPlayed>,
}
#[derive(Serialize, Debug)]
pub struct Favourite {
    pub album: String,
    pub artist: String,
    pub ms: u64,
    pub id: i64,
    pub path: String,
}
#[derive(Serialize, Debug)]
pub struct MostPlayed {
    pub title: String,
    pub artist: String,
    pub plays: u64,
    pub ms: u64,
    pub track: i64,
    pub path: String,
    pub start75: u64,
}
impl Library {
    pub fn listen(
        &self,
        end_ms: i64,
        ms: u64,
        play: &str,
        artist: &str,
        album: &str,
    ) -> Result<()> {
        self.log_play(end_ms, ms, play, artist, album, None)
    }
    pub fn log_play(
        &self,
        end_ms: i64,
        ms: u64,
        play: &str,
        artist: &str,
        album: &str,
        source: Option<(i64, &Source)>,
    ) -> Result<()> {
        if ms == 0 {
            return Ok(());
        }
        let mut start = end_ms
            .checked_sub(i64::try_from(ms)?)
            .ok_or("Intervalo inválido")?;
        let tx = self.db.unchecked_transaction()?;
        if let Some((id, source)) = source {
            let title = source.title.as_deref().unwrap_or_default();
            tx.execute("INSERT OR IGNORE INTO played_source(play,track,path,start75,title) VALUES(?,NULLIF(?,0),?,?,?)",params![play,id,source.path.to_string_lossy(),source.start75,title])?;
        }
        while start < end_ms {
            // Compute the next local midnight separately (a DST day need not be 24 hours).
            let(day,next):(String,i64)=tx.query_row("SELECT date(?1,'unixepoch','localtime'),unixepoch(?1,'unixepoch','localtime','start of day','+1 day','utc')*1000",[start.div_euclid(1000)],|r|Ok((r.get(0)?,r.get(1)?)))?;
            let stop = next.min(end_ms);
            if stop <= start {
                return Err("Fecha local inválida".into());
            }
            tx.execute("INSERT INTO listening_v1 VALUES(?,?,?,?,?) ON CONFLICT(day,play) DO UPDATE SET ms=ms+excluded.ms",params![day,play,artist,album,stop-start])?;
            start = stop;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn summary(&self) -> Result<Summary> {
        let mut query=self.db.prepare("SELECT day,sum(ms),count(*),CAST(julianday(date('now','localtime'))-julianday(day) AS INTEGER) FROM listening_v1 GROUP BY day ORDER BY day DESC")?;
        let mut rows = query.query([])?;
        let mut days = vec![];
        let mut streak = 0;
        let mut expected = None;
        let mut total_ms = 0;
        while let Some(row) = rows.next()? {
            let delta: i64 = row.get(3)?;
            if expected.is_none() && (0..=1).contains(&delta) || expected == Some(delta) {
                streak += 1;
                expected = Some(delta + 1);
            }
            let d = Day {
                day: row.get(0)?,
                ms: row.get(1)?,
                tracks: row.get(2)?,
            };
            total_ms += d.ms;
            days.push(d);
        }
        let top = |field: &str| -> Result<Vec<(String, u64)>> {
            Ok(self.db.prepare(&format!("SELECT {field},sum(ms) AS duration FROM listening_v1 WHERE {field}<>'' GROUP BY {field} ORDER BY duration DESC,{field} LIMIT 10"))?.query_map([],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
        };
        // A play that crosses midnight contributes time to both dates but
        // only one playback to the lifetime total. Top lists are capped at 10.
        let (total_tracks,total_artists)=self.db.query_row(
            "SELECT count(DISTINCT play), count(DISTINCT nullif(trim(artist), '') COLLATE NOCASE) FROM listening_v1",
            [],|row|Ok((row.get(0)?,row.get(1)?)))?;
        // Collapse midnight fragments before ranking by independent starts.
        let songs = self
            .db
            .prepare(
                "
            WITH plays AS (
                SELECT p.play,COALESCE(t.id,0) AS track,COALESCE(f.path,p.path) AS path,
                    p.start75,p.title,l.artist,sum(l.ms) AS ms
                FROM played_source p JOIN listening_v1 l USING(play)
                LEFT JOIN tracks t ON t.id=p.track AND t.active
                LEFT JOIN files f ON f.id=t.file
                GROUP BY p.play)
            SELECT title,artist,count(*) AS n,sum(ms) AS duration,max(track),path,start75
            FROM plays GROUP BY path,start75 ORDER BY n DESC,duration DESC,path,start75 LIMIT 10",
            )?
            .query_map([], |r| {
                Ok(MostPlayed {
                    title: r.get(0)?,
                    artist: r.get(1)?,
                    plays: r.get(2)?,
                    ms: r.get(3)?,
                    track: r.get(4)?,
                    path: r.get(5)?,
                    start75: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        // A legacy listen may only be matched to a catalog album when its
        // artist and title identify it uniquely. Never infer an individual track.
        let favourite=self.db.query_row("
            WITH legacy AS (
                SELECT json_extract(data,'$.source.album') name,json_extract(data,'$.source.artist') performer,
                    min(album) AS aid FROM tracks WHERE active GROUP BY name,performer HAVING count(DISTINCT album)=1
            ), plays AS (
                SELECT l.album,l.artist,l.ms,p.path,coalesce(t.album,a.aid) AS aid
                FROM listening_v1 l LEFT JOIN played_source p USING(play)
                LEFT JOIN tracks t ON t.id=p.track
                LEFT JOIN legacy a ON a.name=l.album AND a.performer=l.artist
                WHERE trim(l.album)<>''
            ), winner AS (
                SELECT album,min(artist) artist,sum(ms) duration,aid,min(path) path FROM plays
                GROUP BY aid,CASE WHEN aid IS NULL THEN artist END,album
                ORDER BY duration DESC,album,artist,aid LIMIT 1)
            SELECT w.album,coalesce(nullif(json_extract(t.data,'$.album_artist'),''),w.artist),
                w.duration,coalesce(w.aid,0),coalesce(f.path,w.path,'')
                FROM winner w LEFT JOIN tracks t ON t.album=w.aid AND t.active
                LEFT JOIN files f ON f.id=t.file AND f.available
                ORDER BY f.path IS NULL,json_extract(t.data,'$.cover') IS NULL,t.disc,t.number,t.id LIMIT 1",
            [],|r|Ok(Favourite{album:r.get(0)?,artist:r.get(1)?,ms:r.get(2)?,id:r.get(3)?,path:r.get(4)?})).optional()?;
        Ok(Summary {
            favourite,
            songs,
            total_tracks,
            total_artists,
            active_days: days.len(),
            days,
            streak,
            total_ms,
            artists: top("artist")?,
            albums: top("album")?,
        })
    }
}
#[test]
fn midnight_streak_and_counts() -> Result<()> {
    let db = Library::open(Path::new(":memory:"))?;
    let midnight: i64 = db.db.query_row(
        "SELECT unixepoch('now','localtime','start of day','utc')*1000",
        [],
        |r| r.get(0),
    )?;
    db.listen(midnight + 300, 700, "p", "A", "Uno")?;
    db.listen(midnight + 500, 200, "p", "A", "Uno")?;
    db.listen(midnight + 700, 200, "q", "B", "Dos")?;
    db.listen(midnight + 900, 0, "r", "C", "Tres")?;
    let s = db.summary()?;
    assert_eq!((s.streak, s.active_days, s.total_ms), (2, 2, 1100));
    assert_eq!(
        (s.days[0].ms, s.days[0].tracks, s.days[1].ms),
        (700, 2, 400)
    );
    assert_eq!((s.total_tracks, s.total_artists), (2, 2));
    assert_eq!(s.artists[0], ("A".into(), 900));
    assert_eq!(s.albums[1], ("Dos".into(), 200));
    Ok(())
}

#[test]
fn ranking_respects_segments_and_midnight() -> Result<()> {
    let db = Library::open(Path::new(":memory:"))?;
    let midnight: i64 = db.db.query_row(
        "SELECT unixepoch('now','localtime','start of day','utc')*1000",
        [],
        |r| r.get(0),
    )?;
    db.listen(midnight, 100, "legacy", "B", "Otros")?;
    assert!(db.summary()?.songs.is_empty());
    let mut song = Source::from(PathBuf::from("album.flac"));
    for (id, start, ms) in [("a", 0, 700), ("a", 0, 75), ("b", 0, 100), ("c", 75, 900)] {
        song.start75 = start;
        db.log_play(midnight + 300, ms, id, "A", "Uno", Some((0, &song)))?;
    }
    let result = db.summary()?;
    assert_eq!(result.songs.len(), 2);
    assert_eq!((result.songs[0].plays, result.songs[0].ms), (2, 875));
    assert_eq!(result.favourite.unwrap().album, "Uno");
    Ok(())
}
