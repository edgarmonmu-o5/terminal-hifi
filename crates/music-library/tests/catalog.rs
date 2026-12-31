use audio_core::{DsdOutputMode, Source};
use music_library::{
    Library,
    text::{Lyrics, cue},
};
use std::{
    fs,
    path::{Path, PathBuf},
};
struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "hifi-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn wav(p: &Path) {
    let mut data = b"RIFF".to_vec();
    data.extend(96036u32.to_le_bytes());
    data.extend(b"WAVEfmt ");
    data.extend(16u32.to_le_bytes());
    data.extend([1, 0, 1, 0]);
    data.extend(48000u32.to_le_bytes());
    data.extend(96000u32.to_le_bytes());
    data.extend([2, 0, 16, 0]);
    data.extend(b"data");
    data.extend(96000u32.to_le_bytes());
    for n in 0..48000 {
        data.extend((n as i16).to_le_bytes())
    }
    fs::write(p, data).unwrap()
}
fn decode(s: &Source) -> Vec<i32> {
    let mut dec = s.open(DsdOutputMode::DoP).unwrap();
    let mut out = vec![];
    let mut block = vec![];
    while dec.read(&mut block).unwrap() > 0 {
        out.extend(&block);
    }
    out
}
#[test]
fn cue_segments_equal_original() {
    let d = Dir::new();
    let path = d.0.join("a.wav");
    wav(&path);
    let sheet = d.0.join("a.cue");
    fs::write(&sheet,"FILE \"a.wav\" WAVE\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n TRACK 02 AUDIO\n INDEX 01 00:00:37").unwrap();
    let tracks = cue(&sheet).unwrap();
    assert_eq!(
        tracks.iter().flat_map(decode).collect::<Vec<_>>(),
        decode(&path.into())
    );
    fs::write(&sheet, "TRACK 01 AUDIO\nINDEX 01 00:00:80").unwrap();
    assert!(cue(&sheet).is_err());
}
#[test]
fn catalog_moves_collections_and_playlist_roundtrip() {
    let d = Dir::new();
    let root = d.0.join("Música");
    fs::create_dir(&root).unwrap();
    let p = root.join("Árbol.wav");
    wav(&p);
    let file = d.0.join("library.sqlite3");
    let db = Library::open(&file).unwrap();
    let roots = [root.clone()];
    assert_eq!(db.scan(&roots).unwrap(), 1);
    assert_eq!(db.scan(&roots).unwrap(), 0);
    let t = db.search("arbol", 10, 0).unwrap().remove(0);
    assert_eq!(t.rate, 48000);
    assert_eq!(t.duration_ms, 1000);
    db.assign(t.album_id, "Favoritos/Ópera", true).unwrap();
    assert_eq!(db.search("opera", 10, 0).unwrap().len(), 1);
    let id = db.create("A").unwrap();
    db.write_list(id, &[t.clone(), t.clone()]).unwrap();
    db.rename(id, "B").unwrap();
    drop(db);
    let db = Library::open(&file).unwrap();
    let next = root.join("nuevo.wav");
    fs::rename(p, &next).unwrap();
    db.scan(&roots).unwrap();
    assert_eq!(
        db.track(t.id).unwrap().source.path,
        next.canonicalize().unwrap()
    );
    for ext in ["m3u", "m3u8"] {
        let list = d.0.join(format!("list.{ext}"));
        db.export(id, &list).unwrap();
        let i = db.import(&list, ext).unwrap();
        assert_eq!(db.list(i).unwrap().len(), 2);
        db.delete(i).unwrap();
    }
    fs::remove_file(&next).unwrap();
    db.scan(&roots).unwrap();
    assert!(!db.list(id).unwrap()[0].available);
}
#[test]
fn virtual_labels_and_search() {
    let d = Dir::new();
    wav(&d.0.join("whole.wav"));
    fs::write(d.0.join("album.cue"),"TITLE \"Álbum azul\"\nPERFORMER \"Björk\"\nFILE \"whole.wav\" WAVE\nTRACK 01 AUDIO\nTITLE \"Canción\"\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nTITLE \"Dos\"\nINDEX 01 00:00:25").unwrap();
    let db = Library::open(Path::new(":memory:")).unwrap();
    db.scan(std::slice::from_ref(&d.0)).unwrap();
    for (q, n) in [("bjork", 2), ("ALBUM azul", 2), ("canCion", 1), ("", 2)] {
        assert_eq!(db.search(q, 10, 0).unwrap().len(), n);
    }
}
#[test]
fn timestamps() {
    let l = Lyrics::parse("[offset:+100]\n[00:01.50][00:05]Hola\n[00:03.000]Dos");
    assert_eq!(l.active_line(1399), None);
    assert_eq!(l.active_line(1400), Some("Hola"));
    assert_eq!(l.active_line(2900), Some("Dos"));
    assert_eq!(l.active_line(4900), Some("Hola"));
    assert_eq!(l.active_index(4900), Some(2));
}

