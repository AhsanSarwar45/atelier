//! The real app with DeepSeek's official program, for the `deepseek_*` tests.
//!
//! The program is the real one, in the version Atelier names, so an answer it
//! gives differently in a new version fails a test here and not a chat.
//! Local test doubles replace DeepSeek's servers and Chrome DevTools MCP.
//! No account is needed. Only the program is kept between runs, in
//! `~/.cache/atelier/deepseek-harness`.
use crate::agy_app::{app_at, eventually, App, Chat};
use crate::deepseek_service::{Download, Service, FIRST};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::ops::Deref;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use tokio::sync::{OnceCell, Semaphore, SemaphorePermit};

pub(crate) const PROVIDER: &str = "deepseek";

/// The program needs half a gigabyte, so few tests run it at once.
static ROOM: Semaphore = Semaphore::const_new(4);
static PROGRAM: OnceCell<Option<Program>> = OnceCell::const_new();

pub(crate) struct Program {
    /// The row of this computer in Atelier's list of downloads.
    pub(crate) row: Value,
    /// The package as DeepSeek publishes it, and the program from it.
    pub(crate) package: PathBuf,
    pub(crate) file: PathBuf,
}

pub(crate) struct DeepSeek {
    // The app ends first.
    app: App,
    pub(crate) service: Arc<Service>,
    _room: SemaphorePermit<'static>,
}

impl Deref for DeepSeek {
    type Target = App;
    fn deref(&self) -> &App {
        &self.app
    }
}

/// An app whose computer is signed in to DeepSeek with the key `FIRST`.
pub(crate) async fn app() -> DeepSeek {
    app_with(|_| {}).await
}

/// The same, after `prepare` changed the folder everything lives in.
pub(crate) async fn app_with(prepare: impl FnOnce(&Path)) -> DeepSeek {
    app_and(|root, _| prepare(root)).await
}

/// The same, after `prepare` changed how the app starts too.
pub(crate) async fn app_and(prepare: impl FnOnce(&Path, &mut Command)) -> DeepSeek {
    app_in(atelier(), |root, program| {
        sign_in(root);
        prepare(root, program);
    }).await
}

/// An app whose computer never used DeepSeek.
pub(crate) async fn new_app() -> DeepSeek {
    app_in(atelier(), |_, _| {}).await
}

/// An app that has to download the program, from the stand-in.
pub(crate) async fn app_without_the_program(signed_in: bool, download: impl FnOnce(&Program) -> Download) -> DeepSeek {
    let app = app_in(atelier(), |root, program| {
        program.env_remove("ATELIER_ACP_DEEPSEEK_PATH");
        if signed_in {
            sign_in(root);
        }
    }).await;
    app.service.offer(download(program().await.expect("Atelier names the program it runs")));
    app
}

pub(crate) fn atelier() -> Command {
    let mut program = Command::new(env!("CARGO_BIN_EXE_atelier"));
    program.args(["run", "--no-browser"]);
    program
}

/// The app as `start` starts it.
pub(crate) async fn app_in(start: Command, prepare: impl FnOnce(&Path, &mut Command)) -> DeepSeek {
    let room = ROOM.acquire().await.unwrap();
    let harness = program().await;
    let service = Service::start();
    // The sandbox lets a command write in the folders for temporary files, so
    // what a test calls outside the project is in none of them.
    let scratch = tempfile::tempdir_in("/var/tmp").unwrap();
    let app = app_at(scratch, start, |root, program| {
        for (name, _) in std::env::vars().filter(|(name, _)| name.starts_with("DSH_") || name.starts_with("DEEPSEEK_")) {
            program.env_remove(name);
        }
        program.envs(crate::no_installed_programs()).env("ATELIER_DEEPSEEK_SERVER", &service.address);
        if let Some(harness) = harness {
            // It unpacks a hundred megabytes at its first start.
            let unpacked = harness.file.with_file_name("unpacked");
            program.env("ATELIER_ACP_DEEPSEEK_PATH", &harness.file).env("PKG_NATIVE_CACHE_PATH", unpacked);
        }
        std::fs::write(root.join("home/project/notes.txt"), "one\nmarzipan\n").unwrap();
        install_devtools(&root.join("bin/npx"));
        prepare(root, program);
    }).await.expect("the app says Ready.");
    let offered = app.command(json!({"type": "providers.list"})).await;
    assert!(
        offered["providers"].as_array().unwrap().iter().any(|provider| provider["name"] == "DeepSeek"),
        "Atelier offers no provider named DeepSeek"
    );
    DeepSeek { app, service, _room: room }
}

