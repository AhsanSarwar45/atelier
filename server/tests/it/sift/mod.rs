//! Sift, tested from outside: the real program on folders of the test's own,
//! with `fixtures/sift/world.py` as YouTube, Bilibili, RuTube, the download
//! server, the AI and the speech program.
//!
//! What the server offers these tests:
//! - `ATELIER_SIFT_TEST_SERVER`: every request Sift sends goes to
//!   `$ATELIER_SIFT_TEST_SERVER/HOST/PATH`, and its download list is
//!   `/downloads.json` there.
//! - `ATELIER_SIFT_CLOCK`: a file with `OFFSET RATE SINCE`. Sift's time is
//!   `SINCE + (now - SINCE) * RATE + OFFSET`, also for its waits.
//! - `ATELIER_SIFT_TEST_AI_SECONDS`: the time limit of one AI run.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use std::sync::{Arc, Mutex, Weak};

mod accounts;
mod bilibili;
mod chats;
mod import;
mod notifications;
mod pages;
mod player;
mod queue;
mod rutube;
mod scoring;
mod speech;
mod switch;
mod translation;
mod youtube;

/// What every test of an installed Sift says until there is one.
const MISSING: &str = "Sift is not in this build";

/// How long a test waits for what must happen before it says that it did not.
/// Long enough for a busy computer; no test measures time with it.
const HUNG: Duration = Duration::from_secs(90);

