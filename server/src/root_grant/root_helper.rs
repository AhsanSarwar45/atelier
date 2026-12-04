//! The root helper: a small service that runs as root and does what an
//! approved grant lists, and nothing else.
//!
//! It listens on a local socket. Anything running as the user's user can
//! reach that socket, including an agent, so the socket itself proves
//! nothing: a grant does nothing until the user's passkey signs it
//! (`passkey.rs`), and each action is checked against what was signed.
//! Adding a passkey needs a setup code that only root can ask for.

use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead as _, BufReader, Write as _},
    os::unix::{
        fs::{OpenOptionsExt as _, PermissionsExt as _},
        net::{UnixListener, UnixStream},
    },
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::{json, Value};

use super::{
    grant::{challenge, nonce, Added, Approval, Change, Grant, Items, Undo},
    passkey::{self, Assertion, Trusted},
    system::{Machine, SYSTEM_PATH},
};

/// Where a root helper set up by `atelier sudo setup` keeps things.
pub const SOCKET: &str = "/run/atelier-sudo.sock";
pub const STATE: &str = "/var/lib/atelier-sudo";

/// How long a setup code may be used for.
const CODE_LIFETIME_MS: i64 = 10 * 60 * 1000;

/// What this root helper can do, so Settings can tell an installed root helper that is
/// too old for the app. 2: approving with the password window. 3: an approval
/// returns before its snapshot is taken, and a listed grant can name commands.
pub const ROOT_HELPER_VERSION: u32 = 3;

/// How long a caller has to send its request line. A caller that connects
/// and says nothing must not keep a thread waiting on it.
const REQUEST_WAIT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug)]
pub struct Config {
    pub socket: PathBuf,
    pub state: PathBuf,
    /// The folder paths are written under: `/` for real, a scratch folder in a test.
    pub root: PathBuf,
    pub path: String,
    pub keys: PathBuf,
    pub rp_ids: Vec<String>,
    pub minute_ms: i64,
    pub enroll_code: Option<String>,
    pub owner_uid: Option<u32>,
}

