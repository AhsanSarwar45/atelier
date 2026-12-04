//! Root access for a chat. The agent asks for a grant that lists the packages,
//! services and files it needs, the user approves it once with a passkey, and
//! a root helper does only what the grant lists, for as long as it lasts, and
//! can undo it.
//!
//! The privileged helper here is the real program, run as this user: it works on a
//! scratch root, stub package and service tools, and a key file containing a test
//! passkey. Nothing here needs root.
//!
//! The interface these tests hold:
//!
//! - `atelier sudo serve --socket S --state D --root R --bin B --keys K --rp-id ID [--minute-seconds N]` (the root helper)
//!   serves the socket. In production it is a root service with fixed paths;
//!   the flags exist so a test can point it at scratch ones.
//! - Every other `atelier sudo` command reaches the root helper at `ATELIER_SUDO_SOCKET`.
//! - `atelier sudo request --json` reads a scope on stdin and prints
//!   `{"id", "challenge", "rollback"}`.
//! - `atelier sudo approve ID` reads a WebAuthn assertion on stdin
//!   (`credentialId`, `authenticatorData`, `clientDataJSON`, `signature`, all
//!   base64url). Its client data's challenge must be the grant's challenge.
//! - `atelier sudo package install|remove|reinstall ID PKG...`,
//!   `atelier sudo service ID start|stop|restart|enable|disable NAME`,
//!   `atelier sudo write ID PATH` (content on stdin) and
//!   `atelier sudo run ID -- COMMAND...` (only for scope "anything").
//! - `atelier sudo extend ID --json` reads added items and prints a new `{"challenge"}`.
//! - `atelier sudo revoke ID`, `atelier sudo undo ID`, `atelier sudo log ID`.
//!
//! On a dnf system the root helper reads what is installed with `rpm -q`.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use p256::ecdsa::{signature::Signer as _, Signature, SigningKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write as _,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

const RP_ID: &str = "atelier.test";

fn b64(bytes: impl AsRef<[u8]>) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// A passkey: what an authenticator holds and what it signs with.
struct Passkey {
    key: SigningKey,
    credential: Vec<u8>,
    counter: AtomicU32,
}

impl Passkey {
    fn new(seed: u8) -> Self {
        Passkey {
            key: SigningKey::from_slice(&[seed; 32]).unwrap(),
            credential: vec![seed; 16],
            counter: AtomicU32::new(1),
        }
    }

    fn public(&self) -> Value {
        let point = self.key.verifying_key().to_encoded_point(false);
        json!({ "credentialId": b64(&self.credential), "publicKey": b64(point.as_bytes()) })
    }

    /// A WebAuthn assertion over `challenge`, as a browser returns it.
    fn sign(&self, challenge: &str) -> String {
        let client = json!({
            "type": "webauthn.get", "challenge": challenge,
            "origin": "https://atelier.test", "crossOrigin": false,
        }).to_string();
        let mut authenticator = Sha256::digest(RP_ID.as_bytes()).to_vec();
        authenticator.push(0x05); // user present, user verified
        authenticator.extend(self.counter.fetch_add(1, Ordering::SeqCst).to_be_bytes());
        let mut signed = authenticator.clone();
        signed.extend(Sha256::digest(client.as_bytes()));
        let signature: Signature = self.key.sign(&signed);
        json!({
            "credentialId": b64(&self.credential),
            "authenticatorData": b64(&authenticator),
            "clientDataJSON": b64(client.as_bytes()),
            "signature": b64(signature.to_der().as_bytes()),
        }).to_string()
    }
}

fn script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A root helper on a scratch machine: a root folder, stub `dnf`, `rpm` and
/// `systemctl` that log what they were asked, and one trusted passkey.
struct Rig {
    _scratch: tempfile::TempDir,
    socket: PathBuf,
    root: PathBuf,
    state: PathBuf,
    data: PathBuf,
    log: PathBuf,
    installed: PathBuf,
    enabled: PathBuf,
    bin: PathBuf,
    keys: PathBuf,
    owner: Passkey,
    root_helper: Child,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = self.root_helper.kill();
        let _ = self.root_helper.wait();
    }
}

impl Rig {
    fn new() -> Rig {
        Rig::with(&[])
    }

