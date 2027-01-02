-- A row is one playback on one local date. Repeated flushes accumulate
-- time without counting a second play. Older releases ignore these tables.
CREATE TABLE IF NOT EXISTS listening_v1 (
    day TEXT NOT NULL, play TEXT NOT NULL, artist TEXT NOT NULL, album TEXT NOT NULL,
    ms INTEGER NOT NULL CHECK(ms > 0), PRIMARY KEY(day,play)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS listens_artist ON listening_v1(artist, ms);
CREATE INDEX IF NOT EXISTS listens_album ON listening_v1(album, ms);
-- An entry in the previous log has no song title. Keep it intact and only
-- attach an identity when the decoder actually supplies one.
CREATE TABLE IF NOT EXISTS played_source (
    play TEXT PRIMARY KEY, track INTEGER, path TEXT NOT NULL,
    start75 INTEGER NOT NULL, title TEXT NOT NULL
) WITHOUT ROWID;
