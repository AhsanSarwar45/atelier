//! Lossless Rust envelopes for the existing workbench wire protocol.
//!
//! The discriminator is typed so an unknown command, event, or app-wide frame
//! is refused at the Rust boundary. Payload fields stay in a JSON map during
//! the incremental port: this preserves old records byte-for-byte in meaning
//! and lets each vertical slice replace its map with a typed payload without
//! changing the browser contract all at once.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

pub fn replay_event_id(value: &Value) -> String {
    format!("history-{:x}", Sha256::digest(value.to_string().as_bytes()))
}

/// Stable identity for one complete provider-record normalization recipe.
pub fn record_event_id(value: &Value) -> String {
    record_event_id_at(value, super::records::PLAIN_VERSION)
}

/// Stable identity for a normalized provider record at both replay and live
/// ingestion boundaries. A provider-specific decoder may advance its recipe,
/// but delivery mode must never mint a second identity for the same event.
pub fn provider_record_event_id(provider: &str, value: &Value) -> String {
    record_event_id_at(value, super::records::version(provider))
}

pub fn record_event_id_at(value: &Value, recipe: i64) -> String {
    format!("r{}:{}", recipe, replay_event_id(value))
}

macro_rules! wire_kinds {
    ($name:ident { $($variant:ident => $wire:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
        pub enum $name {
            $(#[serde(rename = $wire)] $variant),+
        }

        impl $name {
            /// Every valid wire discriminator string, in declaration order.
            pub const ALL: &'static [&'static str] = &[$($wire),+];

            /// Exact wire string for this discriminator without JSON allocation.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $wire),+
                }
            }
        }
    };
}

