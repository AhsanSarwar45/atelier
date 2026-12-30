//! Database module for atelier
//!
//! Provides SQLite storage for projects, tags, and their relationships.
//! Uses rusqlite with Arc<Mutex<>> for thread-safe access from Axum handlers.

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension, Result as SqliteResult};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use thiserror::Error;
use uuid::Uuid;

/// Database error types
#[derive(Error, Debug)]
pub enum DbError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("Project not found: {0}")]
    ProjectNotFound(String),
    #[error("Tag not found: {0}")]
    TagNotFound(String),
    #[error("Database path error")]
    PathError,
    #[error("Project settings migration failed: {0}")]
    ProjectSettings(String),
    /// A second registration of a path that is already on the home screen.
    /// `projects.path` is UNIQUE, so the insert would fail; naming the project
    /// that already holds the path is an answer a reader can act on, where the
    /// constraint's own sentence is not (bw-uk0k.2).
    #[error("{0} is already on the home screen")]
    ProjectPathAlreadyAdded(String),
}

/// Whether a rusqlite failure is the UNIQUE constraint on `projects.path`.
///
/// The check in `create_project` answers first for every ordinary duplicate;
/// this is only the backstop for two calls that raced past it.
fn is_path_taken(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(failure, Some(message))
            if failure.code == rusqlite::ErrorCode::ConstraintViolation
                && message.contains("projects.path")
    )
}

impl Serialize for DbError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

/// A project stored in the local database
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    pub local_path: Option<String>,
    pub last_opened: String,
    pub created_at: String,
    pub archived_at: Option<String>,
    /// True when this project was registered by the e2e test suite rather
    /// than a real user. Kept out of the default project listing.
    pub is_test: bool,
    /// Atelier itself keeps this project for one of its features, so the user
    /// can neither delete nor archive it.
    #[serde(default)]
    pub managed: bool,
}

fn a_project(row: &rusqlite::Row) -> SqliteResult<Project> {
    Ok(Project {
        id: row.get(0)?,
        name: row.get(1)?,
        path: row.get(2)?,
        local_path: row.get(3)?,
        last_opened: row.get(4)?,
        created_at: row.get(5)?,
        archived_at: row.get(6)?,
        is_test: row.get(7)?,
        managed: row.get(8)?,
    })
}

/// A project with its associated tags
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectWithTags {
    pub id: String,
    pub name: String,
    pub path: String,
    pub local_path: Option<String>,
    pub tags: Vec<Tag>,
    pub last_opened: String,
    pub created_at: String,
    pub archived_at: Option<String>,
    /// True when this project was registered by the e2e test suite rather
    /// than a real user. Kept out of the default project listing.
    pub is_test: bool,
    /// Atelier itself keeps this project for one of its features, so the user
    /// can neither delete nor archive it.
    pub managed: bool,
}

/// A tag stored in the local database
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tag {
    pub id: String,
    pub name: String,
    pub color: String,
}

/// Input for creating a new project
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateProjectInput {
    pub name: String,
    pub path: String,
    pub local_path: Option<String>,
    /// Marks a project registered by the e2e test suite. Absent or false
    /// for every normal, user-created project.
    #[serde(default)]
    pub is_test: bool,
}

/// Input for updating a project
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProjectInput {
    pub name: Option<String>,
    pub path: Option<String>,
    pub local_path: Option<String>,
}

/// Input for creating a new tag
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateTagInput {
    pub name: String,
    pub color: String,
}

/// Input for adding a tag to a project
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTagInput {
    pub project_id: String,
    pub tag_id: String,
}

/// The name the chosen terminal shell is filed under.
///
/// Dotted, so the day there is a second terminal setting the two sit together
/// in a `SELECT` and nobody has to guess which of them `shell` meant.
const TERMINAL_SHELL: &str = "terminal.shell";

/// Thread-safe database wrapper
pub struct Database {
    /// The project whose agent guidance changed, or all projects for global settings.
    pub(crate) guidance_changes: tokio::sync::broadcast::Sender<Option<std::path::PathBuf>>,
    /// The phones listening for notifications now.
    pub(crate) phones: crate::push::phones::Phones,
    conn: Mutex<Connection>,
}