/// Each app has an empty npm cache. Keep the real MCP handshake without
/// downloading Chrome DevTools for every chat. Tests can override npx in prepare.
fn install_devtools(path: &Path) {
    let server = r#"#!/usr/bin/env -S python3 -I
import json, sys
if sys.argv[1:3] != ["-y", "MCP_PACKAGE"]:
    raise ValueError(sys.argv)
for line in sys.stdin:
    request = json.loads(line)
    if "id" not in request:
        continue
    reply = {"jsonrpc": "2.0", "id": request["id"]}
    method = request["method"]
    if method == "initialize":
        reply["result"] = {"protocolVersion": request["params"]["protocolVersion"],
                           "capabilities": {"tools": {}}, "serverInfo": {"name": "chrome-devtools-mcp", "version": "1"}}
    elif method == "tools/list":
        reply["result"] = {"tools": [{"name": "list_pages", "description": "List open pages",
                                      "inputSchema": {"type": "object", "properties": {}}}]}
    elif method == "ping":
        reply["result"] = {}
    else:
        reply["error"] = {"code": -32601, "message": "Method not found"}
    print(json.dumps(reply), flush=True)
"#;
    std::fs::write(path, server.replace("MCP_PACKAGE", atelier::workbench::chrome::MCP_PACKAGE)).unwrap();
    std::fs::set_permissions(path, PermissionsExt::from_mode(0o755)).unwrap();
}

/// What the program itself keeps for the computer's own account.
fn sign_in(root: &Path) {
    let file = root.join("home/.dsh/.credentials.yaml");
    crate::agy_app::write(&file, &format!("version: 1\nrefs:\n  DEEPSEEK_API_KEY: {FIRST}\n"));
    std::fs::set_permissions(file, PermissionsExt::from_mode(0o600)).unwrap();
}

/// The official program in the version Atelier names, or nothing while Atelier
/// names none. It is downloaded once.
pub(crate) async fn program() -> Option<&'static Program> {
    PROGRAM.get_or_init(async || {
        let named = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/provider_cli/deepseek/program.json");
        let rows: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(named).ok()?).unwrap();
        let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        let row = rows.into_iter().find(|row| row["platform"] == platform).unwrap_or_else(|| panic!("no program for {platform}"));
        let word = |name: &str| row[name].as_str().unwrap_or_else(|| panic!("no {name} in {row}")).to_string();
        let folder = PathBuf::from(std::env::var_os("HOME").unwrap()).join(".cache/atelier/deepseek-harness").join(word("version"));
        std::fs::create_dir_all(&folder).unwrap();
        let (package, file) = (folder.join("runtime.whl"), folder.join("deepseek-acp"));
        if !package.exists() {
            let bytes = reqwest::get(word("url")).await.unwrap().error_for_status().unwrap().bytes().await.unwrap();
            assert_eq!(format!("{:x}", Sha256::digest(&bytes)), word("sha256"), "the package is the one Atelier names");
            keep(&package, &bytes);
        }
        if !file.exists() {
            let mut held = zip::ZipArchive::new(std::fs::File::open(&package).unwrap()).unwrap();
            // The program looks for its search tool beside itself, by its own
            // name, so that one is there first.
            for (search, to) in [(true, folder.join("deepseek-acp-rg")), (false, file.clone())] {
                let name = held.file_names().find(|name| name.contains("/runtime/deepseek-harness") && name.ends_with("-rg") == search).unwrap().to_string();
                let mut bytes = Vec::new();
                held.by_name(&name).unwrap().read_to_end(&mut bytes).unwrap();
                keep(&to, &bytes);
            }
        }
        Some(Program { row, package, file })
    }).await.as_ref()
}

