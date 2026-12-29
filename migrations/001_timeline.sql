CREATE TABLE changes(
    source TEXT NOT NULL, name TEXT NOT NULL, area TEXT NOT NULL, at INTEGER NOT NULL,
    value TEXT NOT NULL, seed INTEGER NOT NULL CHECK(seed IN (0,1)),
    PRIMARY KEY(source, at)
) STRICT, WITHOUT ROWID;
CREATE INDEX changes_by_time ON changes(at);
CREATE TABLE clips(
    id TEXT NOT NULL PRIMARY KEY, camera TEXT NOT NULL, nvr TEXT NOT NULL,
    event TEXT NOT NULL, at INTEGER NOT NULL, duration INTEGER NOT NULL, kind TEXT NOT NULL,
    status TEXT NOT NULL, label TEXT, score REAL, count INTEGER, correction TEXT,
    favorite INTEGER NOT NULL DEFAULT 0, preview INTEGER NOT NULL DEFAULT 0,
    attempts INTEGER NOT NULL DEFAULT 0, retry_at INTEGER NOT NULL DEFAULT 0,
    UNIQUE(nvr,event)
) STRICT;
CREATE INDEX clips_by_time ON clips(at DESC);
CREATE INDEX clips_for_camera ON clips(camera,at DESC);
CREATE INDEX clip_work ON clips(status, retry_at, at DESC) WHERE kind='animal';
CREATE INDEX clips_by_species ON clips(label,at) WHERE label IS NOT NULL;
CREATE TABLE deliveries(id TEXT PRIMARY KEY, at INTEGER NOT NULL,
    title TEXT NOT NULL, carrier TEXT NOT NULL, location_match INTEGER NOT NULL) STRICT;
CREATE INDEX delivery_times ON deliveries(at DESC);
CREATE TABLE completions(id TEXT NOT NULL, at INTEGER NOT NULL,
    title TEXT NOT NULL, PRIMARY KEY(id,at)) STRICT, WITHOUT ROWID;
CREATE INDEX task_times ON completions(at DESC);
CREATE TABLE cursors(name TEXT PRIMARY KEY, at INTEGER NOT NULL) STRICT;
