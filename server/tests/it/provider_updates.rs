//! Provider CLI updates: the app says when a provider's command-line tool
//! has a newer release, and updates it on request.
//!
//! Run the way the user meets it: the real app, with stand-in `claude` and
//! `codex` programs that print a version and update themselves the way the
//! real ones do, and a stand-in npm registry that names the latest release.
//! Nothing here reaches the network or the user's own tools.
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const CLAUDE_PACKAGE: &str = "@anthropic-ai/claude-code";
const CODEX_PACKAGE: &str = "@openai/codex";

struct App {
    running: Child,
    port: u16,
    tools: PathBuf,
    /// Holds the stand-in for the system's password window.
    windows: PathBuf,
    _scratch: tempfile::TempDir,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.running.kill();
        let _ = self.running.wait();
        // A folder made read-only could not be deleted.
        let _ = std::fs::set_permissions(&self.tools, std::fs::Permissions::from_mode(0o755));
    }
}

impl App {
    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    async fn updates(&self, refresh: bool) -> Vec<Value> {
        let response = reqwest::get(self.url(&format!("/api/providers/updates?refresh={refresh}"))).await.unwrap();
        assert_eq!(response.status(), 200, "GET /api/providers/updates answers 200");
        response.json::<Value>().await.unwrap().as_array().expect("the updates are a list").clone()
    }

    async fn one(&self, provider: &str, refresh: bool) -> Value {
        self.updates(refresh).await.into_iter().find(|row| row["provider"] == provider)
            .unwrap_or_else(|| panic!("no row for {provider}"))
    }

    async fn start(&self, provider: &str) -> reqwest::Response {
        reqwest::Client::new().post(self.url(&format!("/api/providers/{provider}/update"))).send().await.unwrap()
    }

    /// The provider's row once its update has stopped running.
    async fn finished(&self, provider: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let row = self.one(provider, false).await;
            let phase = row["run"]["phase"].as_str().unwrap_or_default().to_string();
            if phase == "done" || phase == "failed" {
                return row;
            }
            assert!(Instant::now() < deadline, "the {provider} update never finished: {row}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// What the password window was asked to run, one line for each opening.
    fn password_windows(&self) -> String {
        std::fs::read_to_string(self.windows.join("elevate.log")).unwrap_or_default()
    }

    fn installed(&self, tool: &str) -> String {
        std::fs::read_to_string(self.tools.join(format!("{tool}.version"))).unwrap().trim().to_string()
    }
}

/// A stand-in for one provider's CLI. It prints `banner` with the version in
/// `<tool>.version` for `--version`; `update` waits `delay` seconds, prints a
/// line, and either installs `<tool>.next` or fails with `failure`.
struct Tool<'a> {
    name: &'a str,
    banner: &'a str,
    installed: &'a str,
    next: &'a str,
    delay: &'a str,
    failure: Option<&'a str>,
}

fn write_tool(dir: &Path, tool: &Tool) -> PathBuf {
    std::fs::write(dir.join(format!("{}.version", tool.name)), tool.installed).unwrap();
    std::fs::write(dir.join(format!("{}.next", tool.name)), tool.next).unwrap();
    let update = match tool.failure {
        Some(message) => format!("echo 'Checking for updates'; echo '{message}' >&2; exit 1"),
        // npm's own words when it may not write to the folder it installs in.
        None => format!("echo 'Checking for updates'; [ -w \"$dir\" ] || {{ echo \"npm error EACCES: permission denied, rename '$dir'\" >&2; exit 1; }}; cp \"$dir/{0}.next\" \"$dir/{0}.version\"; echo 'Updated'", tool.name),
    };
    let banner = tool.banner.replace("{v}", "$(cat \"$dir/NAME.version\")").replace("NAME", tool.name);
    let script = format!(
        "#!/bin/sh\ndir=\"$(dirname \"$0\")\"\ncase \"$1\" in\n  --version) echo \"{banner}\" ;;\n  update) sleep {delay}; {update} ;;\n  *) exit 2 ;;\nesac\n",
        delay = tool.delay,
    );
    let path = dir.join(tool.name);
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// A registry that answers `/-/package/<name>/dist-tags` the way npm does.
fn registry(tags: HashMap<&'static str, Value>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            if reader.read_line(&mut first).is_err() {
                continue;
            }
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let path = first.split_whitespace().nth(1).unwrap_or_default().replace("%40", "@").replace("%2F", "/").replace("%2f", "/");
            let found = tags.iter().find(|(package, _)| path == format!("/-/package/{package}/dist-tags"));
            let (status, body) = match found {
                Some((_, tags)) => ("200 OK", tags.to_string()),
                None => ("404 Not Found", "{\"error\":\"Not found\"}".to_string()),
            };
            let _ = write!(stream, "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            let _ = stream.flush();
            let mut rest = Vec::new();
            let _ = reader.read_to_end(&mut rest);
        }
    });
    format!("http://{address}")
}