impl Config {
    pub fn from_args(args: &[String]) -> Result<Config, String> {
        let mut config = Config {
            socket: PathBuf::from(SOCKET),
            state: PathBuf::from(STATE),
            root: PathBuf::from("/"),
            path: SYSTEM_PATH.to_string(),
            keys: PathBuf::new(),
            rp_ids: Vec::new(),
            minute_ms: 60_000,
            enroll_code: None,
            owner_uid: None,
        };
        let mut words = args.iter();
        while let Some(flag) = words.next() {
            let mut value = || words.next().cloned().ok_or_else(|| format!("{flag} needs a value"));
            match flag.as_str() {
                "--socket" => config.socket = value()?.into(),
                "--state" => config.state = value()?.into(),
                "--root" => config.root = value()?.into(),
                "--bin" => config.path = value()?,
                "--keys" => config.keys = value()?.into(),
                "--rp-id" => config.rp_ids.push(value()?),
                "--minute-seconds" => {
                    let seconds: i64 = value()?.parse().map_err(|_| "--minute-seconds must be an integer")?;
                    config.minute_ms = seconds * 1000;
                }
                "--enroll-code" => config.enroll_code = Some(value()?),
                "--owner-uid" => config.owner_uid = Some(value()?.parse().map_err(|_| "--owner-uid is a user id")?),
                other => return Err(format!("unknown root helper option {other}")),
            }
        }
        if config.keys.as_os_str().is_empty() {
            config.keys = config.state.join("keys.json");
        }
        if config.rp_ids.is_empty() {
            config.rp_ids.push("localhost".into());
        }
        Ok(config)
    }
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// A path the root helper will touch: absolute, with no `.` or `..` parts.
pub fn clean_path(path: &str) -> Result<&Path, String> {
    let p = Path::new(path);
    if !p.is_absolute() {
        return Err(format!("{path} is not a full path"));
    }
    if p.components().any(|c| !matches!(c, Component::RootDir | Component::Normal(_))) {
        return Err(format!("{path} has . or .. in it"));
    }
    Ok(p)
}

struct State {
    config: Config,
    machine: Machine,
    grants: BTreeMap<String, Grant>,
    code: Option<(String, i64)>,
}

type Shared = Arc<Mutex<State>>;

/// The state, even if a thread panicked while holding it: one failed request
/// must not stop the root helper answering every later one.
fn lock(shared: &Shared) -> MutexGuard<'_, State> {
    shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl State {
    fn save(&self) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&self.grants).map_err(|e| e.to_string())?;
        write_private(&self.config.state.join("grants.json"), text.as_bytes())
    }

    fn audit(&self, grant: &str, op: &str, detail: Value, allowed: bool, error: Option<&str>) {
        let line = json!({ "at": now(), "grant": grant, "op": op, "detail": detail, "allowed": allowed, "error": error });
        let path = self.config.state.join("audit.jsonl");
        if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path) {
            let _ = writeln!(file, "{line}");
        }
    }

    fn trusted(&self) -> Vec<Trusted> {
        fs::read_to_string(&self.config.keys)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn grant(&mut self, id: &str) -> Result<&mut Grant, String> {
        self.grants.get_mut(id).ok_or_else(|| format!("there is no grant {id}"))
    }

    /// Where `path` is on this machine: under the root helper's root, through no
    /// symbolic link, so a listed path cannot be made to point elsewhere.
    fn under_root(&self, path: &str) -> Result<PathBuf, String> {
        let relative = clean_path(path)?.strip_prefix("/").map_err(|e| e.to_string())?;
        let mut at = self.config.root.clone();
        for part in relative.components() {
            at.push(part);
            if fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err(format!("{} is a symlink; only regular files can be written", at.display()));
            }
        }
        Ok(at)
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temp = path.with_extension("tmp");
    fs::write(&temp, bytes).map_err(|e| format!("could not write {}: {e}", temp.display()))?;
    fs::set_permissions(&temp, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    fs::rename(&temp, path).map_err(|e| e.to_string())
}

/// Serve the socket until the process is stopped.
pub fn serve(config: Config) -> Result<(), String> {
    fs::create_dir_all(&config.state).map_err(|e| format!("could not make {}: {e}", config.state.display()))?;
    let _ = fs::set_permissions(&config.state, fs::Permissions::from_mode(0o700));
    let mut grants: BTreeMap<String, Grant> = fs::read_to_string(config.state.join("grants.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    // An approval cut short by a restart is not carried on: the snapshot it
    // was taking may be half made. The grant waits for the user again.
    let mut cut_short = false;
    for grant in grants.values_mut() {
        if let Some(approval) = grant.approval.take() {
            grant.problem = Some(format!(
                "The root helper restarted while it was taking the {}. Approve again to start over.",
                if approval.step == "snapshot" { "snapshot" } else { "approval" }
            ));
            cut_short = true;
        }
    }
    let code = config.enroll_code.clone().map(|c| (c, now() + CODE_LIFETIME_MS));
    if fs::symlink_metadata(&config.socket).is_ok() {
        fs::remove_file(&config.socket).map_err(|e| format!("could not clear {}: {e}", config.socket.display()))?;
    }
    let listener = UnixListener::bind(&config.socket).map_err(|e| format!("could not listen on {}: {e}", config.socket.display()))?;
    if let Some(uid) = config.owner_uid {
        std::os::unix::fs::chown(&config.socket, Some(uid), None).map_err(|e| e.to_string())?;
        fs::set_permissions(&config.socket, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    }
    let machine = Machine::new(&config.path);
    let shared: Shared = Arc::new(Mutex::new(State { config, machine, grants, code }));
    if cut_short {
        lock(&shared).save()?;
    }
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let shared = shared.clone();
        std::thread::spawn(move || {
            let _ = answer(&shared, stream);
        });
    }
    Ok(())
}

fn answer(shared: &Shared, stream: UnixStream) -> std::io::Result<()> {
    let peer = peer_uid(&stream);
    stream.set_read_timeout(Some(REQUEST_WAIT))?;
    stream.set_write_timeout(Some(REQUEST_WAIT))?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    let reply = match serde_json::from_str::<Value>(&line) {
        Ok(request) => match handle(shared, &request, peer) {
            Ok(mut value) => {
                value["ok"] = json!(true);
                value
            }
            Err(error) => json!({ "ok": false, "error": error }),
        },
        Err(_) => json!({ "ok": false, "error": "the request is not JSON" }),
    };
    let mut stream = stream;
    writeln!(stream, "{reply}")
}

#[cfg(target_os = "linux")]
fn peer_uid(stream: &UnixStream) -> Option<u32> {
    use std::os::unix::io::AsRawFd as _;
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let got = unsafe {
        libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, &mut cred as *mut _ as *mut libc::c_void, &mut len)
    };
    (got == 0).then_some(cred.uid)
}

#[cfg(not(target_os = "linux"))]
fn peer_uid(stream: &UnixStream) -> Option<u32> {
    use std::os::unix::io::AsRawFd as _;
    let (mut uid, mut gid) = (0, 0);
    let got = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    (got == 0).then_some(uid)
}

fn field<'a>(request: &'a Value, name: &str) -> Result<&'a str, String> {
    request[name].as_str().filter(|s| !s.is_empty()).ok_or_else(|| format!("{name} is required"))
}

