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
        if ms == 0 {
            return Ok(());
        }
        let mut start = end_ms
            .checked_sub(i64::try_from(ms)?)
            .ok_or("Intervalo inválido")?;
        let tx = self.db.unchecked_transaction()?;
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
        Ok(Summary {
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