fn clean(program: &mut Command) -> &mut Command {
    for (name, _) in std::env::vars() {
        if name.starts_with("ATELIER_") || name.starts_with("BEADS_WEB_") || name == "CLAUDE_PATH" || name == "CODEX_PATH" {
            program.env_remove(name);
        }
    }
    program
}

struct Setup<'a> {
    claude: Tool<'a>,
    codex: Tool<'a>,
    claude_tags: Value,
    codex_tags: Value,
    claude_settings: Option<Value>,
    registry: Option<String>,
    /// The CLIs are installed in a folder this user may not write to, and the
    /// password window does this once it opens.
    password: Option<&'a str>,
}

/// The password window takes the password after a moment, and the command
/// then runs with the right to write to the folder.
const PASSWORD_ENTERED: &str = "sleep 2; chmod u+w \"$run/../tools\"; exec \"$@\"";
/// `pkexec` ends with 126 when its window is closed.
const PASSWORD_CANCELED: &str = "exit 126";

fn default_setup<'a>() -> Setup<'a> {
    Setup {
        claude: Tool { name: "claude", banner: "{v} (Claude Code)", installed: "1.0.0", next: "1.1.0", delay: "0", failure: None },
        codex: Tool { name: "codex", banner: "codex-cli {v}", installed: "0.5.0", next: "0.5.0", delay: "0", failure: None },
        claude_tags: json!({"latest": "1.1.0", "stable": "1.0.5", "next": "1.2.0-beta.1"}),
        codex_tags: json!({"latest": "0.5.0", "native": "0.1.2505291658"}),
        claude_settings: None,
        registry: None,
        password: None,
    }
}