    /// `extra` names more stub tools to put on the root helper's path, such as a
    /// snapshot tool.
    fn with(extra: &[&str]) -> Rig {
        let logged: Vec<(&str, String)> = extra.iter().map(|tool| (*tool, String::new())).collect();
        Rig::with_scripts(&logged.iter().map(|(t, b)| (*t, b.as_str())).collect::<Vec<_>>())
    }

    /// Like `with`, but each stub tool also runs `body` after logging its
    /// call: a snapshot tool that takes its time, or one that fails.
    fn with_scripts(extra: &[(&str, &str)]) -> Rig {
        let scratch = tempfile::tempdir().unwrap();
        let at = scratch.path().to_path_buf();
        let (root, bin, state, data) = (at.join("root"), at.join("bin"), at.join("state"), at.join("data"));
        for dir in [&root, &bin, &state, &data, &root.join("etc/pipewire"), &root.join("etc/modprobe.d")] {
            fs::create_dir_all(dir).unwrap();
        }
        let (log, installed, enabled) = (at.join("calls.log"), at.join("installed"), at.join("enabled"));
        fs::write(&installed, "wireplumber\n").unwrap();
        fs::write(&enabled, "").unwrap();
        fs::write(root.join("etc/pipewire/pipewire.conf"), "old\n").unwrap();
        let (log_s, installed_s, enabled_s) = (log.display(), installed.display(), enabled.display());
        script(&bin.join("dnf"), &format!(r#"echo "dnf $*" >> "{log_s}"
verb="$1"; shift
for a in "$@"; do
  case "$a" in -*) continue;; esac
  case "$verb" in
    install|reinstall) grep -qx "$a" "{installed_s}" || echo "$a" >> "{installed_s}";;
    remove) grep -vx "$a" "{installed_s}" > "{installed_s}.n"; mv "{installed_s}.n" "{installed_s}";;
  esac
done
"#));
        script(&bin.join("rpm"), &format!(r#"shift
status=0
for a in "$@"; do
  if grep -qx "$a" "{installed_s}"; then echo "$a-1.0-1.x86_64"; else echo "package $a is not installed"; status=1; fi
done
exit $status
"#));
        script(&bin.join("systemctl"), &format!(r#"echo "systemctl $*" >> "{log_s}"
case "$1" in
  is-enabled) grep -qx "$2" "{enabled_s}" && echo enabled || {{ echo disabled; exit 1; }};;
  is-active) echo inactive; exit 3;;
  enable) echo "$2" >> "{enabled_s}";;
  disable) grep -vx "$2" "{enabled_s}" > "{enabled_s}.n"; mv "{enabled_s}.n" "{enabled_s}";;
esac
"#));
        for (tool, body) in extra {
            script(&bin.join(tool), &format!("echo \"{tool} $*\" >> \"{log_s}\"\n{body}\n"));
        }
        let owner = Passkey::new(7);
        let keys = state.join("keys.json");
        fs::write(&keys, json!([owner.public()]).to_string()).unwrap();
        let socket = at.join("sudo.sock");
        let root_helper = Rig::spawn_helper(&socket, &state, &root, &bin, &keys, &data);
        let mut rig = Rig { _scratch: scratch, socket, root, state, data, log, installed, enabled, bin, keys, owner, root_helper };
        rig.wait_for_socket();
        rig
    }

    fn spawn_helper(socket: &Path, state: &Path, root: &Path, bin: &Path, keys: &Path, data: &Path) -> Child {
        Command::new(env!("CARGO_BIN_EXE_atelier"))
            .args(["sudo", "serve", "--socket"]).arg(socket)
            .arg("--state").arg(state).arg("--root").arg(root).arg("--bin").arg(bin)
            .arg("--keys").arg(keys).args(["--rp-id", RP_ID, "--minute-seconds", "1"])
            .env("ATELIER_DATA_DIR", data)
            .stdout(Stdio::null()).stderr(Stdio::piped())
            .spawn().unwrap()
    }

    fn wait_for_socket(&mut self) {
        let started = Instant::now();
        while !self.socket.exists() {
            if let Some(status) = self.root_helper.try_wait().unwrap() {
                let mut stderr = String::new();
                std::io::Read::read_to_string(self.root_helper.stderr.as_mut().unwrap(), &mut stderr).unwrap();
                panic!("the root helper never opened its socket: it exited {status}: {stderr}");
            }
            assert!(started.elapsed() < Duration::from_secs(30), "the root helper never opened its socket");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The root helper stops at once, as on a crash or a reboot, and starts
    /// again on the state it had saved.
    fn restart(&mut self) {
        let _ = self.root_helper.kill();
        let _ = self.root_helper.wait();
        let _ = fs::remove_file(&self.socket);
        self.root_helper = Rig::spawn_helper(&self.socket, &self.state, &self.root, &self.bin, &self.keys, &self.data);
        self.wait_for_socket();
    }

    fn atelier(&self, args: &[&str], stdin: &str) -> Output {
        let mut program = Command::new(env!("CARGO_BIN_EXE_atelier"));
        for (name, _) in std::env::vars() {
            if name.starts_with("ATELIER_") || name.starts_with("BEADS_WEB_") {
                program.env_remove(name);
            }
        }
        let mut child = program.args(args)
            .env("ATELIER_DATA_DIR", &self.data)
            .env("ATELIER_SUDO_SOCKET", &self.socket)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().unwrap();
        child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    }

    fn ok(&self, args: &[&str], stdin: &str) -> String {
        let out = self.atelier(args, stdin);
        assert!(out.status.success(), "atelier {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }

    fn refused(&self, args: &[&str], stdin: &str) {
        let out = self.atelier(args, stdin);
        assert!(!out.status.success(), "atelier {} was not refused: {}", args.join(" "), String::from_utf8_lossy(&out.stdout));
    }

    /// Asks for `scope` and returns the grant's id and challenge.
    fn request(&self, scope: Value) -> (String, String, Value) {
        let printed: Value = serde_json::from_str(&self.ok(&["sudo", "request", "--json"], &scope.to_string()))
            .expect("atelier sudo request --json prints JSON");
        let id = printed["id"].as_str().expect("the grant has an id").to_string();
        let challenge = printed["challenge"].as_str().expect("the grant has a challenge").to_string();
        (id, challenge, printed)
    }

    fn approve(&self, id: &str, challenge: &str) {
        self.ok(&["sudo", "approve", id], &self.owner.sign(challenge));
    }

    fn calls(&self) -> String {
        fs::read_to_string(&self.log).unwrap_or_default()
    }

    fn installed(&self) -> Vec<String> {
        fs::read_to_string(&self.installed).unwrap().lines().map(str::to_string).collect()
    }
}

fn audio_fix() -> Value {
    json!({
        "title": "Fix audio after the kernel update",
        "why": "wireplumber crashes on the new kernel",
        "minutes": 60,
        "scope": "listed",
        "packages": { "install": ["pipewire"], "reinstall": ["wireplumber"], "remove": [] },
        "services": [{ "name": "wireplumber", "actions": ["restart", "enable"] }],
        "files": ["/etc/pipewire/pipewire.conf", "/etc/modprobe.d/alsa-base.conf"],
    })
}

#[test]
fn a_grant_does_nothing_until_the_owner_approves_it() {
    let rig = Rig::new();
    let (id, _, _) = rig.request(audio_fix());
    rig.refused(&["sudo", "package", "install", &id, "pipewire"], "");
    rig.refused(&["sudo", "write", &id, "/etc/pipewire/pipewire.conf"], "new\n");
    assert!(!rig.calls().contains("dnf"), "dnf ran before approval: {}", rig.calls());
    assert_eq!(fs::read_to_string(rig.root.join("etc/pipewire/pipewire.conf")).unwrap(), "old\n");
}

#[test]
fn an_approval_signed_by_an_unknown_passkey_is_refused() {
    let rig = Rig::new();
    let (id, challenge, _) = rig.request(audio_fix());
    let stranger = Passkey { credential: rig.owner.credential.clone(), ..Passkey::new(9) };
    rig.refused(&["sudo", "approve", &id], &stranger.sign(&challenge));
    rig.refused(&["sudo", "package", "install", &id, "pipewire"], "");
    assert!(!rig.calls().contains("dnf"), "a forged approval let dnf run: {}", rig.calls());
}

#[test]
fn an_approval_for_one_grant_does_not_approve_another() {
    let rig = Rig::new();
    let (_, first_challenge, _) = rig.request(audio_fix());
    let mut wider = audio_fix();
    wider["packages"]["install"] = json!(["pipewire", "openssh-server"]);
    let (second, _, _) = rig.request(wider);
    rig.refused(&["sudo", "approve", &second], &rig.owner.sign(&first_challenge));
    rig.refused(&["sudo", "package", "install", &second, "openssh-server"], "");
    assert!(!rig.calls().contains("dnf"), "{}", rig.calls());
}

#[test]
fn an_approved_grant_installs_only_the_packages_it_lists() {
    let rig = Rig::new();
    let (id, challenge, _) = rig.request(audio_fix());
    rig.approve(&id, &challenge);
    rig.ok(&["sudo", "package", "install", &id, "pipewire"], "");
    rig.refused(&["sudo", "package", "install", &id, "openssh-server"], "");
    rig.refused(&["sudo", "package", "remove", &id, "wireplumber"], "");
    assert!(rig.installed().contains(&"pipewire".to_string()), "pipewire was not installed: {}", rig.calls());
    assert!(!rig.calls().contains("openssh-server"), "an unlisted package reached dnf: {}", rig.calls());
    assert!(rig.installed().contains(&"wireplumber".to_string()), "an unlisted removal ran");
}

#[test]
fn an_approved_grant_writes_only_the_files_it_lists() {
    let rig = Rig::new();
    let (id, challenge, _) = rig.request(audio_fix());
    rig.approve(&id, &challenge);
    rig.ok(&["sudo", "write", &id, "/etc/pipewire/pipewire.conf"], "new\n");
    assert_eq!(fs::read_to_string(rig.root.join("etc/pipewire/pipewire.conf")).unwrap(), "new\n");
    rig.refused(&["sudo", "write", &id, "/etc/sudoers"], "agent ALL=(ALL) NOPASSWD: ALL\n");
    rig.refused(&["sudo", "write", &id, "/etc/pipewire/../sudoers"], "agent ALL=(ALL) NOPASSWD: ALL\n");
    assert!(!rig.root.join("etc/sudoers").exists(), "a file outside the grant was written");
}

#[test]
fn an_approved_grant_runs_only_the_service_actions_it_lists() {
    let rig = Rig::new();
    let (id, challenge, _) = rig.request(audio_fix());
    rig.approve(&id, &challenge);
    rig.ok(&["sudo", "service", &id, "restart", "wireplumber"], "");
    rig.refused(&["sudo", "service", &id, "stop", "wireplumber"], "");
    rig.refused(&["sudo", "service", &id, "restart", "sshd"], "");
    let calls = rig.calls();
    assert!(calls.contains("systemctl restart wireplumber"), "{calls}");
    assert!(!calls.contains("stop") && !calls.contains("sshd"), "an unlisted service action ran: {calls}");
}

#[test]
fn a_grant_ends_when_its_time_is_up() {
    let rig = Rig::new();
    let mut short = audio_fix();
    short["minutes"] = json!(2); // two seconds: the root helper runs with --minute-seconds 1
    let (id, challenge, _) = rig.request(short);
    rig.approve(&id, &challenge);
    rig.ok(&["sudo", "package", "install", &id, "pipewire"], "");
    std::thread::sleep(Duration::from_secs(3));
    rig.refused(&["sudo", "package", "reinstall", &id, "wireplumber"], "");
    assert!(!rig.calls().contains("dnf reinstall"), "an expired grant still ran: {}", rig.calls());
}

#[test]
fn a_revoked_grant_does_nothing_more() {
    let rig = Rig::new();
    let (id, challenge, _) = rig.request(audio_fix());
    rig.approve(&id, &challenge);
    rig.ok(&["sudo", "revoke", &id], "");
    rig.refused(&["sudo", "package", "install", &id, "pipewire"], "");
    assert!(!rig.calls().contains("dnf"), "{}", rig.calls());
}

#[test]
fn undo_all_puts_back_packages_files_and_services() {
    let rig = Rig::new();
    let (id, challenge, _) = rig.request(audio_fix());
    rig.approve(&id, &challenge);
    rig.ok(&["sudo", "package", "install", &id, "pipewire"], "");
    rig.ok(&["sudo", "write", &id, "/etc/pipewire/pipewire.conf"], "new\n");
    rig.ok(&["sudo", "write", &id, "/etc/modprobe.d/alsa-base.conf"], "options snd-hda-intel model=auto\n");
    rig.ok(&["sudo", "service", &id, "enable", "wireplumber"], "");
    rig.ok(&["sudo", "undo", &id], "");
    assert!(!rig.installed().contains(&"pipewire".to_string()), "undo left pipewire installed: {}", rig.calls());
    assert!(rig.installed().contains(&"wireplumber".to_string()), "undo removed a package that was already there");
    assert_eq!(fs::read_to_string(rig.root.join("etc/pipewire/pipewire.conf")).unwrap(), "old\n", "undo did not restore the file");
    assert!(!rig.root.join("etc/modprobe.d/alsa-base.conf").exists(), "undo left a file the grant created");
    assert!(!fs::read_to_string(&rig.enabled).unwrap().lines().any(|l| l == "wireplumber"), "undo left the service enabled");
}

#[test]
fn more_items_need_a_new_approval_for_those_items_only() {
    let rig = Rig::new();
    let (id, challenge, _) = rig.request(audio_fix());
    rig.approve(&id, &challenge);
    let added: Value = serde_json::from_str(&rig.ok(
        &["sudo", "extend", &id, "--json"],
        &json!({ "packages": { "install": ["alsa-ucm"] } }).to_string(),
    )).unwrap();
    let more = added["challenge"].as_str().expect("extend prints a challenge").to_string();
    rig.refused(&["sudo", "package", "install", &id, "alsa-ucm"], "");
    rig.ok(&["sudo", "package", "install", &id, "pipewire"], "");
    rig.approve(&id, &more);
    rig.ok(&["sudo", "package", "install", &id, "alsa-ucm"], "");
    assert!(rig.installed().contains(&"alsa-ucm".to_string()), "{}", rig.calls());
}

#[test]
fn every_action_is_in_the_log_allowed_or_refused() {
    let rig = Rig::new();
    let (id, challenge, _) = rig.request(audio_fix());
    rig.approve(&id, &challenge);
    rig.ok(&["sudo", "package", "install", &id, "pipewire"], "");
    rig.refused(&["sudo", "package", "install", &id, "openssh-server"], "");
    let log = rig.ok(&["sudo", "log", &id], "");
    let entries: Vec<Value> = log.lines().map(|line| serde_json::from_str(line).expect("each log line is JSON")).collect();
    let find = |package: &str| entries.iter().find(|e| e.to_string().contains(package)).cloned()
        .unwrap_or_else(|| panic!("{package} is not in the log: {log}"));
    assert_eq!(find("pipewire")["allowed"], true);
    assert_eq!(find("openssh-server")["allowed"], false);
    let kept = fs::read_dir(&rig.state).unwrap().filter_map(Result::ok)
        .any(|entry| fs::read_to_string(entry.path()).map(|text| text.contains("openssh-server")).unwrap_or(false));
    assert!(kept, "the root helper's own state does not keep the refused action");
}

#[test]
fn the_anything_scope_says_there_is_no_rollback_without_a_snapshot_tool() {
    let rig = Rig::new();
    let (_, _, printed) = rig.request(json!({ "title": "Fix boot", "why": "grub is broken", "minutes": 30, "scope": "anything" }));
    assert_eq!(printed["rollback"], "none", "{printed}");
}

#[test]
fn the_anything_scope_snapshots_first_where_it_can() {
    let rig = Rig::with(&["timeshift"]);
    let (id, challenge, printed) = rig.request(json!({ "title": "Fix boot", "why": "grub is broken", "minutes": 30, "scope": "anything" }));
    assert_eq!(printed["rollback"], "timeshift", "{printed}");
    rig.approve(&id, &challenge);
    // The approval returns while the snapshot is taken; the grant is
    // approved once it is done.
    let grant = until(&rig, &id, Duration::from_secs(10), |g| g["state"] != "waiting");
    assert_eq!(grant["state"], "approved", "{grant}");
    rig.ok(&["sudo", "run", &id, "--", "systemctl", "daemon-reload"], "");
    let calls = rig.calls();
    let snapshot = calls.find("timeshift --create").unwrap_or_else(|| panic!("no snapshot was taken: {calls}"));
    let command = calls.find("systemctl daemon-reload").expect("the command did not run");
    assert!(snapshot < command, "the snapshot came after the command: {calls}");
}

#[test]
fn run_is_refused_on_a_listed_grant() {
    let rig = Rig::new();
    let (id, challenge, _) = rig.request(audio_fix());
    rig.approve(&id, &challenge);
    rig.refused(&["sudo", "run", &id, "--", "systemctl", "stop", "sshd"], "");
    assert!(!rig.calls().contains("sshd"), "{}", rig.calls());
}

#[test]
fn every_sudo_command_is_listed_with_its_guide() {
    let scratch = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_atelier")).args(["commands", "--json"])
        .env("ATELIER_DATA_DIR", scratch.path()).output().unwrap();
    let listed: Vec<Value> = serde_json::from_slice(&out.stdout).unwrap();
    let path = |p: &str| listed.iter().find(|c| c["path"] == p).cloned();
    for agent in ["sudo request", "sudo wait", "sudo extend", "sudo package", "sudo service", "sudo write", "sudo run", "sudo log"] {
        let command = path(agent).unwrap_or_else(|| panic!("`atelier {agent}` is not listed"));
        assert_eq!(command["guide"], "atelier-sudo", "`atelier {agent}` is taught by the atelier-sudo skill");
    }
    for owner in ["sudo setup", "sudo enroll-code", "sudo approve", "sudo revoke", "sudo undo", "sudo serve"] {
        assert!(path(owner).is_some(), "`atelier {owner}` is not listed");
    }
}

/// Approved with the password window: root names the grant exactly as the
/// owner saw it, by its challenge. The rig's root helper runs as this user, so this
/// user counts as root here.
#[test]
fn a_password_approval_holds_only_for_the_grant_as_it_was_shown() {
    let rig = Rig::new();
    let (id, challenge, _) = rig.request(audio_fix());
    rig.refused(&["sudo", "approve", &id, "--challenge", "not-what-was-shown"], "");
    rig.refused(&["sudo", "package", "install", &id, "pipewire"], "");
    rig.ok(&["sudo", "approve", &id, "--challenge", &challenge], "");
    rig.ok(&["sudo", "package", "install", &id, "pipewire"], "");
    assert!(rig.calls().contains("pipewire"), "{}", rig.calls());
}

// An approval that has to take a snapshot first. A snapshot can take
// minutes (Timeshift in rsync mode copies the whole system), so it must never
// stop the root helper answering anything else, must not be started twice,
// and must leave a reason behind when it fails.

/// Grant `id` as `atelier sudo status` prints it, or None if the root helper
/// did not answer within `limit`.
fn status_within(rig: &Rig, id: &str, limit: Duration) -> Option<Value> {
    let mut program = Command::new(env!("CARGO_BIN_EXE_atelier"));
    let mut child = program.args(["sudo", "status", id])
        .env("ATELIER_DATA_DIR", &rig.data).env("ATELIER_SUDO_SOCKET", &rig.socket)
        .stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let started = Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() {
            let out = child.wait_with_output().unwrap();
            return serde_json::from_slice(&out.stdout).ok();
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Reads grant `id` until `done` holds, for up to `limit`.
fn until(rig: &Rig, id: &str, limit: Duration, done: impl Fn(&Value) -> bool) -> Value {
    let started = Instant::now();
    loop {
        let grant = status_within(rig, id, Duration::from_secs(5)).expect("the root helper did not answer within 5s");
        if done(&grant) || started.elapsed() > limit {
            return grant;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn fix_boot() -> Value {
    json!({ "title": "Fix boot", "why": "grub is broken", "minutes": 30, "scope": "anything" })
}

#[test]
fn an_approval_returns_before_its_snapshot_is_done() {
    let rig = Rig::with_scripts(&[("timeshift", "sleep 5")]);
    let (id, challenge, _) = rig.request(fix_boot());
    let started = Instant::now();
    rig.approve(&id, &challenge);
    let took = started.elapsed();
    assert!(took < Duration::from_secs(2), "the approval waited {took:?} for the snapshot to finish");
    let grant = until(&rig, &id, Duration::from_secs(20), |g| g["state"] != "waiting");
    assert_eq!(grant["state"], "approved", "{grant}");
    assert_eq!(rig.calls().matches("timeshift --create").count(), 1, "{}", rig.calls());
}

#[test]
fn status_answers_while_a_snapshot_is_being_taken_and_says_so() {
    let rig = Rig::with_scripts(&[("timeshift", "sleep 6")]);
    let (id, challenge, _) = rig.request(fix_boot());
    let (other, _, _) = rig.request(audio_fix());
    std::thread::scope(|scope| {
        let (rig, id, signed) = (&rig, &id, rig.owner.sign(&challenge));
        scope.spawn(move || rig.atelier(&["sudo", "approve", id], &signed));
        std::thread::sleep(Duration::from_millis(1000));
        let grant = status_within(&rig, &id, Duration::from_secs(2))
            .expect("the root helper did not answer within 2s while the snapshot was being taken");
        assert_eq!(grant["state"], "waiting", "{grant}");
        assert_eq!(grant["approval"]["step"], "snapshot", "{grant}");
        status_within(&rig, &other, Duration::from_secs(2))
            .expect("another grant could not be read while the snapshot was being taken");
        rig.ok(&["sudo", "deny", &other], "");
    });
}

#[test]
fn approving_twice_while_the_first_is_in_progress_takes_one_snapshot_and_both_succeed() {
    let rig = Rig::with_scripts(&[("timeshift", "sleep 3")]);
    let (id, challenge, _) = rig.request(fix_boot());
    let (first, second) = std::thread::scope(|scope| {
        let (r, i, a, b) = (&rig, &id, rig.owner.sign(&challenge), rig.owner.sign(&challenge));
        let first = scope.spawn(move || r.atelier(&["sudo", "approve", i], &a));
        std::thread::sleep(Duration::from_millis(300));
        let second = scope.spawn(move || r.atelier(&["sudo", "approve", i], &b));
        (first.join().unwrap(), second.join().unwrap())
    });
    assert!(first.status.success(), "the first approval failed: {}", String::from_utf8_lossy(&first.stderr));
    assert!(second.status.success(), "the second approval failed: {}", String::from_utf8_lossy(&second.stderr));
    let grant = until(&rig, &id, Duration::from_secs(20), |g| g["state"] != "waiting");
    assert_eq!(grant["state"], "approved", "{grant}");
    assert_eq!(rig.calls().matches("timeshift --create").count(), 1, "{}", rig.calls());
}

#[test]
fn a_failed_snapshot_leaves_the_grant_waiting_and_says_why() {
    let rig = Rig::with_scripts(&[("timeshift", "echo 'not enough space for a snapshot' >&2\nexit 1")]);
    let (id, challenge, _) = rig.request(fix_boot());
    let _ = rig.atelier(&["sudo", "approve", &id], &rig.owner.sign(&challenge));
    let grant = until(&rig, &id, Duration::from_secs(10), |g| g["approval"].is_null());
    assert_eq!(grant["state"], "waiting", "{grant}");
    let problem = grant["problem"].as_str().unwrap_or_default();
    assert!(problem.contains("not enough space for a snapshot"), "the grant does not say why it was not approved: {grant}");
    rig.refused(&["sudo", "run", &id, "--", "systemctl", "daemon-reload"], "");
}

#[test]
fn a_restart_during_the_snapshot_leaves_the_grant_waiting_and_says_why() {
    let mut rig = Rig::with_scripts(&[("timeshift", "sleep 10")]);
    let (id, challenge, _) = rig.request(fix_boot());
    let signed = rig.owner.sign(&challenge);
    let approving = {
        let mut program = Command::new(env!("CARGO_BIN_EXE_atelier"));
        let mut child = program.args(["sudo", "approve", &id])
            .env("ATELIER_DATA_DIR", &rig.data).env("ATELIER_SUDO_SOCKET", &rig.socket)
            .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(signed.as_bytes()).unwrap();
        child
    };
    std::thread::sleep(Duration::from_millis(1000));
    rig.restart();
    let grant = status_within(&rig, &id, Duration::from_secs(5)).expect("the restarted root helper did not answer");
    let mut approving = approving;
    let _ = approving.kill();
    let _ = approving.wait();
    assert_eq!(grant["state"], "waiting", "{grant}");
    assert!(grant["approval"].is_null(), "{grant}");
    let problem = grant["problem"].as_str().unwrap_or_default();
    assert!(problem.contains("restarted"), "the grant does not say its approval was cut short: {grant}");
}

/// A root helper that takes the connection and never answers: one stuck on
/// something, or one that is not a root helper at all.
#[test]
fn sudo_wait_and_status_give_up_when_the_root_helper_does_not_answer() {
    let scratch = tempfile::tempdir().unwrap();
    let socket = scratch.path().join("mute.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            held.push(stream);
        }
    });
    for (args, limit) in [(vec!["sudo", "wait", "g1", "--timeout", "2"], 20), (vec!["sudo", "status", "g1"], 40)] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_atelier")).args(&args)
            .env("ATELIER_DATA_DIR", scratch.path()).env("ATELIER_SUDO_SOCKET", &socket)
            .stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break Some(status);
            }
            if started.elapsed() > Duration::from_secs(limit) {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let status = status.unwrap_or_else(|| panic!("`atelier {}` did not give up within {limit}s", args.join(" ")));
        assert!(!status.success(), "`atelier {}` succeeded against a root helper that never answered", args.join(" "));
    }
}

// A listed grant can name exact commands. A small fix such as changing the
// boot menu needs one file and one command; without this it needed a grant
// for any command, which takes a full system snapshot first.

fn grub_fix() -> Value {
    json!({
        "title": "Set the GRUB menu timeout to 0s", "why": "the boot menu waits 5s every boot",
        "minutes": 20, "scope": "listed",
        "files": ["/etc/default/grub"],
        "commands": [["grub2-mkconfig", "-o", "/boot/grub2/grub.cfg"]],
    })
}

#[test]
fn a_listed_grant_runs_exactly_the_commands_it_names_and_nothing_else() {
    let rig = Rig::with_scripts(&[("grub2-mkconfig", ""), ("timeshift", "")]);
    let (id, challenge, printed) = rig.request(grub_fix());
    assert_eq!(printed["rollback"], "undo", "{printed}");
    rig.refused(&["sudo", "run", &id, "--", "grub2-mkconfig", "-o", "/boot/grub2/grub.cfg"], "");
    rig.approve(&id, &challenge);
    rig.ok(&["sudo", "run", &id, "--", "grub2-mkconfig", "-o", "/boot/grub2/grub.cfg"], "");
    rig.refused(&["sudo", "run", &id, "--", "grub2-mkconfig", "-o", "/etc/shadow"], "");
    rig.refused(&["sudo", "run", &id, "--", "grub2-mkconfig"], "");
    rig.refused(&["sudo", "run", &id, "--", "systemctl", "stop", "sshd"], "");
    let calls = rig.calls();
    assert_eq!(calls.matches("grub2-mkconfig -o /boot/grub2/grub.cfg").count(), 1, "{calls}");
    assert!(!calls.contains("/etc/shadow") && !calls.contains("sshd"), "{calls}");
    assert!(!calls.contains("timeshift"), "a listed grant took a system snapshot: {calls}");
    let grant = status_within(&rig, &id, Duration::from_secs(5)).unwrap();
    assert_eq!(grant["commands"], json!([["grub2-mkconfig", "-o", "/boot/grub2/grub.cfg"]]), "{grant}");
}

#[test]
fn the_commands_a_grant_names_are_part_of_what_the_user_approves() {
    let rig = Rig::with_scripts(&[("grub2-mkconfig", "")]);
    let (id, challenge, _) = rig.request(grub_fix());
    // More commands asked for after the user saw the grant need a new approval.
    rig.ok(&["sudo", "extend", &id, "--json"], &json!({ "commands": [["reboot"]] }).to_string());
    rig.refused(&["sudo", "approve", &id], &rig.owner.sign(&challenge));
}

#[test]
fn a_listed_command_must_be_a_plain_program_and_arguments() {
    let rig = Rig::new();
    for commands in [json!([[]]), json!([["sh -c 'rm -rf /'"]]), json!([["", "x"]]), json!(["not-a-list"])] {
        let mut scope = grub_fix();
        scope["commands"] = commands.clone();
        rig.refused(&["sudo", "request", "--json"], &scope.to_string());
    }
}