/// Waits until the processors are mostly idle, so that a measured time is not
/// that of the tests running beside it. Measures anyway after three minutes.
async fn quiet() {
    let ticks = || {
        let stat = std::fs::read_to_string("/proc/stat").ok()?;
        let ticks: Vec<u64> = stat.lines().next()?.split_whitespace().skip(1).take(8).filter_map(|part| part.parse().ok()).collect();
        Some((ticks.iter().sum::<u64>(), ticks.get(3)? + ticks.get(4)?))
    };
    let begun = Instant::now();
    while let Some((all, idle)) = ticks().filter(|_| begun.elapsed() < Duration::from_secs(180)) {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if ticks().is_some_and(|now| (now.1 - idle) * 4 >= (now.0 - all) * 3) {
            return;
        }
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sift")
}

/// Sift's clock runs `rate` times as fast, so its waits take that much less.
fn write_clock(file: &Path, offset: f64, rate: f64) {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
    std::fs::write(file, format!("{offset} {rate} {since}")).unwrap();
}

/// A port below those the system gives out, so that no test running beside
/// this one takes it before the program listens there.
fn free_port() -> u16 {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    loop {
        let step = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let port = 20_000 + ((std::process::id() * 31 + step) % 12_000) as u16;
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

/// The first line of a program's output that contains `what`.
fn wait_for_line(child: &mut Child, what: &str) {
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let (what, (tell, said)) = (what.to_string(), std::sync::mpsc::channel());
    std::thread::spawn(move || {
        let mut line = String::new();
        while out.read_line(&mut line).is_ok_and(|read| read > 0) {
            if line.contains(&what) {
                let _ = tell.send(());
            }
            line.clear();
        }
    });
    said.recv_timeout(Duration::from_secs(90)).expect("the program starts");
}

/// Only the encoded input files are shared. Dropping the last test removes
/// the cache, and every app keeps its own clock, requests and downloads.
fn encoded_media() -> Arc<tempfile::TempDir> {
    static CACHE: Mutex<Weak<tempfile::TempDir>> = Mutex::new(Weak::new());
    let mut cache = CACHE.lock().unwrap();
    if let Some(directory) = cache.upgrade() {
        return directory;
    }
    let directory = Arc::new(tempfile::tempdir().unwrap());
    *cache = Arc::downgrade(&directory);
    directory
}

pub struct Sift {
    _media: Arc<tempfile::TempDir>,
    app: Option<Child>,
    client: reqwest::Client,
    world: Child,
    port: u16,
    world_port: u16,
    extra: Vec<(String, String)>,
    scratch: tempfile::TempDir,
}

impl Drop for Sift {
    fn drop(&mut self) {
        self.stop();
        let _ = self.world.kill();
        let _ = self.world.wait();
    }
}

/// Atelier with its fake outside world. Sift is as a new install has it.
pub async fn atelier(state: Value) -> Sift {
    atelier_with(state, &[]).await
}

pub async fn atelier_with(state: Value, extra: &[(&str, &str)]) -> Sift {
    start_app(state, extra, false).await
}

async fn start_app(state: Value, extra: &[(&str, &str)], seed_databases: bool) -> Sift {
    let scratch = tempfile::tempdir().unwrap();
    for folder in ["data", "home/.claude", "home/.codex", "xdg", "media"] {
        std::fs::create_dir_all(scratch.path().join(folder)).unwrap();
    }
    if seed_databases {
        crate::database_fixture::seed(&scratch.path().join("data"));
    }
    write_clock(&scratch.path().join("clock"), 0.0, 20.0);
    std::fs::write(scratch.path().join("home/.claude/.credentials.json"),
        json!({"claudeAiOauth": {"accessToken": "stub", "refreshToken": "stub", "expiresAt": 4102444800000_i64, "scopes": ["user:profile"], "subscriptionType": "max"}}).to_string()).unwrap();
    let media = encoded_media();
    let world_port = free_port();
    let mut world = Command::new("python3")
        .arg("-I").arg(fixtures().join("world.py")).arg(world_port.to_string()).arg(scratch.path().join("media"))
        .arg(media.path())
        .stdout(Stdio::piped()).spawn().unwrap();
    wait_for_line(&mut world, "ready");
    let extra = extra.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
    let mut sift = Sift {
        _media: media, app: None, client: reqwest::Client::new(), world, port: free_port(), world_port, extra, scratch,
    };
    sift.world(state).await;
    sift.start();
    sift
}

/// Sift enabled, with everything downloaded and a scoring AI chosen.
pub async fn sift(state: Value) -> Sift {
    sift_with(state, &[]).await
}

pub async fn sift_with(state: Value, extra: &[(&str, &str)]) -> Sift {
    let sift = start_app(state, extra, true).await;
    sift.enable().await;
    sift.until("status", "Sift is ready", |now| now["install"]["state"] == "ready").await;
    sift
}

impl Sift {
    pub fn folder(&self, name: &str) -> PathBuf {
        self.scratch.path().join(name)
    }

    fn start(&mut self) {
        let mut program = Command::new(env!("CARGO_BIN_EXE_atelier"));
        for (name, _) in std::env::vars() {
            if name.starts_with("ATELIER_") || name.starts_with("BEADS_WEB_") {
                program.env_remove(name);
            }
        }
        let agent = fixtures().join("agent");
        let mut app = program
            .args(["run", "--no-browser"])
            .envs(crate::no_installed_programs())
            .env("ATELIER_DATA_DIR", self.folder("data")).env("XDG_DATA_HOME", self.folder("xdg")).env("HOME", self.folder("home"))
            .env("CLAUDE_CONFIG_DIR", self.folder("home/.claude")).env("CODEX_HOME", self.folder("home/.codex"))
            .env("CLAUDE_PATH", agent.join("claude")).env("CODEX_PATH", agent.join("codex"))
            .env("ATELIER_ACP_CLAUDE_PATH", agent.join("claude-acp"))
            .env("ATELIER_CLAUDE_API_URL", format!("http://127.0.0.1:{}/api.anthropic.com", self.world_port))
            .env("BEADS_WEB_HOST", "127.0.0.1").env("BEADS_WEB_PORT", self.port.to_string()).env("ATELIER_PORT", self.port.to_string())
            .env("ATELIER_SIFT_CLOCK", self.folder("clock"))
            .env("ATELIER_SIFT_TEST_SERVER", format!("http://127.0.0.1:{}", self.world_port))
            .envs(self.extra.iter().map(|(name, value)| (name, value)))
            .stdout(Stdio::piped()).stderr(Stdio::null())
            .spawn().unwrap();
        wait_for_line(&mut app, "Ready.");
        self.app = Some(app);
    }

    pub fn stop(&mut self) {
        if let Some(mut app) = self.app.take() {
            let _ = app.kill();
            let _ = app.wait();
        }
    }

    pub fn restart(&mut self) {
        self.stop();
        self.client = reqwest::Client::new();
        self.start();
    }

    pub fn pid(&self) -> u32 {
        self.app.as_ref().unwrap().id()
    }

    /// Changes what the outside world answers.
    pub async fn world(&self, state: Value) {
        let url = format!("http://127.0.0.1:{}/_state", self.world_port);
        self.client.post(url).json(&state).send().await.unwrap();
    }

    /// Every request the outside world received whose fields match `like`.
    pub async fn asked(&self, like: Value) -> Vec<Value> {
        let log: Vec<Value> = self.client.get(format!("http://127.0.0.1:{}/_log", self.world_port)).send().await.unwrap().json().await.unwrap();
        log.into_iter().filter(|one| like.as_object().unwrap().iter().all(|(name, value)| &one[name] == value)).collect()
    }

    /// Moves Sift's clock forward by `seconds`; it then runs `rate` times as fast.
    pub fn later(&self, seconds: f64, rate: f64) {
        let text = std::fs::read_to_string(self.folder("clock")).unwrap();
        let old: Vec<f64> = text.split_whitespace().map(|part| part.parse().unwrap()).collect();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
        let ahead = old[2] + (now - old[2]) * old[1] + old[0] - now;
        write_clock(&self.folder("clock"), ahead + seconds, rate);
    }

    /// Moves the clock to the next hourly search. The hour begins when the last
    /// search of a topic has ended, so this waits for that on every site.
    pub async fn an_hour_later(&self) {
        let begun = Instant::now();
        loop {
            let db = rusqlite::Connection::open_with_flags(self.folder("data/sift/sift.db"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
            let left: i64 = db.query_row("SELECT 3 * (SELECT count(*) FROM topic) - (SELECT count(*) FROM searched WHERE at > 0)", [], |row| row.get(0)).unwrap();
            if left == 0 {
                break;
            }
            assert!(begun.elapsed() < HUNG, "{left} first searches have not ended");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.later(3700.0, 20.0);
    }

    /// An answer as it comes, with the status.
    pub async fn ask(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let path = if path.starts_with("/api") { path.to_string() } else { format!("/api/sift/{path}") };
        let mut request = self.client
            .request(method.parse().unwrap(), format!("http://127.0.0.1:{}{path}", self.port))
            .timeout(Duration::from_secs(100));
        if !body.is_null() {
            request = request.json(&body);
        }
        let answer = request.send().await.unwrap();
        let (status, text) = (answer.status().as_u16(), answer.text().await.unwrap());
        (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }

    async fn good(&self, method: &str, path: &str, body: Value) -> Value {
        let (status, answer) = self.ask(method, path, body).await;
        assert!((200..300).contains(&status), "{method} {path}: {status} {answer}");
        answer
    }

    pub async fn get(&self, path: &str) -> Value {
        self.good("GET", path, Value::Null).await
    }

    /// The chat as a window that opens it now draws it.
    pub async fn drawn(&self, chat: &str) -> Value {
        let address = format!("http://127.0.0.1:{}/api/workbench/events?session={chat}", self.port);
        let mut events = self.client.get(address).send().await.unwrap();
        let mut told = String::new();
        while !told.contains("\n\n") {
            told += &String::from_utf8(events.chunk().await.unwrap().expect("the chat").to_vec()).unwrap();
        }
        serde_json::from_str(told.lines().find_map(|line| line.strip_prefix("data: ")).unwrap()).unwrap()
    }

    pub async fn post(&self, path: &str, body: Value) -> Value {
        self.good("POST", path, body).await
    }

    pub async fn put(&self, path: &str, body: Value) -> Value {
        self.good("PUT", path, body).await
    }

    pub async fn patch(&self, path: &str, body: Value) -> Value {
        self.good("PATCH", path, body).await
    }

    /// The switch and what it says; panics while there is no Sift.
    pub async fn switch(&self) -> Value {
        let (status, answer) = self.ask("GET", "/api/settings/sift", Value::Null).await;
        assert!(status == 200 && answer["enabled"].is_boolean(), "{MISSING}");
        answer
    }

    pub async fn enable(&self) {
        self.switch().await;
        self.put("/api/settings/sift", json!({"enabled": true})).await;
        self.put("settings", json!({"ai": {"scoring": {"provider": "claude", "model": "opus", "effort": "high"}}})).await;
    }

    pub async fn disable(&self) {
        self.put("/api/settings/sift", json!({"enabled": false})).await;
    }

    /// Reads `path` until `is` holds.
    pub async fn until(&self, path: &str, what: &str, is: impl Fn(&Value) -> bool) -> Value {
        let begun = Instant::now();
        loop {
            let (_, now) = self.ask("GET", path, Value::Null).await;
            if is(&now) {
                return now;
            }
            assert!(begun.elapsed() < HUNG, "{what}: still {}", now.to_string().chars().take(900).collect::<String>());
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Waits until the outside world has been asked `count` such requests.
    pub async fn until_asked(&self, like: Value, count: usize) -> Vec<Value> {
        let begun = Instant::now();
        loop {
            let asked = self.asked(like.clone()).await;
            if asked.len() >= count {
                return asked;
            }
            assert!(begun.elapsed() < HUNG, "asked {} of {count} times: {like}", asked.len());
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// A topic whose searches find the videos `ids`.
    pub async fn topic(&self, name: &str, ids: &[&str]) -> i64 {
        self.world(json!({"search": {name: ids, "*": ids}})).await;
        self.post("topics", json!({"name": name, "notes": ""})).await["id"].as_i64().unwrap()
    }

    pub async fn scored(&self, id: &str) -> Value {
        self.until(&format!("videos/{id}"), "the video is scored", |now| {
            // Automatic retries stay queued. A failed video needs a manual retry.
            assert!(now["status"] != "failed", "Scoring {id} failed: {}", now["error"]);
            now["status"] == "scored" && now["score"].is_number()
        }).await
    }

    /// Every process below the app, as (pid, command line).
    pub fn children(&self) -> Vec<(u32, String)> {
        let listed = Command::new("ps").args(["-eo", "pid=,ppid=,args="]).output().unwrap();
        let all: Vec<(u32, u32, String)> = String::from_utf8_lossy(&listed.stdout).lines().filter_map(|line| {
            let mut parts = line.split_whitespace();
            Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.collect::<Vec<_>>().join(" ")))
        }).collect();
        let mut found = vec![(self.pid(), String::new())];
        let mut at = 0;
        while at < found.len() {
            let parent = found[at].0;
            found.extend(all.iter().filter(|(_, of, _)| *of == parent).map(|(pid, _, args)| (*pid, args.clone())));
            at += 1;
        }
        found.split_off(1)
    }

    /// Processes anywhere that run a program from this test's own folders.
    pub fn own_processes(&self) -> Vec<String> {
        let listed = Command::new("ps").args(["-eo", "pid=,args="]).output().unwrap();
        let data = self.folder("data").display().to_string();
        String::from_utf8_lossy(&listed.stdout).lines()
            .filter(|line| line.contains(&data) && !line.contains(" run --no-browser")).map(str::to_string).collect()
    }

    /// The old app's folder, as `import.rs` and the page tests fill it.
    pub fn old_app(&self) -> OldApp {
        OldApp::new(&self.folder("xdg/sift"))
    }
}

/// The old app's database, with the tables it had on 27 December 2026.
pub struct OldApp {
    pub db: rusqlite::Connection,
}

pub const OLD_SCHEMA: &str = include_str!("../../fixtures/sift/old-app.sql");

/// The date `days` ago, as the old app writes it.
pub fn days_ago(days: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::days(days)).format("%Y-%m-%d").to_string()
}

/// An old analysis in which every level is `level` of 100.
pub fn old_analysis(level: i64, checked: bool) -> Value {
    let claim = json!({"claim": "Prices rose", "at": 1, "kind": "fact", "support": "partial", "note": "Shown"});
    let check = json!({"verdict": "confirmed", "finding": "The report says so", "links": [{"title": "Report", "url": "https://example.com/found"}]});
    let mut whole = claim.clone();
    if checked {
        whole["check"] = check;
    }
    let mut made = json!({
        "summary": "A summary.", "verdict": "Worth it.", "ai_evidence": [], "ai_use": "none", "ai_confidence": 0, "sources_note": "", "reasoning_note": "",
        "relevance": 100, "stance": "none", "stance_note": "", "presentation": "One person talks.", "title_en": "English title",
        "sections": [{"at": 0, "name": "All", "summary": "All of it", "worth": 60}], "claims": [whole], "source_list": [], "read": 100,
        "speaker": "", "checked": if checked { "2026-12-26" } else { "" }, "custom": {}, "sound": {"music": 0, "effects": 0, "clips": []},
    });
    for name in ["sources", "reasoning", "firsthand", "research", "flow", "insight", "calm", "title", "visuals"] {
        made[name] = json!(level);
    }
    made
}

impl OldApp {
    fn new(folder: &Path) -> Self {
        std::fs::create_dir_all(folder.join("cache")).unwrap();
        std::fs::write(folder.join("cache/clip.bin"), b"cached").unwrap();
        let db = rusqlite::Connection::open(folder.join("sift.db")).unwrap();
        db.execute_batch(OLD_SCHEMA).unwrap();
        db.execute("INSERT INTO topics VALUES(1,'Economy','Prices and work',1,1766000000)", []).unwrap();
        db.execute("INSERT INTO queries(topic_id,text,platform,angle,subject,runs,last_run) VALUES(1,'village shop day','youtube','field','Villages',3,1766700000)", []).unwrap();
        OldApp { db }
    }

    /// One video. `more` names columns that differ, such as `{"status": "done"}`.
    pub fn video(&self, id: &str, more: Value) -> &Self {
        let site = if id.starts_with("BV") { "bilibili" } else { "youtube" };
        let mut row = json!({
            "id": id, "platform": site, "url": format!("https://example.test/{id}"), "topic_id": 1, "title": format!("Video {id}"), "channel": format!("Channel of {id}"),
            "channel_id": format!("UC{id}"), "duration": 600, "published": days_ago(5), "views": 1000, "thumb": format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"),
            "status": "queued", "found": chrono::Utc::now().timestamp() - 7200, "language": "en",
        });
        for (name, value) in more.as_object().unwrap() {
            row[name] = value.clone();
        }
        if row["analysis"].is_object() {
            row["status"] = json!("done");
            row["analysed"] = json!(chrono::Utc::now().timestamp() - 3600);
            row["transcript"] = json!("[[0,4,\"Prices rose in the spring.\"]]");
            row["creator"] = json!(format!("{}:UC{id}", if site == "youtube" { "yt" } else { "bl" }));
        }
        let row = row.as_object().unwrap();
        let names: Vec<&str> = row.keys().map(String::as_str).collect();
        let marks = vec!["?"; names.len()].join(",");
        let values: Vec<rusqlite::types::Value> = row.values().map(|value| match value {
            Value::Null => rusqlite::types::Value::Null,
            Value::Number(number) => number.as_i64().map_or_else(|| number.as_f64().unwrap().into(), Into::into),
            Value::String(text) => text.clone().into(),
            other => other.to_string().into(),
        }).collect();
        self.db.execute(&format!("INSERT INTO videos({}) VALUES({marks})", names.join(",")), rusqlite::params_from_iter(values)).unwrap();
        self
    }

    pub fn setting(&self, name: &str, value: Value) -> &Self {
        self.db.execute("INSERT INTO settings VALUES(?,?)", (name, value.to_string())).unwrap();
        self
    }
}

/// The ids on a list, in its order.
pub fn ids(list: &Value) -> Vec<&str> {
    list["items"].as_array().unwrap().iter().map(|one| one["id"].as_str().unwrap()).collect()
}
