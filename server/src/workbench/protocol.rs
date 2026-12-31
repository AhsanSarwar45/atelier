//! Lossless Rust envelopes for the existing workbench wire protocol.
//!
//! The discriminator is typed so an unknown command, event, or app-wide frame
//! is refused at the Rust boundary. Payload fields stay in a JSON map during
//! the incremental port: this preserves old records byte-for-byte in meaning
//! and lets each vertical slice replace its map with a typed payload without
//! changing the browser contract all at once.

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
    };
}

wire_kinds!(CommandKind {
    AgentFilesList => "agent-files.list",
    AgentFilesRead => "agent-files.read",
    AgentFilesWrite => "agent-files.write",
    AgentFilesDelete => "agent-files.delete",
    McpCatalogue => "mcp.catalogue",
    McpDetail => "mcp.detail",
    McpAddFromCatalogue => "mcp.add-from-catalogue",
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
}

/// One durable event in a chat's append-only event stream.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Event {
    #[serde(rename = "type")]
    pub kind: EventKind,
    #[serde(flatten)]
    pub fields: Map<String, Value>,
}

/// One frame sent on the app-wide live stream.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct WatchFrame {
    pub kind: WatchFrameKind,
    #[serde(flatten)]
    pub fields: Map<String, Value>,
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
}