fn strings(request: &Value, name: &str) -> Vec<String> {
    request[name].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn handle(shared: &Shared, request: &Value, peer: Option<u32>) -> Result<Value, String> {
    let op = field(request, "op")?;
    match op {
        "request" => request_grant(shared, request),
        "status" => {
            let state = lock(shared);
            let id = field(request, "id")?;
            let grant = state.grants.get(id).ok_or_else(|| format!("there is no grant {id}"))?;
            Ok(json!({ "grant": grant.view(now()) }))
        }
        "list" => {
            let state = lock(shared);
            let at = now();
            Ok(json!({ "grants": state.grants.values().map(|g| g.view(at)).collect::<Vec<_>>() }))
        }
        "approve" => approve(shared, request, peer),
        "deny" => finish(shared, field(request, "id")?, "deny", |g| g.state == "waiting", "denied"),
        "revoke" => finish(shared, field(request, "id")?, "revoke", |g| g.state == "approved", "revoked"),
        "narrow" => narrow(shared, request),
        "extend" => extend(shared, request),
        "package" => package(shared, request),
        "service" => service(shared, request),
        "write" => write(shared, request),
        "run" => run(shared, request),
        "undo" => undo(shared, field(request, "id")?),
        "log" => {
            let state = lock(shared);
            let id = field(request, "id")?;
            let text = fs::read_to_string(state.config.state.join("audit.jsonl")).unwrap_or_default();
            let lines: Vec<Value> = text
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .filter(|l| l["grant"] == id)
                .collect();
            Ok(json!({ "log": lines }))
        }
        "keys" => {
            let state = lock(shared);
            Ok(json!({ "count": state.trusted().len(), "rpIds": state.config.rp_ids, "helper": ROOT_HELPER_VERSION })) // the root helper's version
        }
        "enroll-code" => {
            let mut state = lock(shared);
            // Only root may hand out a code: anyone else could add their own passkey.
            let me = unsafe { libc::geteuid() };
            if peer != Some(me) {
                state.audit("", "enroll-code", json!({ "peer": peer }), false, Some("not root"));
                return Err(format!("only root can make a setup code: run `{}`", super::setup::enroll_command()));
            }
            let code = format!("{:06}", u32::from_le_bytes(uuid::Uuid::new_v4().as_bytes()[..4].try_into().unwrap()) % 1_000_000);
            state.code = Some((code.clone(), now() + CODE_LIFETIME_MS));
            state.audit("", "enroll-code", json!({}), true, None);
            Ok(json!({ "code": code, "minutes": CODE_LIFETIME_MS / 60_000 }))
        }
        "enroll" => enroll(shared, request),
        other => Err(format!("{other} is not something the root helper does")),
    }
}

fn request_grant(shared: &Shared, request: &Value) -> Result<Value, String> {
    let title = field(request, "title")?.to_string();
    let why = field(request, "why")?.to_string();
    let minutes = request["minutes"].as_u64().unwrap_or(60);
    if !(1..=24 * 60).contains(&minutes) {
        return Err("minutes must be between 1 and 1440".into());
    }
    let scope = request["scope"].as_str().unwrap_or("listed").to_string();
    if scope != "listed" && scope != "anything" {
        return Err("scope must be \"listed\" or \"anything\"".into());
    }
    let items: Items = serde_json::from_value(json!({
        "packages": if request["packages"].is_object() { request["packages"].clone() } else { json!({}) },
        "services": if request["services"].is_array() { request["services"].clone() } else { json!([]) },
        "files": if request["files"].is_array() { request["files"].clone() } else { json!([]) },
        "commands": if request["commands"].is_null() { json!([]) } else { request["commands"].clone() },
    }))
    .map_err(|e| format!("the items are not readable: {e}. Commands are a list of lists: [[\"program\", \"argument\"]]"))?;
    items.check()?;
    if scope == "listed" && items.is_empty() {
        return Err("a listed grant must include at least one package, service, file or command".into());
    }
    let mut state = lock(shared);
    let rollback = if scope == "listed" {
        "undo".to_string()
    } else {
        state.machine.snapshot_tool().unwrap_or("none").to_string()
    };
    let id = format!("g{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let mut grant = Grant {
        id: id.clone(), title, why, minutes, scope, rollback, items,
        state: "waiting".into(), challenge: String::new(), nonce: String::new(), created_at: now(),
        approved_at: None, ends_at: None, added: None, changes: Vec::new(), approval: None, problem: None,
    };
    grant.rechallenge();
    let reply = json!({ "id": id, "challenge": grant.challenge, "rollback": grant.rollback });
    state.audit(&id, "request", json!({ "title": grant.title, "scope": grant.scope }), true, None);
    state.grants.insert(id, grant);
    state.save()?;
    Ok(reply)
}

/// How the user said yes: a passkey signature, or their password, typed into
/// the system's password window, which is what made the caller root.
enum Proof {
    Passkey(Assertion),
    Root(String),
}

impl Proof {
    /// Checks the proof is for exactly this challenge.
    fn verify(&self, challenge: &str, trusted: &[passkey::Trusted], rp_ids: &[String]) -> Result<(), String> {
        match self {
            Proof::Passkey(assertion) => passkey::verify(assertion, challenge, trusted, rp_ids),
            Proof::Root(seen) if seen == challenge => Ok(()),
            Proof::Root(_) => Err("This grant changed since you viewed it. Review it again.".into()),
        }
    }
}

fn approve(shared: &Shared, request: &Value, peer: Option<u32>) -> Result<Value, String> {
    let id = field(request, "id")?;
    let proof = if request.get("assertion").is_some_and(|a| !a.is_null()) {
        Proof::Passkey(serde_json::from_value(request["assertion"].clone()).map_err(|_| "assertion is not a passkey assertion")?)
    } else {
        // Without a passkey, only root may approve: an agent running as the
        // owner has no password to type into the password window.
        if peer != Some(unsafe { libc::geteuid() }) {
            return Err(format!("approve grant {id} in its chat: an agent cannot approve its own grant"));
        }
        Proof::Root(field(request, "challenge")?.to_string())
    };
    let mut state = lock(shared);
    let trusted = state.trusted();
    let rp_ids = state.config.rp_ids.clone();
    let minute_ms = state.config.minute_ms;
    let at = now();
    let grant = state.grant(id)?.clone();
    let result = (|| {
        if grant.state == "waiting" {
            proof.verify(&grant.challenge, &trusted, &rp_ids)?;
            return Ok("grant");
        }
        if grant.running(at) {
            if let Some(added) = &grant.added {
                proof.verify(&added.challenge, &trusted, &rp_ids)?;
                return Ok("added");
            }
        }
        Err(format!("grant {id} is {} and has nothing waiting for approval", grant.standing(at)))
    })();
    let what = match result {
        Ok(what) => what,
        Err(error) => {
            state.audit(id, "approve", json!({}), false, Some(&error));
            return Err(error);
        }
    };
    if what == "grant" && grant.scope == "anything" && grant.rollback != "none" {
        return start_snapshot(shared, state, id);
    }
    let grant = state.grant(id)?;
    if what == "grant" {
        grant.problem = None;
        grant.state = "approved".into();
        grant.approved_at = Some(at);
        grant.ends_at = Some(at + grant.minutes as i64 * minute_ms);
    } else if let Some(added) = grant.added.take() {
        grant.items.merge(&added.items);
    }
    let view = grant.view(at);
    state.audit(id, "approve", json!({ "what": what }), true, None);
    state.save()?;
    Ok(json!({ "grant": view }))
}

/// A grant for any command is approved once its snapshot is taken, so a
/// failed one leaves nothing approved. A snapshot can take many minutes, so
/// it runs on its own thread: the approval returns at once, the grant says
/// it is taking the snapshot, and the root helper answers everything else
/// meanwhile. A second approval while it runs joins the first.
fn start_snapshot(shared: &Shared, mut state: MutexGuard<'_, State>, id: &str) -> Result<Value, String> {
    let at = now();
    let grant = state.grant(id)?;
    if grant.approval.is_none() {
        grant.approval = Some(Approval { step: "snapshot".into(), started_at: at });
        grant.problem = None;
        let (title, challenge, tool) = (grant.title.clone(), grant.challenge.clone(), grant.rollback.clone());
        state.audit(id, "approve", json!({ "what": "grant", "snapshot": tool }), true, None);
        state.save()?;
        let (shared, id, machine) = (shared.clone(), id.to_string(), state.machine.clone());
        std::thread::spawn(move || {
            let taken = machine.snapshot(&title);
            let mut state = lock(&shared);
            let minute_ms = state.config.minute_ms;
            let Some(grant) = state.grants.get_mut(&id) else { return };
            grant.approval = None;
            // Denied, or changed, while the snapshot was being taken: the
            // approval no longer applies.
            if grant.state != "waiting" || grant.challenge != challenge {
                return;
            }
            let done = now();
            let error = match taken {
                Ok(()) => {
                    grant.state = "approved".into();
                    grant.approved_at = Some(done);
                    // The time runs from when the grant can be used.
                    grant.ends_at = Some(done + grant.minutes as i64 * minute_ms);
                    None
                }
                Err(error) => {
                    grant.problem = Some(error.clone());
                    Some(error)
                }
            };
            state.audit(&id, "snapshot", json!({ "tool": tool }), error.is_none(), error.as_deref());
            let _ = state.save();
        });
    }
    let grant = state.grant(id)?;
    Ok(json!({ "grant": grant.view(at) }))
}

fn finish(shared: &Shared, id: &str, op: &str, may: impl Fn(&Grant) -> bool, to: &str) -> Result<Value, String> {
    let mut state = lock(shared);
    let at = now();
    let grant = state.grant(id)?;
    if !may(grant) || (op == "revoke" && !grant.running(at)) {
        let error = format!("grant {id} is {}", grant.standing(at));
        state.audit(id, op, json!({}), false, Some(&error));
        return Err(error);
    }
    grant.state = to.into();
    grant.added = None;
    grant.approval = None;
    let view = grant.view(at);
    state.audit(id, op, json!({}), true, None);
    state.save()?;
    Ok(json!({ "grant": view }))
}

fn items_of(request: &Value) -> Result<Items, String> {
    let items: Items = serde_json::from_value(json!({
        "packages": request.get("packages").filter(|v| v.is_object()).cloned().unwrap_or(json!({})),
        "services": request.get("services").filter(|v| v.is_array()).cloned().unwrap_or(json!([])),
        "files": request.get("files").filter(|v| v.is_array()).cloned().unwrap_or(json!([])),
        "commands": request.get("commands").filter(|v| !v.is_null()).cloned().unwrap_or(json!([])),
    }))
    .map_err(|e| format!("the items are not readable: {e}. Commands are a list of lists: [[\"program\", \"argument\"]]"))?;
    items.check()?;
    Ok(items)
}

/// A waiting grant made smaller before it is approved: the user unticked
/// something. It can only lose items, and it gets a new challenge.
fn narrow(shared: &Shared, request: &Value) -> Result<Value, String> {
    let id = field(request, "id")?;
    let keep = items_of(request)?;
    let mut state = lock(shared);
    let grant = state.grant(id)?;
    if grant.state != "waiting" {
        return Err(format!("grant {id} is no longer waiting"));
    }
    if grant.approval.is_some() {
        return Err(format!("grant {id} is being approved: it cannot change now"));
    }
    grant.items = grant.items.within(&keep);
    if grant.scope == "listed" && grant.items.is_empty() {
        return Err("nothing would be left to approve: deny it instead".into());
    }
    grant.rechallenge();
    let challenge = grant.challenge.clone();
    state.audit(id, "narrow", json!({}), true, None);
    state.save()?;
    Ok(json!({ "challenge": challenge }))
}

fn extend(shared: &Shared, request: &Value) -> Result<Value, String> {
    let id = field(request, "id")?;
    let more = items_of(request)?;
    if more.is_empty() {
        return Err("list at least one package, service, file or command to add".into());
    }
    let mut state = lock(shared);
    let at = now();
    let grant = state.grant(id)?;
    let reply = if grant.state == "waiting" && grant.approval.is_some() {
        return Err(format!("grant {id} is being approved: wait for it, then ask for more with atelier sudo extend"));
    } else if grant.state == "waiting" {
        grant.items.merge(&more);
        grant.rechallenge();
        json!({ "id": id, "challenge": grant.challenge })
    } else if grant.running(at) {
        let mut items = grant.added.take().map(|a| a.items).unwrap_or_default();
        items.merge(&more);
        let nonce = nonce();
        let challenge = challenge("extend", id, &nonce, &grant.scope, grant.minutes, &items);
        grant.added = Some(Added { items, challenge: challenge.clone(), nonce });
        json!({ "id": id, "challenge": challenge })
    } else {
        return Err(format!("grant {id} is {}: ask for a new one", grant.standing(at)));
    };
    state.audit(id, "extend", json!({}), true, None);
    state.save()?;
    Ok(reply)
}

/// The grant `id` if it is running and allows `check`; refused, and logged
/// as refused, if not.
fn allowed(state: &mut State, id: &str, op: &str, detail: &Value, check: impl Fn(&Grant) -> bool) -> Result<Grant, String> {
    let at = now();
    let error = match state.grants.get(id) {
        None => format!("there is no grant {id}"),
        Some(grant) if !grant.running(at) => format!("grant {id} is {}", grant.standing(at)),
        Some(grant) if !check(grant) => format!("grant {id} does not allow this: ask for it with atelier sudo extend"),
        Some(grant) => return Ok(grant.clone()),
    };
    state.audit(id, op, detail.clone(), false, Some(&error));
    Err(error)
}

fn record(shared: &Shared, id: &str, op: &str, detail: Value, changes: Vec<Change>, ran: Result<super::system::Ran, String>) -> Result<Value, String> {
    let mut state = lock(shared);
    match ran {
        Ok(ran) if ran.ok => {
            if let Some(grant) = state.grants.get_mut(id) {
                grant.changes.extend(changes);
            }
            state.audit(id, op, detail, true, None);
            state.save()?;
            Ok(json!({ "output": ran.out }))
        }
        Ok(ran) => {
            // A command that failed may still have changed something, so its undo is kept.
            if let Some(grant) = state.grants.get_mut(id) {
                grant.changes.extend(changes);
            }
            state.audit(id, op, detail, true, Some("the command failed"));
            state.save()?;
            Err(format!("the command failed:\n{}", ran.out))
        }
        Err(error) => {
            state.audit(id, op, detail, true, Some(&error));
            Err(error)
        }
    }
}

fn package(shared: &Shared, request: &Value) -> Result<Value, String> {
    let id = field(request, "id")?;
    let verb = field(request, "verb")?.to_string();
    let names = strings(request, "names");
    let detail = json!({ "verb": verb, "names": names });
    let (machine, manager) = {
        let mut state = lock(shared);
        if names.is_empty() {
            return Err("name at least one package".into());
        }
        allowed(&mut state, id, "package", &detail, |g| {
            g.scope == "anything" || names.iter().all(|n| g.items.allows_package(&verb, n))
        })?;
        let manager = state.machine.packages().ok_or("no package manager this root helper knows is installed")?;
        (state.machine.clone(), manager)
    };
    let mut changes = Vec::new();
    for name in &names {
        let was = machine.installed(manager, name)?;
        let undo = match (verb.as_str(), was) {
            ("install", false) => Some(Undo::Package { verb: "remove".into(), name: name.clone() }),
            ("remove", true) => Some(Undo::Package { verb: "install".into(), name: name.clone() }),
            _ => None,
        };
        changes.push(Change { kind: "package".into(), action: verb.clone(), target: name.clone(), at: now(), undo });
    }
    let ran = machine.package(manager, &verb, &names);
    record(shared, id, "package", detail, changes, ran)
}

fn service(shared: &Shared, request: &Value) -> Result<Value, String> {
    let id = field(request, "id")?;
    let action = field(request, "action")?.to_string();
    let name = field(request, "name")?.to_string();
    let detail = json!({ "action": action, "name": name });
    let machine = {
        let mut state = lock(shared);
        if !super::grant::SERVICE_ACTIONS.contains(&action.as_str()) || !super::system::plain_name(&name) {
            state.audit(id, "service", detail.clone(), false, Some("not a service action"));
            return Err(format!("{action} {name} is not a service action"));
        }
        allowed(&mut state, id, "service", &detail, |g| g.scope == "anything" || g.items.allows_service(&action, &name))?;
        state.machine.clone()
    };
    let before = machine.service_state(&action, &name)?;
    let undo = match (action.as_str(), before) {
        ("enable", Some(false)) => Some("disable"),
        ("disable", Some(true)) => Some("enable"),
        ("start", Some(false)) => Some("stop"),
        ("stop", Some(true)) => Some("start"),
        _ => None,
    }
    .map(|back| Undo::Service { action: back.into(), name: name.clone() });
    let changes = vec![Change { kind: "service".into(), action: action.clone(), target: name.clone(), at: now(), undo }];
    let ran = machine.service(&action, &name);
    record(shared, id, "service", detail, changes, ran)
}

fn write(shared: &Shared, request: &Value) -> Result<Value, String> {
    let id = field(request, "id")?;
    let path = field(request, "path")?.to_string();
    let content = request["content"].as_str().unwrap_or("").to_string();
    let detail = json!({ "path": path, "bytes": content.len() });
    let mut state = lock(shared);
    let grant = allowed(&mut state, id, "write", &detail, |g| g.scope == "anything" || g.items.allows_file(&path))?;
    let target = match state.under_root(&path) {
        Ok(target) => target,
        Err(error) => {
            state.audit(id, "write", detail, false, Some(&error));
            return Err(error);
        }
    };
    // The file as it was before this grant first wrote it is what undo puts back.
    let first = !grant.changes.iter().any(|c| c.kind == "file" && c.target == path);
    let undo = if !first {
        None
    } else if target.exists() {
        let copies = state.config.state.join("copies").join(id);
        fs::create_dir_all(&copies).map_err(|e| e.to_string())?;
        let copy = copies.join(format!("{}", grant.changes.len()));
        fs::copy(&target, &copy).map_err(|e| format!("could not keep a copy of {path}: {e}"))?;
        let mode = fs::metadata(&target).map(|m| m.permissions().mode() & 0o7777).unwrap_or(0o644);
        Some(Undo::Restore { path: path.clone(), copy: copy.display().to_string(), mode })
    } else {
        Some(Undo::Delete { path: path.clone() })
    };
    let mode = fs::metadata(&target).map(|m| m.permissions().mode() & 0o7777).unwrap_or(0o644);
    let result = (|| {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let temp = target.with_file_name(format!(".{}.atelier-new", target.file_name().and_then(|n| n.to_str()).unwrap_or("file")));
        fs::write(&temp, content.as_bytes()).map_err(|e| e.to_string())?;
        fs::set_permissions(&temp, fs::Permissions::from_mode(mode)).map_err(|e| e.to_string())?;
        fs::rename(&temp, &target).map_err(|e| e.to_string())
    })();
    match result {
        Ok(()) => {
            if let Some(grant) = state.grants.get_mut(id) {
                grant.changes.push(Change { kind: "file".into(), action: "write".into(), target: path, at: now(), undo });
            }
            state.audit(id, "write", detail, true, None);
            state.save()?;
            Ok(json!({ "output": "" }))
        }
        Err(error) => {
            state.audit(id, "write", detail, true, Some(&error));
            Err(format!("could not write {path}: {error}"))
        }
    }
}

fn run(shared: &Shared, request: &Value) -> Result<Value, String> {
    let id = field(request, "id")?;
    let command = strings(request, "command");
    let detail = json!({ "command": command });
    let machine = {
        let mut state = lock(shared);
        allowed(&mut state, id, "run", &detail, |g| g.scope == "anything" || g.items.allows_command(&command))?;
        state.machine.clone()
    };
    let (program, args) = command.split_first().ok_or("name a command to run")?;
    let changes = vec![Change { kind: "command".into(), action: "run".into(), target: command.join(" "), at: now(), undo: None }];
    let ran = machine.run(program, args);
    record(shared, id, "run", detail, changes, ran)
}

/// Put back every change the grant made, newest first, and end it.
fn undo(shared: &Shared, id: &str) -> Result<Value, String> {
    let (machine, changes, root) = {
        let mut state = lock(shared);
        let grant = state.grant(id)?;
        if grant.state == "waiting" || grant.state == "denied" {
            return Err(format!("grant {id} changed nothing"));
        }
        let changes = grant.changes.clone();
        (state.machine.clone(), changes, state.config.root.clone())
    };
    let mut failed = Vec::new();
    for change in changes.iter().rev() {
        let Some(step) = &change.undo else { continue };
        let result = match step {
            Undo::Package { verb, name } => match machine.packages() {
                Some(manager) => machine.package(manager, verb, std::slice::from_ref(name)).and_then(|r| if r.ok { Ok(()) } else { Err(r.out) }),
                None => Err("no package manager".into()),
            },
            Undo::Service { action, name } => machine.service(action, name).and_then(|r| if r.ok { Ok(()) } else { Err(r.out) }),
            Undo::Restore { path, copy, mode } => clean_path(path).map(|p| root.join(p.strip_prefix("/").unwrap())).and_then(|target| {
                fs::copy(copy, &target).map_err(|e| e.to_string())?;
                fs::set_permissions(&target, fs::Permissions::from_mode(*mode)).map_err(|e| e.to_string())
            }),
            Undo::Delete { path } => clean_path(path)
                .map(|p| root.join(p.strip_prefix("/").unwrap()))
                .and_then(|target| fs::remove_file(target).map_err(|e| e.to_string())),
        };
        if let Err(error) = result {
            failed.push(format!("{} {}: {}", change.action, change.target, error.trim()));
        }
    }
    let mut state = lock(shared);
    let at = now();
    let grant = state.grant(id)?;
    grant.state = "undone".into();
    grant.added = None;
    for change in &mut grant.changes {
        change.undo = None;
    }
    let view = grant.view(at);
    let error = (!failed.is_empty()).then(|| failed.join("; "));
    state.audit(id, "undo", json!({ "changes": changes.len() }), true, error.as_deref());
    state.save()?;
    match error {
        None => Ok(json!({ "grant": view })),
        Some(error) => Err(format!("some changes could not be restored: {error}")),
    }
}

fn enroll(shared: &Shared, request: &Value) -> Result<Value, String> {
    let code = field(request, "code")?;
    let credential_id = field(request, "credentialId")?.to_string();
    let public_key = passkey::normalise_key(field(request, "publicKey")?)?;
    let mut state = lock(shared);
    let valid = state.code.as_ref().is_some_and(|(c, until)| c == code && now() < *until);
    if !valid {
        state.audit("", "enroll", json!({}), false, Some("wrong or expired code"));
        return Err("that setup code is wrong or has expired: run `sudo atelier sudo enroll-code` for a new one".into());
    }
    state.code = None;
    let mut keys = state.trusted();
    keys.retain(|k| k.credential_id != credential_id);
    keys.push(Trusted { credential_id, public_key });
    let text = serde_json::to_string_pretty(&keys).map_err(|e| e.to_string())?;
    write_private(&state.config.keys, text.as_bytes())?;
    state.audit("", "enroll", json!({ "count": keys.len() }), true, None);
    Ok(json!({ "count": keys.len() }))
}