/// One setting, read before anything has been started.
///
/// The listener is taken first on purpose (`app.rs`): a reader whose computer
/// is already serving should meet the bind failure, not a page of healthy
/// startup lines followed by one. But the address to bind is now a stored
/// answer, so something has to read the file before the door is opened —
/// without running a migration, without leaving it open, and without turning
/// a missing or half-written file into a reason not to start.
///
/// Read-only, and every failure is `None`: no file yet on a first run, no
/// table yet on a database older than settings, no row for a reader who never
/// chose. The caller's own default covers all four the same way.
pub fn setting_at_rest(key: &str) -> Option<String> {
    setting_in(&crate::identity::settings_db()?, key)
}

/// Clear one setting, before anything else is running.
///
/// The mirror of [`setting_at_rest`], and used for the same reason: a start
/// that could not take the port it was told to has to be able to forget it,
/// and at that point there is no application state to go through.
pub fn forget_at_rest(key: &str) -> bool {
    let Some(path) = crate::identity::settings_db() else {
        return false;
    };
    let Ok(conn) = Connection::open(&path) else {
        return false;
    };
    conn.execute("DELETE FROM settings WHERE key = ?1", params![key])
        .is_ok()
}

/// The same read, of a named file, so it can be tried against one that is not
/// there and one that is.
pub fn setting_in(path: &Path, key: &str) -> Option<String> {
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .ok()?;
    conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        params![key],
        |row| row.get::<_, String>(0),
    )
    .ok()
    .map(|value| value.trim().to_string())
    .filter(|value| !value.is_empty())
}

