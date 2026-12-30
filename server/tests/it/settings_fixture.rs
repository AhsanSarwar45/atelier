//! Migrate the empty settings database once. Each app opens its own copy.
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

pub(crate) fn seed(data: &Path) {
    static EMPTY: OnceLock<Vec<u8>> = OnceLock::new();
    let bytes = EMPTY.get_or_init(|| {
        // Database::new reads the data directory from the environment. Set it
        // only in a child so concurrent tests keep their own directories.
        let dir = tempfile::tempdir().unwrap();
        let result = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "settings_fixture::independent_settings_databases",
            ])
            .env("ATELIER_DATA_DIR", dir.path())
            .env("TEST_SETTINGS_TEMPLATE", dir.path())
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert!(!dir.path().join("settings.db-wal").exists());
        assert!(!dir.path().join("settings.db-journal").exists());
        fs::read(dir.path().join("settings.db")).unwrap()
    });
    let mut file = match File::create_new(data.join("settings.db")) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::AlreadyExists => return,
        Err(err) => panic!("Cannot create the settings database in {data:?}: {err}"),
    };
    file.write_all(bytes).unwrap();
}

#[test]
fn independent_settings_databases() {
    if let Some(directory) = std::env::var_os("TEST_SETTINGS_TEMPLATE") {
        let path = Path::new(&directory).join("settings.db");
        assert_eq!(atelier::identity::settings_db().as_ref(), Some(&path));
        assert!(!path.exists());
        drop(atelier::db::Database::new().unwrap());
        return;
    }

    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    seed(first.path());
    let first_db = first.path().join("settings.db");
    let db = rusqlite::Connection::open(&first_db).unwrap();
    db.execute(
        "INSERT INTO settings(key, value) VALUES ('sample', 'one')",
        [],
    )
    .unwrap();
    drop(db);
    seed(first.path());
    seed(second.path());
    assert_eq!(
        atelier::db::setting_in(&first_db, "sample").as_deref(),
        Some("one")
    );
    let second_db = rusqlite::Connection::open_with_flags(
        second.path().join("settings.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let count: i64 = second_db
        .query_row(
            "SELECT count(*) FROM settings WHERE key = 'sample'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
}
