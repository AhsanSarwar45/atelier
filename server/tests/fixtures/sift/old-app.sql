-- The database of the old Sift app, as it was on 27 December 2026.
CREATE TABLE topics(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE, notes TEXT NOT NULL DEFAULT '', enabled INTEGER NOT NULL DEFAULT 1, created REAL NOT NULL);
CREATE TABLE queries(id INTEGER PRIMARY KEY, topic_id INTEGER NOT NULL, text TEXT NOT NULL, platform TEXT NOT NULL, angle TEXT NOT NULL DEFAULT 'core',
  last_run REAL NOT NULL DEFAULT 0, runs INTEGER NOT NULL DEFAULT 0, subject TEXT, UNIQUE(topic_id, text, platform));
CREATE TABLE videos(id TEXT PRIMARY KEY, platform TEXT NOT NULL, url TEXT NOT NULL, topic_id INTEGER, title TEXT NOT NULL, title_en TEXT, channel TEXT,
  channel_id TEXT, duration INTEGER, published TEXT, views INTEGER, thumb TEXT, description TEXT, status TEXT NOT NULL DEFAULT 'queued',
  priority REAL NOT NULL DEFAULT 0, attempts INTEGER NOT NULL DEFAULT 0, error TEXT, found REAL NOT NULL, analysed REAL, language TEXT, transcript TEXT,
  transcript_source TEXT, analysis TEXT, subtitles TEXT, subtitle_status TEXT, feedback INTEGER NOT NULL DEFAULT 0, saved INTEGER NOT NULL DEFAULT 0,
  watched REAL, creator TEXT, score REAL, position REAL, segments TEXT, segments_at REAL, position_at REAL, sound_tries INTEGER NOT NULL DEFAULT 0,
  parts TEXT, headings TEXT, voice INTEGER, speech_db REAL, subject TEXT);
CREATE TABLE creators(key TEXT PRIMARY KEY, reputation REAL NOT NULL, scored INTEGER NOT NULL, ai_scripts INTEGER NOT NULL, rating INTEGER NOT NULL);
CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