async fn app(setup: Setup<'_>) -> App {
    let scratch = tempfile::tempdir().unwrap();
    let data = scratch.path().join("data");
    let home = scratch.path().join("home");
    let tools = scratch.path().join("tools");
    let windows = scratch.path().join("windows");
    for folder in [&data, &home, &tools, &windows, &home.join(".claude"), &home.join(".codex")] {
        std::fs::create_dir_all(folder).unwrap();
    }
    crate::settings_fixture::seed(&data);
    if let Some(settings) = &setup.claude_settings {
        std::fs::write(home.join(".claude/settings.json"), settings.to_string()).unwrap();
    }
    let claude = write_tool(&tools, &setup.claude);
    let codex = write_tool(&tools, &setup.codex);
    let elevate = windows.join("elevate");
    let answer = setup.password.unwrap_or("exit 127");
    std::fs::write(&elevate, format!("#!/bin/sh\nrun=\"$(dirname \"$0\")\"\necho \"$*\" >> \"$run/elevate.log\"\n{answer}\n")).unwrap();
    std::fs::set_permissions(&elevate, std::fs::Permissions::from_mode(0o755)).unwrap();
    if setup.password.is_some() {
        for tool in [&claude, &codex] {
            std::fs::set_permissions(tool, std::fs::Permissions::from_mode(0o555)).unwrap();
        }
        std::fs::set_permissions(&tools, std::fs::Permissions::from_mode(0o555)).unwrap();
    }
    use std::os::unix::fs::MetadataExt as _;
    let me = std::fs::metadata(&home).unwrap().uid();
    let registry = setup.registry.clone().unwrap_or_else(|| {
        registry(HashMap::from([(CLAUDE_PACKAGE, setup.claude_tags.clone()), (CODEX_PACKAGE, setup.codex_tags.clone())]))
    });
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut running = clean(&mut Command::new(env!("CARGO_BIN_EXE_atelier")))
        .args(["run", "--no-browser"])
        .envs(crate::no_installed_programs())
        .env("ATELIER_DATA_DIR", &data)
        .env("XDG_DATA_HOME", &data)
        .env("HOME", &home)
        .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
        .env("CODEX_HOME", home.join(".codex"))
        .env("CLAUDE_PATH", &claude)
        .env("CODEX_PATH", &codex)
        .env("ATELIER_NPM_REGISTRY", &registry)
        .env("ATELIER_SUDO_ELEVATE", &elevate)
        .env("ATELIER_SUDO_OWNER", me.to_string())
        .env("BEADS_WEB_HOST", "127.0.0.1")
        .env("BEADS_WEB_PORT", port.to_string())
        .env("ATELIER_PORT", port.to_string())
        .stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().unwrap();
    let out = running.stdout.take().unwrap();
    let (tell, said) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if tell.send(line).is_err() {
                return;
            }
        }
    });
    loop {
        let line = said.recv_timeout(Duration::from_secs(90)).expect("the app says Ready.");
        if line.contains("Ready.") {
            break;
        }
    }
    App { running, port, tools, windows, _scratch: scratch }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_provider_cli_reports_its_installed_and_latest_version() {
    let app = app(default_setup()).await;
    let rows = app.updates(true).await;
    let providers: Vec<&str> = rows.iter().filter_map(|row| row["provider"].as_str()).collect();
    assert!(providers.contains(&"claude") && providers.contains(&"codex"), "both provider CLIs are listed: {providers:?}");

    let claude = rows.iter().find(|row| row["provider"] == "claude").unwrap();
    assert_eq!(claude["name"], "Claude Code");
    assert_eq!(claude["tool"], "claude");
    assert_eq!(claude["found"], true);
    assert_eq!(claude["installed"], "1.0.0", "the version is read from `claude --version`: {claude}");
    assert_eq!(claude["latest"], "1.1.0", "the latest release comes from the registry: {claude}");
    assert_eq!(claude["updateAvailable"], true);
    assert_eq!(claude["run"]["phase"], "idle");

    let codex = rows.iter().find(|row| row["provider"] == "codex").unwrap();
    assert_eq!(codex["name"], "Codex CLI");
    assert_eq!(codex["installed"], "0.5.0", "the version is read from `codex --version`: {codex}");
    assert_eq!(codex["latest"], "0.5.0");
    assert_eq!(codex["updateAvailable"], false, "an installed latest release is up to date: {codex}");
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_follows_the_update_channel_the_user_chose() {
    let mut setup = default_setup();
    setup.claude.installed = "1.0.5";
    setup.claude_settings = Some(json!({"autoUpdatesChannel": "stable"}));
    let app = app(setup).await;
    let claude = app.one("claude", true).await;
    assert_eq!(claude["latest"], "1.0.5", "on the stable channel the stable release is the latest: {claude}");
    assert_eq!(claude["updateAvailable"], false, "{claude}");
}

#[tokio::test(flavor = "multi_thread")]
async fn updating_runs_the_providers_own_update_and_reads_the_new_version() {
    let mut setup = default_setup();
    setup.claude.delay = "1";
    let app = app(setup).await;
    assert_eq!(app.one("claude", true).await["updateAvailable"], true);

    let started = app.start("claude").await;
    assert_eq!(started.status(), 202, "an update is started in the background");
    let running = app.one("claude", false).await;
    assert_eq!(running["run"]["phase"], "running", "the run is visible while it works: {running}");

    let done = app.finished("claude").await;
    assert_eq!(done["run"]["phase"], "done", "{done}");
    assert_eq!(done["run"]["version"], "1.1.0", "the run reports the version now installed: {done}");
    assert_eq!(done["installed"], "1.1.0", "{done}");
    assert_eq!(done["updateAvailable"], false, "{done}");
    assert_eq!(app.installed("claude"), "1.1.0", "the CLI's own `update` command did the work");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_update_reports_what_the_cli_said() {
    let mut setup = default_setup();
    setup.codex.next = "0.6.0";
    setup.codex_tags = json!({"latest": "0.6.0"});
    setup.codex.failure = Some("EACCES: permission denied, open '/usr/lib/node_modules/@openai/codex'");
    let app = app(setup).await;
    assert_eq!(app.one("codex", true).await["updateAvailable"], true);

    assert_eq!(app.start("codex").await.status(), 202);
    let failed = app.finished("codex").await;
    assert_eq!(failed["run"]["phase"], "failed", "{failed}");
    let reason = failed["run"]["failed"].as_str().unwrap_or_default();
    assert!(reason.contains("EACCES: permission denied"), "the CLI's error line is the reason: {failed}");
    assert_eq!(failed["installed"], "0.5.0", "{failed}");
    assert_eq!(failed["updateAvailable"], true, "the update is still offered: {failed}");
    assert_eq!(app.password_windows(), "", "an install this user can change is never updated as root");
}

/// Codex CLI in a folder only root can write to, with an update waiting.
fn installed_for_everyone<'a>(password: &'a str) -> Setup<'a> {
    let mut setup = default_setup();
    setup.codex.next = "0.6.0";
    setup.codex_tags = json!({"latest": "0.6.0"});
    setup.password = Some(password);
    setup
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_that_needs_root_asks_for_the_password_and_finishes() {
    let app = app(installed_for_everyone(PASSWORD_ENTERED)).await;
    assert_eq!(app.one("codex", true).await["updateAvailable"], true);

    assert_eq!(app.start("codex").await.status(), 202);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let row = app.one("codex", false).await;
        if row["run"]["waitingForPassword"] == true {
            assert_eq!(row["run"]["phase"], "running", "{row}");
            break;
        }
        assert!(row["run"]["phase"] == "running" && Instant::now() < deadline, "the run never said it waits for the password: {row}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let done = app.finished("codex").await;
    assert_eq!(done["run"]["phase"], "done", "{done}");
    assert_eq!(done["run"]["waitingForPassword"], false, "{done}");
    assert_eq!(done["installed"], "0.6.0", "{done}");
    assert_eq!(app.installed("codex"), "0.6.0");
    let asked = app.password_windows();
    assert_eq!(asked.lines().count(), 1, "the password is asked for once: {asked}");
    assert!(asked.trim_end().ends_with("tools/codex update"), "root runs the CLI's own update and nothing else: {asked}");
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_the_password_window_leaves_the_cli_as_it_was() {
    let app = app(installed_for_everyone(PASSWORD_CANCELED)).await;
    assert_eq!(app.start("codex").await.status(), 202);
    let row = app.finished("codex").await;
    assert_eq!(row["run"]["phase"], "failed", "{row}");
    assert_eq!(row["run"]["failed"], "Authentication canceled", "{row}");
    assert_eq!(row["run"]["waitingForPassword"], false, "{row}");
    assert_eq!(app.installed("codex"), "0.5.0");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_that_leaves_the_old_version_is_a_failure() {
    let mut setup = default_setup();
    setup.claude.next = "1.0.0";
    let app = app(setup).await;
    assert_eq!(app.start("claude").await.status(), 202);
    let row = app.finished("claude").await;
    assert_eq!(row["run"]["phase"], "failed", "exit 0 with the old version still installed is not done: {row}");
    assert!(row["run"]["failed"].as_str().unwrap_or_default().contains("1.0.0"), "the reason names the version still installed: {row}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_update_while_one_runs_is_refused() {
    let mut setup = default_setup();
    setup.claude.delay = "3";
    let app = app(setup).await;
    assert_eq!(app.start("claude").await.status(), 202);
    assert_eq!(app.start("claude").await.status(), 409, "one update of a CLI runs at a time");
    app.finished("claude").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_provider_is_not_found() {
    let app = app(default_setup()).await;
    assert_eq!(app.start("nonesuch").await.status(), 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_cli_has_no_update_and_cannot_be_updated() {
    let app = app(default_setup()).await;
    std::fs::remove_file(app.tools.join("codex")).unwrap();
    let codex = app.one("codex", true).await;
    assert_eq!(codex["found"], false, "{codex}");
    assert_eq!(codex["installed"], Value::Null, "{codex}");
    assert_eq!(codex["updateAvailable"], false, "{codex}");
    assert_eq!(app.start("codex").await.status(), 409, "a CLI that is not installed is not updated");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unreachable_registry_still_reports_the_installed_version() {
    let dead = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut setup = default_setup();
    setup.registry = Some(format!("http://127.0.0.1:{dead}"));
    let app = app(setup).await;
    let claude = app.one("claude", true).await;
    assert_eq!(claude["installed"], "1.0.0", "{claude}");
    assert_eq!(claude["latest"], Value::Null, "{claude}");
    assert_eq!(claude["updateAvailable"], false, "{claude}");
    assert!(claude["error"].as_str().is_some_and(|e| !e.is_empty()), "the failed check says why: {claude}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skipped_version_is_kept_and_can_be_cleared() {
    let app = app(default_setup()).await;
    let client = reqwest::Client::new();
    let skip = |version: Value| client.put(app.url("/api/providers/claude/update/skip")).json(&json!({"version": version})).send();

    assert_eq!(skip(json!("1.1.0")).await.unwrap().status(), 200);
    let claude = app.one("claude", false).await;
    assert_eq!(claude["skippedVersion"], "1.1.0", "{claude}");
    assert_eq!(claude["updateAvailable"], true, "skipping hides the notice, not the update: {claude}");
    assert_eq!(app.one("codex", false).await["skippedVersion"], Value::Null, "a skip belongs to one provider");

    assert_eq!(skip(Value::Null).await.unwrap().status(), 200);
    assert_eq!(app.one("claude", false).await["skippedVersion"], Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_provider_that_comes_with_atelier_has_no_update_to_start_or_skip() {
    let app = app(default_setup()).await;
    let skip = reqwest::Client::new().put(app.url("/api/providers/local/update/skip")).json(&json!({"version": "1.1.0"})).send();
    for answer in [app.start("local").await, skip.await.unwrap()] {
        assert_eq!(answer.status(), 422);
        assert!(answer.text().await.unwrap().contains("comes with Atelier"));
    }
}
