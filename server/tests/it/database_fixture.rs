//! Run migrations once and give each app its own writable database files.
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

/// The data folder of the server code that runs inside this test program: one
/// of its own, never that of the app installed here.
pub(crate) fn in_process_data() -> &'static Path {
    static DATA: OnceLock<std::path::PathBuf> = OnceLock::new();
    DATA.get_or_init(|| {
        let data = std::env::temp_dir().join(format!("atelier-it-data-{}", std::process::id()));
        std::env::set_var("ATELIER_DATA_DIR", &data);
        data
    })
}

pub(crate) fn seed(data: &Path) {
    static SETTINGS: OnceLock<Vec<u8>> = OnceLock::new();
    seed_file(data, "settings.db", &SETTINGS, |dir| {
        // Database::new reads the data directory from the environment. Set it
        // only in a child so concurrent tests keep their own directories.
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "database_fixture::independent_databases"])
            .env("ATELIER_DATA_DIR", dir)
            .env("TEST_SETTINGS_TEMPLATE", dir)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
    });
    seed_workbench(data);
}

pub(crate) fn seed_workbench(data: &Path) {
    static WORKBENCH: OnceLock<Vec<u8>> = OnceLock::new();
    seed_file(data, "workbench.db", &WORKBENCH, |dir| {
        drop(atelier::workbench::store::Store::open(&dir.join("workbench.db")).unwrap());
    });
}

fn seed_file(
    data: &Path,
    name: &str,
    template: &OnceLock<Vec<u8>>,
    initialize: impl FnOnce(&Path),
) {
    let mut file = match File::create_new(data.join(name)) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::AlreadyExists => return,
        Err(err) => panic!("Cannot create {name} in {data:?}: {err}"),
    };
    let bytes = template.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        initialize(dir.path());
        // A copy of the database alone must contain every committed change.
        assert!(!dir.path().join(format!("{name}-wal")).exists());
        assert!(!dir.path().join(format!("{name}-journal")).exists());
        fs::read(dir.path().join(name)).unwrap()
    });
    file.write_all(bytes).unwrap();
}

#[test]
fn independent_databases() {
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
    let open = |dir: &Path, name: &str| {
        rusqlite::Connection::open_with_flags(
            dir.join(name),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
        )
        .unwrap()
    };
    open(first.path(), "settings.db")
        .execute(
            "INSERT INTO settings(key, value) VALUES ('sample', 'one')",
            [],
        )
        .unwrap();
    open(first.path(), "workbench.db")
        .execute("CREATE TABLE sample (id INTEGER)", [])
        .unwrap();

    seed(first.path());
    seed(second.path());
    assert_eq!(
        atelier::db::setting_in(&first.path().join("settings.db"), "sample").as_deref(),
        Some("one")
    );
    for (dir, modified) in [(first.path(), true), (second.path(), false)] {
        let settings = open(dir, "settings.db");
        let count: i64 = settings
            .query_row(
                "SELECT count(*) FROM settings WHERE key = 'sample'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, i64::from(modified));
        let workbench = open(dir, "workbench.db");
        let has_table = |name| {
            workbench
                .prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1")
                .unwrap()
                .exists([name])
                .unwrap()
        };
        assert_eq!(has_table("sample"), modified);
        assert!(has_table("session"));
    }
}
