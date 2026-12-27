//! The record of every run, in Atelier's settings database.

use std::sync::Arc;
use std::time::Instant;

use rusqlite::{params, Connection};

use super::{FailureKind, Record, Request, Tokens};
use crate::db::Database;

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS ai_run (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    at TEXT NOT NULL,
    feature TEXT NOT NULL,
    provider TEXT NOT NULL,
    account TEXT NOT NULL,
    model TEXT,
    outcome TEXT NOT NULL,
    seconds REAL,
    input_tokens INTEGER,
    output_tokens INTEGER,
    cost REAL
);
CREATE INDEX IF NOT EXISTS ai_run_by_feature ON ai_run (feature, at);
";

/// The latest runs, newest first, at most `most`.
pub fn records(db: &Database, most: usize) -> Result<Vec<Record>, String> {
    db.with(|connection| {
        let mut statement = connection.prepare(
            "SELECT feature, provider, account, model, outcome, input_tokens, output_tokens, cost FROM ai_run ORDER BY seq DESC LIMIT ?1",
        )?;
        let rows = statement.query_map(params![most as i64], |row| {
            Ok(Record {
                feature: row.get(0)?,
                provider: row.get(1)?,
                account: row.get(2)?,
                model: row.get(3)?,
                outcome: row.get(4)?,
                tokens: row.get::<_, Option<u64>>(5)?.zip(row.get::<_, Option<u64>>(6)?).map(|(input, output)| Tokens { input, output }),
                cost: row.get(7)?,
            })
        })?;
        rows.collect()
    })
}

/// Record the runs still `running` as `cancelled`: they ended with the app
/// that started them. For the app's start, before any run.
pub fn mark_interrupted(db: &Database) -> Result<usize, String> {
    db.with(|connection| connection.execute("UPDATE ai_run SET outcome = 'cancelled' WHERE outcome = 'running'", []))
}

/// How a run ended.
#[derive(Default)]
pub(super) struct End {
    /// Why it failed; `None` when it answered.
    pub failed: Option<FailureKind>,
    pub model: Option<String>,
    pub tokens: Option<Tokens>,
    pub cost: Option<f64>,
}

/// The record of a run in progress. Dropped before [`Open::close`], the run
/// was cancelled.
pub(super) struct Open {
    records: Option<Arc<Database>>,
    seq: i64,
    started: Instant,
}

impl Open {
    pub(super) fn new(records: Option<Arc<Database>>, request: &Request, provider: &str, account: &str) -> Self {
        let mut open = Self { records, seq: 0, started: Instant::now() };
        let seq = open.write("started", |connection| {
            connection.execute(
                "INSERT INTO ai_run (at, feature, provider, account, model, outcome) VALUES (?1, ?2, ?3, ?4, ?5, 'running')",
                params![chrono::Utc::now().to_rfc3339(), request.feature, provider, account, request.model],
            )?;
            Ok(connection.last_insert_rowid())
        });
        open.seq = seq.unwrap_or_default();
        open
    }

    pub(super) fn close(mut self, end: End) {
        self.end(end.failed.map_or("done", outcome), end);
    }

    fn end(&mut self, outcome: &str, end: End) {
        let (seq, seconds) = (self.seq, self.started.elapsed().as_secs_f64());
        self.write("ended", |connection| {
            connection.execute(
                "UPDATE ai_run SET outcome = ?2, seconds = ?3, model = COALESCE(?4, model), input_tokens = ?5, output_tokens = ?6, cost = ?7 WHERE seq = ?1",
                params![seq, outcome, seconds, end.model, end.tokens.map(|t| t.input as i64), end.tokens.map(|t| t.output as i64), end.cost],
            )
        });
        self.records = None;
    }

    /// A run goes on without its record: failing it for that would be worse.
    fn write<T>(&self, what: &str, write: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Option<T> {
        let written = self.records.as_ref()?.with(write);
        written.inspect_err(|error| tracing::warn!(error, "an AI run that {what} could not be recorded")).ok()
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        if self.records.is_some() {
            self.end("cancelled", End::default());
        }
    }
}

fn outcome(kind: FailureKind) -> &'static str {
    match kind {
        FailureKind::UsageLimit => "usage-limit",
        FailureKind::StopLevel => "stop-level",
        FailureKind::SignedOut => "signed-out",
        FailureKind::ModelUnavailable => "model-unavailable",
        FailureKind::Offline => "offline",
        FailureKind::TimedOut => "timed-out",
        FailureKind::WrongFormat => "wrong-format",
        FailureKind::Refused => "refused",
        FailureKind::Stopped => "stopped",
        FailureKind::Unavailable | FailureKind::Failed => "failed",
    }
}