impl Database {
    /// Creates a new database connection and initializes the schema
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened or schema creation fails
    pub fn new() -> Result<Self, DbError> {
        let db_path = Self::get_db_path()?;

        // Ensure parent directory exists
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).map_err(|_| DbError::PathError)?;
        }

        let conn = Connection::open(&db_path)?;
        let db = Self {
            guidance_changes: tokio::sync::broadcast::channel(64).0,
            phones: Default::default(),
            conn: Mutex::new(conn),
        };
        db.init_schema()?;
        Ok(db)
    }

    /// Creates an in-memory database, for tests here and in `tests/`.
    pub fn new_in_memory() -> Result<Self, DbError> {
        let conn = Connection::open_in_memory()?;
        let db = Self {
            guidance_changes: tokio::sync::broadcast::channel(64).0,
            phones: Default::default(),
            conn: Mutex::new(conn),
        };
        db.init_schema()?;
        Ok(db)
    }

    /// Gets the database file path in the app data directory
    fn get_db_path() -> Result<PathBuf, DbError> {
        crate::identity::settings_db().ok_or(DbError::PathError)
    }

    /// Initializes the database schema and runs pending migrations
    fn init_schema(&self) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();

        // Enable foreign key enforcement so ON DELETE CASCADE works.
        // SQLite defaults foreign_keys=OFF per connection.
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;

        // The one table here that is not about projects. It holds what the app
        // itself was told to do — one row per setting, keyed by name — and it
        // is in the base batch rather than in a migration because the batch is
        // run on every start with `IF NOT EXISTS`, so a database made before
        // there were settings grows the table the next time it is opened.
        //
        // The table is the only generic thing about it. Nothing reads a
        // setting by string: each one has a named accessor below that gives
        // back the type the setting actually is, so a caller cannot ask for
        // `terminal.shell` and be handed a `String` it forgot to check.
        //
        // Base schema (v0 — initial tables)
        conn.execute_batch(
            r"
            CREATE TABLE IF NOT EXISTS projects (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                path TEXT NOT NULL UNIQUE,
                last_opened TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS tags (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                color TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS project_tags (
                project_id TEXT NOT NULL,
                tag_id TEXT NOT NULL,
                PRIMARY KEY (project_id, tag_id),
                FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE,
                FOREIGN KEY (tag_id) REFERENCES tags(id) ON DELETE CASCADE
            );

            CREATE INDEX IF NOT EXISTS idx_projects_last_opened ON projects(last_opened DESC);
            CREATE INDEX IF NOT EXISTS idx_project_tags_project ON project_tags(project_id);
            CREATE INDEX IF NOT EXISTS idx_project_tags_tag ON project_tags(tag_id);

            CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            ",
        )?;
        conn.execute_batch(crate::ai_run::records::SCHEMA)?;

        // Run pending migrations
        Self::run_migrations(&conn)?;

        Ok(())
    }

    /// Runs all pending migrations in order
    fn run_migrations(conn: &Connection) -> Result<(), DbError> {
        let current_version: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);

        let migrations: Vec<(i64, &str)> = vec![
            (1, "ALTER TABLE projects ADD COLUMN local_path TEXT"),
            (2, "ALTER TABLE projects ADD COLUMN archived_at TEXT"),
            (
                3,
                "CREATE TABLE IF NOT EXISTS project_bead_counts (
                    project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
                    open INTEGER NOT NULL DEFAULT 0,
                    in_progress INTEGER NOT NULL DEFAULT 0,
                    inreview INTEGER NOT NULL DEFAULT 0,
                    closed INTEGER NOT NULL DEFAULT 0,
                    data_source TEXT,
                    updated_at TEXT NOT NULL
                )",
            ),
            (4, "ALTER TABLE project_bead_counts ADD COLUMN manager_review INTEGER NOT NULL DEFAULT 0"),
            (5, "ALTER TABLE project_bead_counts ADD COLUMN cancelled INTEGER NOT NULL DEFAULT 0"),
            (6, "ALTER TABLE projects ADD COLUMN is_test INTEGER NOT NULL DEFAULT 0"),
            (7, "ALTER TABLE projects ADD COLUMN uses_beads INTEGER NOT NULL DEFAULT 1"),
            (8, "ALTER TABLE projects DROP COLUMN uses_beads"),
            // The board has been removed, and with it the counts the home screen drew.
            (9, "DROP TABLE IF EXISTS project_bead_counts"),
            (10, "ALTER TABLE projects ADD COLUMN managed INTEGER NOT NULL DEFAULT 0"),
        ];

        let now = Utc::now().to_rfc3339();
        for (version, sql) in migrations {
            if version > current_version {
                if version == 8 {
                    migrate_project_settings(conn)?;
                }
                conn.execute_batch(sql)?;
                if version == 7 {
                    // Older rows predate an explicit capability. Backfill that
                    // one legacy ambiguity from the board layout the old app
                    // required. After migration, the stored choice is the only
                    // runtime truth; the UI never probes project files.
                    let mut stmt = conn.prepare("SELECT id, path, local_path FROM projects")?;
                    let rows = stmt
                        .query_map([], |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, Option<String>>(2)?,
                            ))
                        })?
                        .collect::<SqliteResult<Vec<_>>>()?;
                    drop(stmt);
                    for (id, path, local_path) in rows {
                        let has_board = path.starts_with("dolt://")
                            || std::path::Path::new(local_path.as_deref().unwrap_or(&path))
                                .join(".beads")
                                .is_dir();
                        conn.execute(
                            "UPDATE projects SET uses_beads = ?1 WHERE id = ?2",
                            params![has_board, id],
                        )?;
                    }
                }
                conn.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                    params![version, now],
                )?;
                tracing::info!("Applied migration v{}", version);
            }
        }
        // The new-chat workers choice was saved with the provider under its old key.
        crate::workbench::store::legacy_names::rename_provider_setting(conn, crate::routes::new_chat::WORKERS)?;

        Ok(())
    }

    /// Read or write a table another module keeps in this database.
    pub(crate) fn with<T>(&self, work: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, String> {
        let conn = self.conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        work(&conn).map_err(|error| error.to_string())
    }

    // ===== Settings =====

    pub fn setting(&self, key: &str) -> Result<Option<String>, DbError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?
            .map(|value: String| value.trim().to_string())
            .filter(|value| !value.is_empty()))
    }

    pub fn set_setting(&self, key: &str, value: Option<&str>) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        match value.map(str::trim).filter(|value| !value.is_empty()) {
            Some(value) => conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )?,
            None => conn.execute("DELETE FROM settings WHERE key = ?1", params![key])?,
        };
        Ok(())
    }

    /// Which shell the terminal opens, or `None` for whatever this computer
    /// records for the user (`terminal/shell.rs`).
    ///
    /// Absent and empty are the same answer, and only one of them is ever
    /// written: clearing the setting deletes the row rather than storing a
    /// blank, so "nothing chosen" has one spelling in the file and cannot be
    /// two states that behave the same until one of them does not.
    pub fn terminal_shell(&self) -> Result<Option<PathBuf>, DbError> {
        let conn = self.conn.lock().unwrap();
        let stored: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![TERMINAL_SHELL],
                |row| row.get(0),
            )
            .optional()?;
        Ok(stored
            .map(|named| named.trim().to_string())
            .filter(|named| !named.is_empty())
            .map(PathBuf::from))
    }

    /// Writes which shell the terminal should open, or clears the choice.
    ///
    /// Nothing is checked here. Whether a path is one this computer can
    /// actually run is a question with an answer a person needs to read, and
    /// the place that can hand them one is the route (`terminal/settings.rs`);
    /// a refusal from this layer would arrive as a database error.
    pub fn set_terminal_shell(&self, chosen: Option<&Path>) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        match chosen {
            Some(chosen) => {
                conn.execute(
                    "INSERT INTO settings (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![TERMINAL_SHELL, chosen.to_string_lossy()],
                )?;
            }
            None => {
                conn.execute(
                    "DELETE FROM settings WHERE key = ?1",
                    params![TERMINAL_SHELL],
                )?;
            }
        }
        Ok(())
    }

    // ===== Project CRUD =====

    /// Gets projects with their tags, optionally including archived and/or test projects
    pub fn get_projects_with_tags_filtered(
        &self,
        include_archived: bool,
        include_test: bool,
    ) -> Result<Vec<ProjectWithTags>, DbError> {
        let projects = self.get_projects_filtered(include_archived, include_test)?;
        let mut result = Vec::with_capacity(projects.len());

        for project in projects {
            let tags = self.get_project_tags(&project.id)?;
            result.push(ProjectWithTags {
                id: project.id,
                name: project.name,
                path: project.path,
                local_path: project.local_path,
                tags,
                last_opened: project.last_opened,
                created_at: project.created_at,
                archived_at: project.archived_at,
                is_test: project.is_test,
                managed: project.managed,
            });
        }

        Ok(result)
    }

    /// Gets projects, optionally including archived and/or test projects
    pub fn get_projects_filtered(&self, include_archived: bool, include_test: bool) -> Result<Vec<Project>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut conditions: Vec<&str> = Vec::new();
        if !include_archived {
            conditions.push("archived_at IS NULL");
        }
        if !include_test {
            conditions.push("is_test = 0");
        }
        let sql = if conditions.is_empty() {
            "SELECT id, name, path, local_path, last_opened, created_at, archived_at, is_test, managed FROM projects ORDER BY last_opened DESC".to_string()
        } else {
            format!(
                "SELECT id, name, path, local_path, last_opened, created_at, archived_at, is_test, managed FROM projects WHERE {} ORDER BY last_opened DESC",
                conditions.join(" AND ")
            )
        };
        let mut stmt = conn.prepare(&sql)?;

        let projects = stmt
            .query_map([], a_project)?
            .collect::<SqliteResult<Vec<_>>>()?;

        Ok(projects)
    }

    /// Creates a new project.
    ///
    /// A path already on the home screen is refused by name rather than left
    /// to the UNIQUE constraint on `projects.path`, whose sentence is SQLite's
    /// and not a reader's (bw-uk0k.2). The check runs before the insert, and
    /// the constraint is still translated afterwards, so two calls racing for
    /// the same path answer as a duplicate rather than as a 500.
    pub fn create_project(&self, input: CreateProjectInput) -> Result<Project, DbError> {
        if let Some(existing) = self.get_project_by_path(&input.path)? {
            return Err(DbError::ProjectPathAlreadyAdded(existing.name));
        }

        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();

        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO projects (id, name, path, local_path, last_opened, created_at, is_test) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![id, input.name, input.path, input.local_path, now, now, input.is_test],
        )
        .map_err(|error| if is_path_taken(&error) {
            DbError::ProjectPathAlreadyAdded(input.name.clone())
        } else {
            DbError::Sqlite(error)
        })?;

        Ok(Project {
            id,
            name: input.name,
            path: input.path,
            local_path: input.local_path,
            last_opened: now.clone(),
            created_at: now,
            archived_at: None,
            is_test: input.is_test,
            managed: false,
        })
    }

    /// Updates an existing project
    pub fn update_project(&self, id: &str, input: UpdateProjectInput) -> Result<Project, DbError> {
        let conn = self.conn.lock().unwrap();

        // Check if project exists
        let exists: bool = conn
            .query_row("SELECT 1 FROM projects WHERE id = ?1", params![id], |_| {
                Ok(true)
            })
            .unwrap_or(false);

        if !exists {
            return Err(DbError::ProjectNotFound(id.to_string()));
        }

        // Update fields if provided
        if let Some(ref name) = input.name {
            conn.execute(
                "UPDATE projects SET name = ?1 WHERE id = ?2",
                params![name, id],
            )?;
        }

        if let Some(ref path) = input.path {
            conn.execute(
                "UPDATE projects SET path = ?1 WHERE id = ?2",
                params![path, id],
            )?;
        }

        if let Some(ref local_path) = input.local_path {
            conn.execute(
                "UPDATE projects SET local_path = ?1 WHERE id = ?2",
                params![local_path, id],
            )?;
        }

        // Update last_opened
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE projects SET last_opened = ?1 WHERE id = ?2",
            params![now, id],
        )?;

        // Fetch and return updated project
        let project = conn.query_row(
            "SELECT id, name, path, local_path, last_opened, created_at, archived_at, is_test, managed FROM projects WHERE id = ?1",
            params![id],
            a_project,
        )?;

        Ok(project)
    }

    pub fn get_project(&self, id: &str) -> Result<Project, DbError> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT id, name, path, local_path, last_opened, created_at, archived_at, is_test, managed FROM projects WHERE id = ?1",
            params![id],
            a_project,
        ).optional()?.ok_or_else(|| DbError::ProjectNotFound(id.to_string()))
    }

    /// Deletes a project by ID
    pub fn delete_project(&self, id: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        let rows = conn.execute("DELETE FROM projects WHERE id = ?1", params![id])?;

        if rows == 0 {
            return Err(DbError::ProjectNotFound(id.to_string()));
        }

        Ok(())
    }

    /// List the project at `path` as one Atelier itself keeps, under `name`.
    /// It is created when there is none and shown again when it was hidden.
    pub fn show_managed_project(&self, name: &str, path: &str) -> Result<Project, DbError> {
        let project = match self.get_project_by_path(path)? {
            Some(project) => project,
            None => self.create_project(CreateProjectInput { name: name.into(), path: path.into(), local_path: None, is_test: false })?,
        };
        self.conn.lock().unwrap().execute("UPDATE projects SET managed = 1, archived_at = NULL WHERE id = ?1", params![project.id])?;
        self.get_project(&project.id)
    }

    /// Archives a project by setting archived_at timestamp
    pub fn archive_project(&self, id: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        let rows = conn.execute(
            "UPDATE projects SET archived_at = ?1 WHERE id = ?2",
            params![now, id],
        )?;
        if rows == 0 {
            return Err(DbError::ProjectNotFound(id.to_string()));
        }
        Ok(())
    }

    /// Unarchives a project by clearing archived_at
    pub fn unarchive_project(&self, id: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        let rows = conn.execute(
            "UPDATE projects SET archived_at = NULL WHERE id = ?1",
            params![id],
        )?;
        if rows == 0 {
            return Err(DbError::ProjectNotFound(id.to_string()));
        }
        Ok(())
    }

    /// Updates `last_opened` to current time without touching any other field. Returns ProjectNotFound when no row matches.
    pub fn touch_project(&self, id: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        let rows = conn.execute(
            "UPDATE projects SET last_opened = ?1 WHERE id = ?2",
            params![now, id],
        )?;
        if rows == 0 {
            return Err(DbError::ProjectNotFound(id.to_string()));
        }
        Ok(())
    }

    /// Looks up a project by its `path` column.
    ///
    /// Returns `Ok(None)` when no project matches (not an error — the caller
    /// may be handling a path unknown to the local DB).
    ///
    /// On Windows the `projects` table may hold paths with backslashes while
    /// a handler may normalize incoming paths to forward slashes,
    /// so we match both the exact path and the backslash-swapped variant.
    pub fn get_project_by_path(&self, path: &str) -> Result<Option<Project>, DbError> {
        let conn = self.conn.lock().unwrap();
        let alt_path = path.replace('/', "\\");
        let row = conn.query_row(
            "SELECT id, name, path, local_path, last_opened, created_at, archived_at, is_test, managed
             FROM projects WHERE path = ?1 OR path = ?2",
            params![path, alt_path],
            a_project,
        );

        match row {
            Ok(project) => Ok(Some(project)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(DbError::Sqlite(e)),
        }
    }

    // ===== Tag CRUD =====

    /// Gets all tags
    pub fn get_tags(&self) -> Result<Vec<Tag>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id, name, color FROM tags ORDER BY name")?;

        let tags = stmt
            .query_map([], |row| {
                Ok(Tag {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    color: row.get(2)?,
                })
            })?
            .collect::<SqliteResult<Vec<_>>>()?;

        Ok(tags)
    }

    /// Creates a new tag
    pub fn create_tag(&self, input: CreateTagInput) -> Result<Tag, DbError> {
        let id = Uuid::new_v4().to_string();

        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO tags (id, name, color) VALUES (?1, ?2, ?3)",
            params![id, input.name, input.color],
        )?;

        Ok(Tag {
            id,
            name: input.name,
            color: input.color,
        })
    }

    /// Deletes a tag by ID
    pub fn delete_tag(&self, id: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        let rows = conn.execute("DELETE FROM tags WHERE id = ?1", params![id])?;

        if rows == 0 {
            return Err(DbError::TagNotFound(id.to_string()));
        }

        Ok(())
    }

    // ===== Project-Tag Relationships =====

    /// Gets all tags for a project
    pub fn get_project_tags(&self, project_id: &str) -> Result<Vec<Tag>, DbError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT t.id, t.name, t.color FROM tags t
             INNER JOIN project_tags pt ON t.id = pt.tag_id
             WHERE pt.project_id = ?1
             ORDER BY t.name",
        )?;

        let tags = stmt
            .query_map(params![project_id], |row| {
                Ok(Tag {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    color: row.get(2)?,
                })
            })?
            .collect::<SqliteResult<Vec<_>>>()?;

        Ok(tags)
    }

    /// Adds a tag to a project
    pub fn add_tag_to_project(&self, project_id: &str, tag_id: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();

        // Verify project exists
        let project_exists: bool = conn
            .query_row(
                "SELECT 1 FROM projects WHERE id = ?1",
                params![project_id],
                |_| Ok(true),
            )
            .unwrap_or(false);

        if !project_exists {
            return Err(DbError::ProjectNotFound(project_id.to_string()));
        }

        // Verify tag exists
        let tag_exists: bool = conn
            .query_row("SELECT 1 FROM tags WHERE id = ?1", params![tag_id], |_| {
                Ok(true)
            })
            .unwrap_or(false);

        if !tag_exists {
            return Err(DbError::TagNotFound(tag_id.to_string()));
        }

        // Insert relationship (ignore if already exists)
        conn.execute(
            "INSERT OR IGNORE INTO project_tags (project_id, tag_id) VALUES (?1, ?2)",
            params![project_id, tag_id],
        )?;

        Ok(())
    }

    /// Removes a tag from a project
    pub fn remove_tag_from_project(&self, project_id: &str, tag_id: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM project_tags WHERE project_id = ?1 AND tag_id = ?2",
            params![project_id, tag_id],
        )?;

        Ok(())
    }
}