/// Puts the whole file there at once, as another test program may look.
fn keep(file: &Path, bytes: &[u8]) {
    let part = file.with_extension(format!("part-{}", std::process::id()));
    std::fs::write(&part, bytes).unwrap();
    std::fs::set_permissions(&part, PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::rename(part, file).unwrap();
}

fn with(mut body: Value, more: Value) -> Value {
    body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    body
}

impl DeepSeek {
    pub(crate) fn start_command(&self, more: Value) -> Value {
        self.app.start_command(with(json!({"provider": PROVIDER, "permissionMode": "workspace-write"}), more))
    }

    pub(crate) async fn chat(&self) -> Chat<'_> {
        self.chat_with(json!({})).await
    }

    pub(crate) async fn chat_with(&self, more: Value) -> Chat<'_> {
        self.app.chat_with(with(json!({"provider": PROVIDER, "permissionMode": "workspace-write"}), more)).await
    }

    /// A command about the computer's own account.
    pub(crate) async fn account(&self, kind: &str, more: Value) -> Value {
        self.app.account(kind, with(json!({"provider": PROVIDER}), more)).await
    }

    pub(crate) async fn standing(&self, account: &str) -> Value {
        self.command(json!({"type": "profiles.standing", "provider": PROVIDER})).await["standing"][account].clone()
    }

    pub(crate) async fn usage(&self, account: &str) -> Value {
        self.get(&format!("/api/workbench/usage?provider={PROVIDER}&profile={account}&breakdown=true")).await
    }

    /// What Atelier offers of this provider.
    pub(crate) async fn about(&self) -> Value {
        let offered = self.command(json!({"type": "providers.list"})).await;
        offered["providers"].as_array().unwrap().iter().find(|provider| provider["name"] == "DeepSeek").unwrap().clone()
    }

    /// The folder of the computer's own account.
    pub(crate) fn dsh(&self) -> PathBuf {
        self.root.join("home/.dsh")
    }

    pub(crate) async fn step(&self, kind: &str, account: &str, more: Value) -> Value {
        self.app.sign_in_step(kind, account, with(json!({"provider": PROVIDER}), more)).await
    }

    /// The sign-in once it is in this state.
    pub(crate) async fn step_at(&self, account: &str, state: &str) -> Value {
        let mut now = Value::Null;
        eventually(&format!("the sign-in at {state}"), async || {
            now = self.step("read", account, json!({})).await;
            assert!(state == "failed" || now["state"] != "failed", "{now}");
            now["state"] == state
        }).await;
        now
    }

    /// Starts a sign-in and chooses the way whose name holds `way`.
    pub(crate) async fn begin(&self, account: &str, way: &str) {
        self.step("start", account, json!({})).await;
        let asked = self.step_at(account, "choose").await;
        let options = asked["choice"]["options"].as_array().unwrap();
        let option = options.iter().find(|option| option["label"].as_str().unwrap().contains(way)).unwrap_or_else(|| panic!("no {way} among {asked}"));
        self.step("paste", account, json!({"code": option["answer"]})).await;
    }

    /// Starts a sign-in with a DeepSeek account and gives the page to open.
    pub(crate) async fn begin_in_browser(&self, account: &str) -> String {
        self.begin(account, "DeepSeek account").await;
        let mut page = None;
        eventually("the page to sign in", async || {
            let now = self.step("read", account, json!({})).await;
            assert_ne!(now["state"], "failed", "{now}");
            page = now["url"].as_str().map(str::to_string);
            page.is_some()
        }).await;
        page.unwrap()
    }

    pub(crate) async fn sign_in_with_key(&self, account: &str, key: &str) {
        self.begin(account, "API key").await;
        self.step_at(account, "paste-the-code").await;
        self.step("paste", account, json!({"code": key})).await;
        self.step_at(account, "signed-in").await;
    }

    /// Adds an account and signs it in with a key.
    pub(crate) async fn second_account(&self, key: &str) -> String {
        let id = self.new_account().await;
        self.sign_in_with_key(&id, key).await;
        id
    }

    pub(crate) async fn new_account(&self) -> String {
        let made = self.command(json!({"type": "profile.create", "provider": PROVIDER, "name": "Second"})).await;
        made["profile"]["id"].as_str().unwrap().to_string()
    }

    /// Every file under the app's folder that holds these words.
    pub(crate) fn files_holding(&self, words: &str) -> Vec<PathBuf> {
        let mut folders = vec![self.root.clone()];
        let mut found = Vec::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let (path, kind) = (entry.path(), entry.file_type().unwrap());
                if kind.is_dir() {
                    folders.push(path);
                } else if kind.is_file() && std::fs::read(&path).is_ok_and(|held| held.windows(words.len()).any(|part| part == words.as_bytes())) {
                    found.push(path);
                }
            }
        }
        found
    }
}

/// The conversations the program keeps for the computer's own account.
pub(crate) fn conversations(app: &DeepSeek) -> Vec<PathBuf> {
    fn under(folder: &Path) -> Vec<PathBuf> {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
        entries.flat_map(|path| if path.is_dir() { under(&path) } else { vec![path] })
            .filter(|path| path.to_string_lossy().contains(".jsonl")).collect()
    }
    under(&app.dsh().join("sessions"))
}