#[test]
fn adding_sibling_keeps_cache_and_cover_changes_are_detected() {
    let d = Dir::new();
    let roots = std::slice::from_ref(&d.0);
    let db = Library::open(Path::new(":memory:")).unwrap();
    wav(&d.0.join("first.wav"));
    assert_eq!(db.scan(roots).unwrap(), 1);
    wav(&d.0.join("second.wav"));
    assert_eq!(db.scan(roots).unwrap(), 1);
    let cover = d.0.join("cover.jpg");
    fs::write(&cover, [0; 64]).unwrap();
    assert_eq!(db.scan(roots).unwrap(), 2);
    let before = db.search("first", 1, 0).unwrap()[0].cover.clone().unwrap();
    fs::write(&cover, [0; 128]).unwrap();
    assert_eq!(db.scan(roots).unwrap(), 2);
    assert_ne!(
        before,
        db.search("first", 1, 0).unwrap()[0].cover.clone().unwrap()
    );
}

#[test]
fn genre_fts_and_collections_survive_reopen() {
    use lofty::prelude::{Accessor, TagExt};
    use lofty::tag::{Tag, TagType};
    let d = Dir::new();
    let path = d.0.join("sound.wav");
    wav(&path);
    let mut tag = Tag::new(TagType::Id3v2);
    tag.set_genre("Electrónica".into());
    tag.save_to_path(&path, Default::default()).unwrap();
    let db_path = d.0.join("test.sqlite3");
    let db = Library::open(&db_path).unwrap();
    db.scan(std::slice::from_ref(&d.0)).unwrap();
    assert_eq!(db.search("electronica", 50, 0).unwrap().len(), 1);
    let id = db.new_collection("Estudio").unwrap();
    drop(db);
    let db = Library::open(&db_path).unwrap();
    assert_eq!(db.genres().unwrap(), ["Electrónica"]);
    assert_eq!(db.in_genre("ELECTRONICA").unwrap().len(), 1);
    assert_eq!(db.collections().unwrap()[0].0, id);
}

#[test]
fn migrate_v016_preserves_playlists_and_session() {
    let d = Dir::new();
    let path = d.0.join("library.sqlite3");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../src/schema.sql")).unwrap();
    db.execute_batch(
        "INSERT INTO state VALUES('last','saved'); INSERT INTO playlists VALUES(4,'Viaje');",
    )
    .unwrap();
    drop(db);
    let library = Library::open(&path).unwrap();
    library
        .listen(1_800_000_000_000, 500, "q", "Ejemplo", "Uno")
        .unwrap();
    drop(library);
    let library = Library::open(&path).unwrap();
    assert_eq!(library.load("last").unwrap().as_deref(), Some("saved"));
    assert_eq!(library.lists().unwrap(), [(4, "Viaje".into())]);
    assert_eq!(library.summary().unwrap().total_ms, 500);
}