fn migrate_project_settings(conn: &Connection) -> Result<(), DbError> {
    let data_dir = crate::identity::data_dir().ok_or(DbError::PathError)?;
    let mut stmt = conn.prepare("SELECT path, local_path, uses_beads FROM projects")?;
    let rows = stmt.query_map([], |row| Ok((
        row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?, row.get::<_, bool>(2)?,
    )))?.collect::<SqliteResult<Vec<_>>>()?;
    drop(stmt);
    for (path, local_path, _uses_beads) in rows {
        let raw = local_path.as_deref().unwrap_or(&path);
        if raw.starts_with("dolt://") { continue; }
        let Ok(root) = std::fs::canonicalize(raw) else { continue; };
        if crate::project_manifest::locate(&root, &data_dir).is_some() { continue; }
        let manifest = crate::project_manifest::infer(&root);
        crate::project_manifest::create(
            &root, &data_dir, crate::project_manifest::ManifestStorage::Personal, &manifest,
        ).map_err(DbError::ProjectSettings)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_create_and_get_project() {
        let db = Database::new_in_memory().unwrap();

        let project = db
            .create_project(CreateProjectInput {
                name: "Test Project".to_string(),
                path: "/path/to/project".to_string(),
                local_path: None,
                is_test: false,
            })
            .unwrap();

        assert_eq!(project.name, "Test Project");
        assert_eq!(project.path, "/path/to/project");

        let projects = db.get_projects_filtered(false, false).unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].id, project.id);
    }

    /// A folder already on the home screen is refused by the name of the
    /// project that holds it, and nothing SQLite said about its UNIQUE
    /// constraint reaches the caller (bw-uk0k.2).
    #[test]
    fn adding_a_path_already_added_names_the_project_that_holds_it() {
        let db = Database::new_in_memory().unwrap();
        let first = db
            .create_project(CreateProjectInput {
                name: "Atelier".to_string(),
                path: "/work/atelier".to_string(),
                local_path: None,
                is_test: false,
            })
            .unwrap();

        let refused = db
            .create_project(CreateProjectInput {
                name: "Atelier again".to_string(),
                path: "/work/atelier".to_string(),
                local_path: None,
                is_test: false,
            })
            .unwrap_err();

        assert!(
            matches!(&refused, DbError::ProjectPathAlreadyAdded(name) if name == "Atelier"),
            "{refused:?}"
        );
        let said = refused.to_string();
        assert_eq!(said, "Atelier is already on the home screen");
        assert!(!said.contains("UNIQUE"), "{said}");
        assert!(!said.to_lowercase().contains("sqlite"), "{said}");

        let projects = db.get_projects_filtered(false, false).unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].id, first.id);
    }

    #[test]
    fn test_update_project() {
        let db = Database::new_in_memory().unwrap();

        let project = db
            .create_project(CreateProjectInput {
                name: "Original".to_string(),
                path: "/path".to_string(),
                local_path: None,
                is_test: false,
            })
            .unwrap();

        let updated = db
            .update_project(
                &project.id,
                UpdateProjectInput {
                    name: Some("Updated".to_string()),
                    path: None,
                    local_path: None,
                },
            )
            .unwrap();

        assert_eq!(updated.name, "Updated");
        assert_eq!(updated.path, "/path");
    }

    #[test]
    fn test_delete_project() {
        let db = Database::new_in_memory().unwrap();

        let project = db
            .create_project(CreateProjectInput {
                name: "To Delete".to_string(),
                path: "/delete/me".to_string(),
                local_path: None,
                is_test: false,
            })
            .unwrap();

        db.delete_project(&project.id).unwrap();

        let projects = db.get_projects_filtered(false, false).unwrap();
        assert!(projects.is_empty());
    }

    #[test]
    fn test_create_and_get_tag() {
        let db = Database::new_in_memory().unwrap();

        let tag = db
            .create_tag(CreateTagInput {
                name: "Frontend".to_string(),
                color: "#3b82f6".to_string(),
            })
            .unwrap();

        assert_eq!(tag.name, "Frontend");
        assert_eq!(tag.color, "#3b82f6");

        let tags = db.get_tags().unwrap();
        assert_eq!(tags.len(), 1);
    }

    #[test]
    fn test_project_tag_relationship() {
        let db = Database::new_in_memory().unwrap();

        let project = db
            .create_project(CreateProjectInput {
                name: "Project".to_string(),
                path: "/project".to_string(),
                local_path: None,
                is_test: false,
            })
            .unwrap();

        let tag = db
            .create_tag(CreateTagInput {
                name: "Urgent".to_string(),
                color: "#ef4444".to_string(),
            })
            .unwrap();

        db.add_tag_to_project(&project.id, &tag.id).unwrap();

        let project_tags = db.get_project_tags(&project.id).unwrap();
        assert_eq!(project_tags.len(), 1);
        assert_eq!(project_tags[0].id, tag.id);

        db.remove_tag_from_project(&project.id, &tag.id).unwrap();

        let project_tags = db.get_project_tags(&project.id).unwrap();
        assert!(project_tags.is_empty());
    }

    #[test]
    fn test_archive_unarchive_project() {
        let db = Database::new_in_memory().unwrap();
        let project = db
            .create_project(CreateProjectInput {
                name: "Archivable".to_string(),
                path: "/archive/me".to_string(),
                local_path: None,
                is_test: false,
            })
            .unwrap();

        // Initially visible
        let projects = db.get_projects_filtered(false, false).unwrap();
        assert_eq!(projects.len(), 1);

        // Archive it
        db.archive_project(&project.id).unwrap();
        let active = db.get_projects_filtered(false, false).unwrap();
        assert!(active.is_empty());
        let all = db.get_projects_filtered(true, false).unwrap();
        assert_eq!(all.len(), 1);
        assert!(all[0].archived_at.is_some());

        // Unarchive it
        db.unarchive_project(&project.id).unwrap();
        let active = db.get_projects_filtered(false, false).unwrap();
        assert_eq!(active.len(), 1);
        assert!(active[0].archived_at.is_none());
    }

    #[test]
    fn test_test_project_excluded_by_default_and_included_on_request() {
        let db = Database::new_in_memory().unwrap();

        let real = db
            .create_project(CreateProjectInput {
                name: "Real".to_string(),
                path: "/real/project".to_string(),
                local_path: None,
                is_test: false,
            })
            .unwrap();

        let fixture = db
            .create_project(CreateProjectInput {
                name: "Fixture".to_string(),
                path: "/fixture/project".to_string(),
                local_path: None,
                is_test: true,
            })
            .unwrap();

        assert!(!real.is_test);
        assert!(fixture.is_test);

        // Default listing hides the test project
        let default_list = db.get_projects_filtered(false, false).unwrap();
        assert_eq!(default_list.len(), 1);
        assert_eq!(default_list[0].id, real.id);

        // Asking for test projects surfaces both
        let with_test = db.get_projects_filtered(false, true).unwrap();
        assert_eq!(with_test.len(), 2);
        assert!(with_test.iter().any(|p| p.id == real.id));
        assert!(with_test.iter().any(|p| p.id == fixture.id));

        // Same behavior via the tags-joined variant used by the API
        let default_with_tags = db.get_projects_with_tags_filtered(false, false).unwrap();
        assert_eq!(default_with_tags.len(), 1);
        assert_eq!(default_with_tags[0].id, real.id);

        let all_with_tags = db.get_projects_with_tags_filtered(false, true).unwrap();
        assert_eq!(all_with_tags.len(), 2);
    }

    #[test]
    fn test_touch_project_updates_last_opened() {
        let db = Database::new_in_memory().unwrap();
        let project = db
            .create_project(CreateProjectInput {
                name: "Touchable".to_string(),
                path: "/touch/me".to_string(),
                local_path: None,
                is_test: false,
            })
            .unwrap();

        let original = project.last_opened.clone();
        // Sleep so the RFC3339 timestamp is guaranteed to differ on fast machines
        std::thread::sleep(std::time::Duration::from_millis(20));

        db.touch_project(&project.id).unwrap();

        let projects = db.get_projects_filtered(false, false).unwrap();
        let touched = projects
            .iter()
            .find(|p| p.id == project.id)
            .expect("project should still exist after touch");

        // last_opened bumped (RFC3339 string compare is monotonic for same TZ)
        assert_ne!(touched.last_opened, original);
        assert!(
            touched.last_opened.as_str() > original.as_str(),
            "expected new last_opened ({}) > original ({})",
            touched.last_opened,
            original
        );
        // Other fields untouched
        assert_eq!(touched.name, project.name);
        assert_eq!(touched.path, project.path);
    }

    #[test]
    fn test_touch_project_not_found() {
        let db = Database::new_in_memory().unwrap();
        let result = db.touch_project("does-not-exist-uuid");
        assert!(matches!(result, Err(DbError::ProjectNotFound(_))));
    }

    #[test]
    fn test_get_projects_with_tags() {
        let db = Database::new_in_memory().unwrap();

        let project = db
            .create_project(CreateProjectInput {
                name: "Test".to_string(),
                path: "/test".to_string(),
                local_path: None,
                is_test: false,
            })
            .unwrap();

        let tag = db
            .create_tag(CreateTagInput {
                name: "Tag1".to_string(),
                color: "#000".to_string(),
            })
            .unwrap();

        db.add_tag_to_project(&project.id, &tag.id).unwrap();

        let projects = db.get_projects_with_tags_filtered(false, false).unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].tags.len(), 1);
        assert_eq!(projects[0].tags[0].name, "Tag1");
    }

    // ── get_project_by_path ──────────────────────────────────────────

    #[test]
    fn test_get_project_by_path_found() {
        let db = Database::new_in_memory().unwrap();
        let created = db
            .create_project(CreateProjectInput {
                name: "Lookup".to_string(),
                path: "/lookup/by/path".to_string(),
                local_path: None,
                is_test: false,
            })
            .unwrap();

        let found = db.get_project_by_path("/lookup/by/path").unwrap();
        assert!(found.is_some());
        assert_eq!(found.unwrap().id, created.id);
    }

    #[test]
    fn test_get_project_by_path_not_found() {
        let db = Database::new_in_memory().unwrap();
        let found = db.get_project_by_path("/does/not/exist").unwrap();
        assert!(found.is_none());
    }

    #[test]
    fn test_get_project_by_path_matches_windows_backslash_variant() {
        // Project created with backslashes (as Windows frontends might send)
        // should still match when the caller passes the forward-slash variant
        // that a handler normalizes to before looking up.
        let db = Database::new_in_memory().unwrap();
        let created = db
            .create_project(CreateProjectInput {
                name: "Win".to_string(),
                path: "M:\\repos\\win\\project".to_string(),
                local_path: None,
                is_test: false,
            })
            .unwrap();

        let found = db.get_project_by_path("M:/repos/win/project").unwrap();
        assert!(found.is_some(), "forward-slash lookup should match backslash-stored path");
        assert_eq!(found.unwrap().id, created.id);
    }
}