wire_kinds!(CommandKind {
    AgentFilesList => "agent-files.list",
    AgentFilesRead => "agent-files.read",
    AgentFilesWrite => "agent-files.write",
    AgentFilesDelete => "agent-files.delete",
    McpCatalogue => "mcp.catalogue",
    McpDetail => "mcp.detail",
    McpList => "mcp.list",
    ConnectorsList => "connectors.list",
    ConnectorsDetail => "connectors.detail",
    ConnectorsConnect => "connectors.connect",
    ConnectorsSignIn => "connectors.sign-in",
    ConnectorsSignInStatus => "connectors.sign-in.status",
    ConnectorsSignInPaste => "connectors.sign-in.paste",
    ConnectorsSignInCancel => "connectors.sign-in.cancel",
    ConnectorsSignOut => "connectors.sign-out",
    ConnectorsDisconnect => "connectors.disconnect",
    ConnectorsRefresh => "connectors.refresh",
    ConnectorsRename => "connectors.rename",
    ConnectorsSetAccess => "connectors.set-access",
    ConnectorsSetAccount => "connectors.set-account",
    ConnectorsSetProject => "connectors.set-project",
    ConnectorsSetNewAccounts => "connectors.set-new-accounts",
    ConnectorsImportList => "connectors.import.list",
    ConnectorsImport => "connectors.import",
    ConnectorsOwn => "connectors.own",
    ConnectorsOwnSwitch => "connectors.own.switch",
    ConnectorsRepository => "connectors.repository",
    ConnectorsRepositorySwitch => "connectors.repository.switch",
    ConnectorsChat => "connectors.chat",
    ConnectorsTold => "connectors.told",
    ConnectorsFind => "connectors.find",
    ConnectorsWait => "connectors.wait",
    SudoStatus => "sudo.status",
    SudoApprove => "sudo.approve",
    SudoNarrow => "sudo.narrow",
    SudoDeny => "sudo.deny",
    SudoRevoke => "sudo.revoke",
    SudoUndo => "sudo.undo",
    SudoKeys => "sudo.keys",
    SudoEnroll => "sudo.enroll",
    SudoSetup => "sudo.setup",
    SudoDisable => "sudo.disable",
    McpAdd => "mcp.add",
    McpRemove => "mcp.remove",
    McpSetEnabled => "mcp.set-enabled",
    McpLogin => "mcp.login",
    McpLoginCode => "mcp.login.code",
    McpLoginCancel => "mcp.login.cancel",
    McpLogout => "mcp.logout",
    ProviderDefaultsRead => "provider-defaults.read",
    ProviderDefaultsWrite => "provider-defaults.write",
    ProviderSettingsRead => "provider-settings.read",
    ProviderSettingsWrite => "provider-settings.write",
    ExtensionsList => "extensions.list",
    PluginSetEnabled => "plugin.set-enabled",
    PluginInstall => "plugin.install",
    PluginUninstall => "plugin.uninstall",
    PluginCatalogue => "plugin.catalogue",
    PluginDetail => "plugin.detail",
    PluginInstallFromCatalogue => "plugin.install-from-catalogue",
    MarketplaceAdd => "marketplace.add",
    MarketplaceRemove => "marketplace.remove",
    ProvidersList => "providers.list",
    ProfilesList => "profiles.list",
    ProfileCreate => "profile.create",
    ProfileRename => "profile.rename",
    ProfileDelete => "profile.delete",
    ProfilesStanding => "profiles.standing",
    ProfileSignInStart => "profile.signin.start",
    ProfileSignInRead => "profile.signin.read",
    ProfileSignInPaste => "profile.signin.paste",
    ProfileSignInCancel => "profile.signin.cancel",
    ProviderAuthenticate => "provider.authenticate",
    ProviderLogout => "provider.logout",
    SessionStart => "session.start",
    PromptSend => "prompt.send",
    PromptQueue => "prompt.queue",
    PromptDrop => "prompt.drop",
    PromptPush => "prompt.push",
    AskAnswer => "ask.answer",
    QuestionAnswer => "question.answer",
    PlanRespond => "plan.respond",
    MergeAnswer => "merge.answer",
    SessionStop => "session.stop",
    SessionInterrupt => "session.interrupt",
    SessionStopMain => "session.stop-main",
    SessionClose => "session.close",
    SessionReload => "session.reload",
    SessionRename => "session.rename",
    SessionDelete => "session.delete",
    SessionFork => "session.fork",
    AgentStop => "agent.stop",
    AgentPark => "agent.park",
    AgentSay => "agent.say",
    SessionMode => "session.mode",
    SessionAutoApprove => "session.auto-approve",
    SessionWorkers => "session.workers",
    WorkersModels => "workers.models",
    ProviderModels => "provider.models",
    SessionModel => "session.model",
    SessionEffort => "session.effort",
    SessionProfile => "session.profile",
    SessionCollaborationMode => "session.collaboration-mode",
    SessionConfigOption => "session.config-option",
    SessionOpen => "session.open",
    SessionResume => "session.resume",
    SessionMove => "session.move",
    SessionRestoreFolder => "session.restoreFolder",
    WorktreesList => "worktrees.list",
    WorktreeDelete => "worktree.delete",
    WorktreeMeasure => "worktree.measure",
});

wire_kinds!(EventKind {
    SessionStarted => "session.started",
    SessionState => "session.state",
    SessionMenu => "session.menu",
    SessionPinned => "session.pinned",
    SessionEnded => "session.ended",
    MessageStarted => "message.started",
    TextDelta => "text.delta",
    ThinkingDelta => "thinking.delta",
    ThinkingProgress => "thinking.progress",
    MessageCompleted => "message.completed",
    MessageRetracted => "message.retracted",
    PromptQueued => "prompt.queued",
    PromptReleased => "prompt.released",
    ToolStarted => "tool.started",
    ToolCompleted => "tool.completed",
    ToolProgress => "tool.progress",
    AgentStarted => "agent.started",
    AgentProgress => "agent.progress",
    AgentFinished => "agent.finished",
    AgentResumed => "agent.resumed",
    AgentRelayed => "agent.relayed",
    AgentIdentified => "agent.identified",
    Diff => "diff",
    Todo => "todo",
    Image => "image",
    ImageCompare => "image.compare",
    Widget => "widget",
    AskPermission => "ask.permission",
    AskResolved => "ask.resolved",
    QuestionRequested => "question.requested",
    QuestionResolved => "question.resolved",
    PlanProposed => "plan.proposed",
    PlanResolved => "plan.resolved",
    Cost => "cost",
    Context => "context",
    // Retired with the board. Chats recorded while it existed hold these, and
    // a kind that is not here would refuse to read them.
    LinkBead => "link.bead",
    ReportAvailable => "report.available",
    Error => "error",
    ProviderMessage => "provider.message",
    Notice => "notice",
    Note => "note",
    TranscriptReset => "transcript.reset",
});

