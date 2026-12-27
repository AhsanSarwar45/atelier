-- Sift's own database, `<data folder>/sift/sift.db`.
-- Moments are seconds since 1970, dates are written 2026-12-27.

CREATE TABLE setting (name TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;

CREATE TABLE topic (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    notes TEXT NOT NULL DEFAULT '',
    enabled INTEGER NOT NULL DEFAULT 1,
    created REAL NOT NULL,
    -- How many of its videos are still scored whatever the daily limit is.
    head_start INTEGER NOT NULL DEFAULT 0
);

-- When a topic was last searched for on a site; 0 when the user asked for it again.
CREATE TABLE searched (
    topic INTEGER NOT NULL REFERENCES topic(id) ON DELETE CASCADE,
    site TEXT NOT NULL,
    at REAL NOT NULL,
    PRIMARY KEY (topic, site)
) WITHOUT ROWID;

-- What is searched for. `kind` is `field` for the subject itself and
-- `analysis` for its background, as the search plan names them.
CREATE TABLE phrase (
    id INTEGER PRIMARY KEY,
    topic INTEGER NOT NULL REFERENCES topic(id) ON DELETE CASCADE,
    site TEXT NOT NULL,
    subject TEXT NOT NULL,
    text TEXT NOT NULL,
    kind TEXT NOT NULL,
    runs INTEGER NOT NULL DEFAULT 0,
    last_run REAL NOT NULL DEFAULT 0,
    UNIQUE (topic, site, text)
);

CREATE TABLE video (
    n INTEGER PRIMARY KEY,
    -- `yt:` or `bl:` and the site's own ID.
    id TEXT NOT NULL UNIQUE,
    site TEXT NOT NULL,
    topic INTEGER REFERENCES topic(id) ON DELETE SET NULL,
    subject TEXT,
    title TEXT NOT NULL,
    title_en TEXT,
    channel TEXT,
    -- `yt:` or `bl:` and the channel's own ID.
    creator TEXT,
    duration REAL NOT NULL DEFAULT 0,
    published TEXT,
    views INTEGER,
    thumb TEXT,
    language TEXT,
    -- `queued`, `notQueued`, `scored` or `failed`.
    status TEXT NOT NULL,
    error TEXT,
    score REAL,
    -- The estimate from the title, of 100; empty until it is sorted.
    promise REAL,
    found REAL NOT NULL,
    -- `search`, `uploads`, `import`.
    found_by TEXT NOT NULL DEFAULT 'search',
    scored REAL,
    -- Scored for the first time here, so not imported.
    first_scored REAL,
    -- Last scored here.
    judged REAL,
    -- Empty when it needs none, else `waiting`, `translating`, `done` or `failed`.
    subtitle_status TEXT,
    subtitle_error TEXT,
    claims_checked INTEGER NOT NULL DEFAULT 0,
    -- `agrees`, `disagrees` or `none`, and the reason.
    common_view TEXT,
    common_view_note TEXT,
    -- [[start, seconds, name, the site's own number], …] when it has several.
    parts TEXT,
    -- [[start, name], …] as the uploader wrote them.
    chapters TEXT,
    -- `favourable`, `critical` or another standpoint towards its subject.
    stance TEXT,
    -- When a notification for its first score was sent; 0 when there is none.
    announced REAL
);
CREATE INDEX video_by_score ON video(score DESC, n);
CREATE INDEX video_by_date ON video(published DESC, n);
CREATE INDEX video_by_found ON video(found DESC, n);
CREATE INDEX video_by_status_score ON video(status, score DESC, n);
CREATE INDEX video_by_status_date ON video(status, published DESC, n);
CREATE INDEX video_by_status_found ON video(status, found DESC, n);
CREATE INDEX video_by_topic ON video(topic, status, score DESC, n);
CREATE INDEX video_by_creator ON video(creator, status, scored);
CREATE INDEX video_differs ON video(score DESC) WHERE status = 'scored' AND common_view = 'disagrees';
CREATE INDEX video_by_judged ON video(judged DESC) WHERE judged IS NOT NULL;
CREATE INDEX video_by_announced ON video(announced) WHERE announced > 0;
CREATE INDEX video_unannounced ON video(first_scored) WHERE first_scored IS NOT NULL AND announced IS NULL;
CREATE INDEX video_unsorted ON video(topic, n) WHERE promise IS NULL;
CREATE INDEX video_by_subtitles ON video(subtitle_status, score DESC) WHERE subtitle_status IS NOT NULL;
CREATE INDEX video_unchecked ON video(score DESC) WHERE status = 'scored' AND claims_checked = 0;

CREATE VIRTUAL TABLE video_text USING fts5(title, title_en, channel, content='video', content_rowid='n', tokenize='trigram');

-- How many videos there are, so that a list states it without counting.
CREATE TABLE tally (topic INTEGER NOT NULL, status TEXT NOT NULL, count INTEGER NOT NULL, PRIMARY KEY (topic, status)) WITHOUT ROWID;

CREATE TRIGGER video_added AFTER INSERT ON video BEGIN
    INSERT INTO video_text(rowid, title, title_en, channel) VALUES (NEW.n, NEW.title, NEW.title_en, NEW.channel);
    INSERT INTO tally VALUES (ifnull(NEW.topic, 0), NEW.status, 1) ON CONFLICT DO UPDATE SET count = count + 1;
END;
CREATE TRIGGER video_removed AFTER DELETE ON video BEGIN
    INSERT INTO video_text(video_text, rowid, title, title_en, channel) VALUES ('delete', OLD.n, OLD.title, OLD.title_en, OLD.channel);
    UPDATE tally SET count = count - 1 WHERE topic = ifnull(OLD.topic, 0) AND status = OLD.status;
END;
CREATE TRIGGER video_renamed AFTER UPDATE OF title, title_en, channel ON video
WHEN OLD.title IS NOT NEW.title OR OLD.title_en IS NOT NEW.title_en OR OLD.channel IS NOT NEW.channel BEGIN
    INSERT INTO video_text(video_text, rowid, title, title_en, channel) VALUES ('delete', OLD.n, OLD.title, OLD.title_en, OLD.channel);
    INSERT INTO video_text(rowid, title, title_en, channel) VALUES (NEW.n, NEW.title, NEW.title_en, NEW.channel);
END;
CREATE TRIGGER video_moved AFTER UPDATE OF topic, status ON video WHEN OLD.topic IS NOT NEW.topic OR OLD.status <> NEW.status BEGIN
    UPDATE tally SET count = count - 1 WHERE topic = ifnull(OLD.topic, 0) AND status = OLD.status;
    INSERT INTO tally VALUES (ifnull(NEW.topic, 0), NEW.status, 1) ON CONFLICT DO UPDATE SET count = count + 1;
END;

CREATE TABLE transcript (
    video TEXT PRIMARY KEY REFERENCES video(id) ON DELETE CASCADE,
    description TEXT NOT NULL DEFAULT '',
    language TEXT,
    -- `captions`, `automatic captions` or `speech recognition`.
    source TEXT,
    -- [[start, seconds, text], …]
    lines TEXT NOT NULL
);

CREATE TABLE reading (
    video TEXT PRIMARY KEY REFERENCES video(id) ON DELETE CASCADE,
    -- What the points are made of: {"reasoning": 60, …}.
    levels TEXT NOT NULL DEFAULT '{}',
    -- How well it matches each of the user's own criteria: {"c1": 100, …}.
    custom TEXT NOT NULL DEFAULT '{}',
    sections TEXT NOT NULL DEFAULT '[]',
    claims TEXT NOT NULL DEFAULT '[]',
    sources TEXT NOT NULL DEFAULT '[]',
    -- Summary, verdict, stance, notes and the evidence of AI writing.
    judgement TEXT NOT NULL DEFAULT '{}',
    -- Music and sound effects of the clips that were heard.
    sound TEXT,
    provider TEXT,
    model TEXT,
    effort TEXT,
    date REAL
);

-- The English text of line `n` of a transcript.
CREATE TABLE translation (
    video TEXT NOT NULL REFERENCES video(id) ON DELETE CASCADE,
    n INTEGER NOT NULL,
    text TEXT NOT NULL,
    PRIMARY KEY (video, n)
) WITHOUT ROWID;

-- The English names of the uploader's chapters and parts.
CREATE TABLE heading (
    video TEXT NOT NULL REFERENCES video(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    text TEXT NOT NULL,
    PRIMARY KEY (video, name)
) WITHOUT ROWID;

-- What the English voice of a video is made to match.
CREATE TABLE voice (
    video TEXT PRIMARY KEY REFERENCES video(id) ON DELETE CASCADE,
    -- `female` or `male`.
    name TEXT NOT NULL,
    -- How loud the original voice is, in dB.
    level REAL NOT NULL
);

CREATE TABLE viewer (
    video TEXT PRIMARY KEY REFERENCES video(id) ON DELETE CASCADE,
    rating INTEGER NOT NULL DEFAULT 0,
    rated REAL,
    saved REAL,
    watched REAL,
    position REAL,
    seen REAL
);
CREATE INDEX viewer_by_saved ON viewer(saved DESC) WHERE saved IS NOT NULL;
CREATE INDEX viewer_by_watched ON viewer(watched DESC) WHERE watched IS NOT NULL;
CREATE INDEX viewer_by_seen ON viewer(seen DESC) WHERE position IS NOT NULL;
CREATE INDEX viewer_by_rating ON viewer(rated DESC) WHERE rating <> 0;

CREATE TABLE creator (
    key TEXT PRIMARY KEY,
    site TEXT NOT NULL,
    name TEXT NOT NULL,
    reputation REAL NOT NULL DEFAULT 0,
    scored INTEGER NOT NULL DEFAULT 0,
    ai_scripts INTEGER NOT NULL DEFAULT 0,
    rating INTEGER NOT NULL DEFAULT 0,
    -- When its new uploads were last looked for.
    looked REAL NOT NULL DEFAULT 0
);
CREATE INDEX creator_by_reputation ON creator(reputation DESC) WHERE scored > 0;

CREATE TABLE criterion (
    id INTEGER PRIMARY KEY,
    text TEXT NOT NULL,
    points REAL NOT NULL,
    created REAL NOT NULL
);

CREATE TABLE video_chat (
    chat TEXT PRIMARY KEY,
    video TEXT NOT NULL,
    created REAL NOT NULL
);
CREATE INDEX video_chat_by_video ON video_chat(video, created);

-- Work that goes on after a restart.
CREATE TABLE job (
    kind TEXT NOT NULL,
    -- The video, topic or other thing it is for.
    subject TEXT NOT NULL,
    -- `waiting` or `running`.
    state TEXT NOT NULL DEFAULT 'waiting',
    tries INTEGER NOT NULL DEFAULT 0,
    interrupted INTEGER NOT NULL DEFAULT 0,
    -- The user is waiting for it.
    asked REAL,
    not_before REAL NOT NULL DEFAULT 0,
    error TEXT,
    -- What is already done of it.
    data TEXT,
    PRIMARY KEY (kind, subject)
) WITHOUT ROWID;