wire_kinds!(WatchFrameKind {
    Snapshot => "snapshot",
    Opened => "opened",
    Row => "row",
    Running => "running",
    Outside => "outside",
    Usage => "usage",
    UsageStop => "usage-stop",
    Event => "event",
});

/// A browser command posted to `/api/workbench/command`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Command {
    #[serde(rename = "type")]
    pub kind: CommandKind,
    #[serde(flatten)]
    pub fields: Map<String, Value>,
}

impl Command {
    /// Construct a command with an empty field map.
    pub fn new(kind: CommandKind) -> Self {
        Self {
            kind,
            fields: Map::new(),
        }
    }

    /// Insert a payload field onto this command.
    pub fn with_field(mut self, key: impl Into<String>, value: Value) -> Self {
        self.fields.insert(key.into(), value);
        self
    }

    /// Encode a typed payload struct as a [`Command`].
    pub fn from_payload<T: Serialize>(kind: CommandKind, payload: &T) -> Result<Self, serde_json::Error> {
        let value = serde_json::to_value(payload)?;
        let fields = match value {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        Ok(Self { kind, fields })
    }

    /// Decode `self.fields` into a strongly-typed request payload struct.
    pub fn decode<T: DeserializeOwned>(&self) -> Result<T, String> {
        serde_json::from_value(Value::Object(self.fields.clone()))
            .map_err(|error| format!("invalid {} payload: {error}", self.kind.as_str()))
    }

    /// One field of a command, or null when the browser did not send it.
    ///
    /// `fields["takeover"]` reads well and panics: `serde_json::Map` indexing
    /// is defined to panic on a key that is not there, unlike `Value` indexing,
    /// which answers null. Every field here comes off the wire, so an omitted
    /// optional field — an older tab, a command written manually — killed the
    /// worker thread handling it and hung up the socket mid-request. The
    /// browser saw a dropped connection where the answer should have been
    /// (bw-t26l.22).
    pub fn at(&self, field: &str) -> &Value {
        const NOTHING: &Value = &Value::Null;
        self.fields.get(field).unwrap_or(NOTHING)
    }

    pub fn str_field(&self, field: &str) -> Option<&str> {
        self.fields.get(field).and_then(Value::as_str)
    }

    pub fn non_empty_str(&self, field: &str) -> Option<&str> {
        self.str_field(field).filter(|value| !value.is_empty())
    }

    /// Require a non-empty string field, returning `"{field} is required"` when
    /// it is missing, null, non-string, or empty.
    pub fn require_str(&self, field: &str) -> Result<&str, String> {
        self.non_empty_str(field)
            .ok_or_else(|| format!("{field} is required"))
    }

    pub fn bool_field(&self, field: &str) -> Option<bool> {
        self.fields.get(field).and_then(Value::as_bool)
    }

    pub fn i64_field(&self, field: &str) -> Option<i64> {
        self.fields.get(field).and_then(Value::as_i64)
    }

    pub fn session_id(&self) -> Option<&str> {
        self.non_empty_str("sessionId")
    }
}

/// Strongly-typed payloads for core session, prompt, and worktree commands.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewWorktreePayload {
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionMovePayload {
    pub session_id: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub new_worktree: Option<NewWorktreePayload>,
    #[serde(default)]
    pub when_idle: bool,
}

impl SessionMovePayload {
    pub fn from_command(command: &Command) -> Result<Self, String> {
        let session_id = command.require_str("sessionId")?.to_string();
        let cwd = command.non_empty_str("cwd").map(str::to_string);
        let new_worktree = command
            .fields
            .get("newWorktree")
            .filter(|v| !v.is_null())
            .map(|value| {
                Ok::<_, String>(NewWorktreePayload {
                    branch: value.get("branch").and_then(Value::as_str).map(str::to_string),
                    name: value.get("name").and_then(Value::as_str).map(str::to_string),
                })
            })
            .transpose()?;
        let when_idle = command.bool_field("whenIdle").unwrap_or(false);
        Ok(Self {
            session_id,
            cwd,
            new_worktree,
            when_idle,
        })
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRestoreFolderPayload {
    pub session_id: String,
    pub branch: String,
}

impl SessionRestoreFolderPayload {
    pub fn from_command(command: &Command) -> Result<Self, String> {
        Ok(Self {
            session_id: command.require_str("sessionId")?.to_string(),
            branch: command.require_str("branch")?.to_string(),
        })
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreesListPayload {
    #[serde(default)]
    pub project_path: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
}

impl WorktreesListPayload {
    pub fn from_command(command: &Command) -> Result<Self, String> {
        Ok(Self {
            project_path: command.non_empty_str("projectPath").map(str::to_string),
            session_id: command.non_empty_str("sessionId").map(str::to_string),
        })
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeMeasurePayload {
    pub project_path: String,
    pub path: String,
}

impl WorktreeMeasurePayload {
    pub fn from_command(command: &Command) -> Result<Self, String> {
        Ok(Self {
            project_path: command.require_str("projectPath")?.to_string(),
            path: command.require_str("path")?.to_string(),
        })
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeDeletePayload {
    pub project_path: String,
    pub path: String,
    #[serde(default)]
    pub force: bool,
}

impl WorktreeDeletePayload {
    pub fn from_command(command: &Command) -> Result<Self, String> {
        Ok(Self {
            project_path: command.require_str("projectPath")?.to_string(),
            path: command.require_str("path")?.to_string(),
            force: command.bool_field("force").unwrap_or(false),
        })
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRenamePayload {
    pub session_id: String,
    pub title: String,
}

impl SessionRenamePayload {
    pub fn from_command(command: &Command) -> Result<Self, String> {
        Ok(Self {
            session_id: command.require_str("sessionId")?.to_string(),
            title: command.require_str("title")?.to_string(),
        })
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptDropPayload {
    pub session_id: String,
    pub queued_id: String,
}

impl PromptDropPayload {
    pub fn from_command(command: &Command) -> Result<Self, String> {
        Ok(Self {
            session_id: command.require_str("sessionId")?.to_string(),
            queued_id: command.require_str("queuedId")?.to_string(),
        })
    }
}

/// One durable event in a chat's append-only event stream.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Event {
    #[serde(rename = "type")]
    pub kind: EventKind,
    #[serde(flatten)]
    pub fields: Map<String, Value>,
}

impl Event {
    /// Construct an event with its standard envelope fields (`sessionId`, `seq`, `at`).
    pub fn new(
        kind: EventKind,
        session_id: impl Into<String>,
        seq: i64,
        at: impl Into<String>,
    ) -> Self {
        let mut fields = Map::new();
        fields.insert("sessionId".into(), Value::String(session_id.into()));
        fields.insert("seq".into(), Value::from(seq));
        fields.insert("at".into(), Value::String(at.into()));
        Self { kind, fields }
    }

    pub fn with_field(mut self, key: impl Into<String>, value: Value) -> Self {
        self.fields.insert(key.into(), value);
        self
    }

    pub fn at(&self, field: &str) -> &Value {
        const NOTHING: &Value = &Value::Null;
        self.fields.get(field).unwrap_or(NOTHING)
    }

    pub fn str_field(&self, field: &str) -> Option<&str> {
        self.fields.get(field).and_then(Value::as_str)
    }

    pub fn i64_field(&self, field: &str) -> Option<i64> {
        self.fields.get(field).and_then(Value::as_i64)
    }

    pub fn bool_field(&self, field: &str) -> Option<bool> {
        self.fields.get(field).and_then(Value::as_bool)
    }

    pub fn session_id(&self) -> &str {
        self.str_field("sessionId").unwrap_or_default()
    }

    pub fn seq(&self) -> Option<i64> {
        self.i64_field("seq")
    }

    pub fn decode<T: DeserializeOwned>(&self) -> Result<T, String> {
        serde_json::from_value(Value::Object(self.fields.clone()))
            .map_err(|error| format!("invalid {} event: {error}", self.kind.as_str()))
    }
}

/// One frame sent on the app-wide live stream.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct WatchFrame {
    pub kind: WatchFrameKind,
    #[serde(flatten)]
    pub fields: Map<String, Value>,
}

/// Strongly-typed representation of every app-wide live watch frame.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind")]
pub enum TypedWatchFrame {
    #[serde(rename = "snapshot")]
    Snapshot { sessions: Vec<Value> },
    #[serde(rename = "opened")]
    Opened { session: Value },
    #[serde(rename = "row")]
    Row { session: Value },
    #[serde(rename = "running")]
    Running { sessions: Vec<Value> },
    #[serde(rename = "outside")]
    Outside {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folders: Option<Vec<String>>,
    },
    #[serde(rename = "usage")]
    Usage {
        provider: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        usage: Value,
    },
    #[serde(rename = "usage-stop")]
    UsageStop {
        stopped: std::collections::BTreeMap<String, u8>,
    },
    #[serde(rename = "event")]
    Event { event: Event },
}

impl TryFrom<WatchFrame> for TypedWatchFrame {
    type Error = serde_json::Error;

    fn try_from(frame: WatchFrame) -> Result<Self, Self::Error> {
        serde_json::from_value(serde_json::to_value(frame)?)
    }
}

impl TryFrom<TypedWatchFrame> for WatchFrame {
    type Error = serde_json::Error;

    fn try_from(frame: TypedWatchFrame) -> Result<Self, Self::Error> {
        serde_json::from_value(serde_json::to_value(frame)?)
    }
}

/// Renders the generated TypeScript wire-discriminator module from Rust's
/// authoritative [`CommandKind::ALL`], [`EventKind::ALL`], and
/// [`WatchFrameKind::ALL`] tables.
pub fn render_typescript_wire_kinds() -> String {
    fn render_list(const_name: &str, type_name: &str, items: &[&str]) -> String {
        let mut out = format!("export const {const_name} = [\n");
        for item in items {
            out.push_str(&format!("  '{item}',\n"));
        }
        out.push_str("] as const;\n\n");
        out.push_str(&format!("export type {type_name} = (typeof {const_name})[number];\n"));
        out
    }

    let mut out = String::from(
        "// GENERATED FROM server/src/workbench/protocol.rs — DO NOT EDIT BY HAND.\n\
         // Verified by `cargo test --lib workbench::protocol::tests::generated_typescript_wire_kinds_stay_in_sync`.\n\n",
    );
    out.push_str(&render_list("WIRE_COMMAND_TYPES", "WireCommandType", CommandKind::ALL));
    out.push('\n');
    out.push_str(&render_list("WIRE_EVENT_TYPES", "WireEventType", EventKind::ALL));
    out.push('\n');
    out.push_str(&render_list("WIRE_WATCH_FRAME_KINDS", "WireWatchFrameKind", WatchFrameKind::ALL));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../../tests/fixtures/workbench-contract.json")).unwrap()
    }

    fn round_trip<T>(rows: &[Value])
    where
        T: for<'de> Deserialize<'de> + Serialize,
    {
        for source in rows {
            let parsed: T = serde_json::from_value(source.clone()).unwrap();
            assert_eq!(serde_json::to_value(parsed).unwrap(), *source);
        }
    }

    #[test]
    fn workbench_wire_contract_round_trips_every_browser_command() {
        let fixture = fixture();
        round_trip::<Command>(fixture["commands"].as_array().unwrap());
    }

    #[test]
    fn workbench_wire_contract_round_trips_every_server_event() {
        let fixture = fixture();
        round_trip::<Event>(fixture["events"].as_array().unwrap());
    }

    #[test]
    fn workbench_wire_contract_round_trips_every_app_wide_frame() {
        let fixture = fixture();
        round_trip::<WatchFrame>(fixture["watchFrames"].as_array().unwrap());
    }

    #[test]
    fn workbench_wire_contract_refuses_unknown_discriminators() {
        assert!(serde_json::from_value::<Command>(serde_json::json!({
            "type": "session.explodes",
            "sessionId": "session-1"
        }))
        .is_err());
        assert!(serde_json::from_value::<Event>(serde_json::json!({
            "type": "message.vanishes",
            "seq": 1,
            "sessionId": "session-1",
            "at": "2026-08-30T00:00:00.000Z"
        }))
        .is_err());
        assert!(serde_json::from_value::<WatchFrame>(serde_json::json!({
            "kind": "mystery"
        }))
        .is_err());
    }

    #[test]
    fn typed_watch_frame_round_trips_every_fixture() {
        let fixture = fixture();
        for source in fixture["watchFrames"].as_array().unwrap() {
            let envelope: WatchFrame = serde_json::from_value(source.clone()).unwrap();
            let typed = TypedWatchFrame::try_from(envelope).unwrap();
            let back = WatchFrame::try_from(typed).unwrap();
            assert_eq!(serde_json::to_value(back).unwrap(), *source);
        }
        let stop = TypedWatchFrame::UsageStop {
            stopped: std::collections::BTreeMap::from([("claude/work".into(), 85)]),
        };
        let encoded = serde_json::to_value(&stop).unwrap();
        assert_eq!(encoded, serde_json::json!({"kind":"usage-stop","stopped":{"claude/work":85}}));
        let round: TypedWatchFrame = serde_json::from_value(encoded).unwrap();
        assert_eq!(round, stop);
    }

    #[test]
    fn typed_command_payload_round_trips_cleanly() {
        let payload = SessionMovePayload {
            session_id: "s1".into(),
            cwd: Some("/project/worktrees/feat".into()),
            new_worktree: None,
            when_idle: true,
        };
        let command = Command::from_payload(CommandKind::SessionMove, &payload).unwrap();
        assert_eq!(command.kind, CommandKind::SessionMove);
        assert_eq!(command.session_id(), Some("s1"));
        assert_eq!(SessionMovePayload::from_command(&command).unwrap(), payload);

        // Missing, null, and empty required string fields preserve `<field> is required`.
        for bad_branch in [None, Some(Value::Null), Some(Value::String(String::new()))] {
            let mut cmd = Command::new(CommandKind::SessionRestoreFolder)
                .with_field("sessionId", Value::String("s1".into()));
            if let Some(value) = bad_branch {
                cmd = cmd.with_field("branch", value);
            }
            assert_eq!(
                SessionRestoreFolderPayload::from_command(&cmd).unwrap_err(),
                "branch is required"
            );
        }

        // Explicit null for optional booleans defaults cleanly to false.
        let null_move = Command::new(CommandKind::SessionMove)
            .with_field("sessionId", Value::String("s1".into()))
            .with_field("whenIdle", Value::Null);
        assert!(!SessionMovePayload::from_command(&null_move).unwrap().when_idle);

        let null_delete = Command::new(CommandKind::WorktreeDelete)
            .with_field("projectPath", Value::String("/p".into()))
            .with_field("path", Value::String("/p/wt".into()))
            .with_field("force", Value::Null);
        assert!(!WorktreeDeletePayload::from_command(&null_delete).unwrap().force);
    }

    #[test]
    fn generated_typescript_wire_kinds_stay_in_sync() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../src/workbench/protocol-wire.generated.ts");
        let actual = std::fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!("could not read {}: {error}", path.display())
        });
        let expected = render_typescript_wire_kinds();
        assert_eq!(
            actual, expected,
            "src/workbench/protocol-wire.generated.ts is out of sync with server/src/workbench/protocol.rs"
        );
    }
}
