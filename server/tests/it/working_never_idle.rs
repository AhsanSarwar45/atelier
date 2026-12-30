//! A chat whose agent is at work must never read idle, whoever began the work
//! and however the turn before it ended. A chat whose agent is done must.
//!
//! The real app runs with a scripted agent, `fixtures/scripted-turns/agent`,
//! whose file explains the words of a script. The orders are those the real
//! CLIs sent on 2026-12-30 (Claude 2.1.358, Codex 0.180.0) unless the case
//! says otherwise. The state is read where the sidebar reads it, ten times a
//! second, for longer than it takes the app to look at every chat once.
use crate::agy_app::{app_from, App};
use atelier::workbench::status::is_mid_turn;
use futures::future::join_all;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};
use tokio::time::sleep;

const WATCHED: Duration = Duration::from_secs(8);
const SOON: Duration = Duration::from_secs(30);

/// The app with the scripted agent as every provider's.
async fn app() -> App {
    let agent = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/scripted-turns/agent");
    // `app_from` names its own agent for the program it starts, so the scripted
    // one is named by the program started before the app.
    let mut program = Command::new("env");
    program
        .args(["ATELIER_ACP_CLAUDE_PATH", "ATELIER_ACP_CODEX_PATH"].map(|name| format!("{name}={agent}")))
        .arg(env!("CARGO_BIN_EXE_atelier"))
        .arg("run")
        .arg("--no-browser");
    app_from(program, |_, _| {}).await.expect("the app says Ready.")
}

/// A chat whose agent plays a script.
struct Scripted<'a> {
    app: &'a App,
    id: String,
    /// The folder the agent and the test wait for each other in.
    dir: PathBuf,
    name: String,
}

impl<'a> Scripted<'a> {
    async fn start(app: &'a App, provider: &str, steps: &str) -> Self {
        let made = app.command(app.start_command(json!({"provider": provider}))).await;
        let id = made["id"].as_str().unwrap_or_else(|| panic!("no chat id in {made}")).to_string();
        let dir = app.root.join("scripts").join(&id);
        std::fs::create_dir_all(&dir).unwrap();
        let chat = Self { app, id, dir, name: format!("{provider}, {steps}") };
        chat.play(steps).await;
        chat
    }

    /// Hands a script to an agent that has none yet.
    async fn play(&self, steps: &str) {
        let script = format!(r#"{{"dir":"{}","steps":"{steps}"}}"#, self.dir.display());
        self.app.command(json!({"type": "prompt.send", "sessionId": self.id, "text": script})).await;
    }

    /// A message from another chat, which joins the running turn. The user's
    /// own would end it.
    async fn hears_from_another_chat(&self) {
        let other = self.app.command(self.app.start_command(json!({"provider": "claude"}))).await;
        let sent = self.app.post("/api/workbench/team", json!({"action": "send", "session": other["id"], "to": self.id, "text": "Go on"})).await;
        assert_eq!(sent["delivery"], "afterToolCall", "{sent}");
    }

    async fn state(&self) -> String {
        self.app.saved(&self.id).await["state"].as_str().unwrap_or_default().to_string()
    }

    fn let_go(&self, what: &str) {
        std::fs::write(self.dir.join(what), "").unwrap();
    }

    /// The agent has come to this point of its script.
    async fn agent_is(&self, what: &str) -> Result<(), String> {
        let deadline = Instant::now() + SOON;
        while !self.dir.join(what).exists() {
            if Instant::now() > deadline {
                return Err(format!("{}: the agent was never {what}", self.name));
            }
            sleep(Duration::from_millis(20)).await;
        }
        Ok(())
    }

    async fn becomes(&self, state: &str) -> Result<(), String> {
        let deadline = Instant::now() + SOON;
        loop {
            let now = self.state().await;
            if now == state {
                return Ok(());
            }
            if Instant::now() > deadline {
                return Err(format!("{}: still reads {now}, not {state}", self.name));
            }
            sleep(Duration::from_millis(50)).await;
        }
    }

    /// Stops reading as at work, and stays that way.
    async fn comes_to_rest(&self, when: &str) -> Result<(), String> {
        let deadline = Instant::now() + SOON;
        while is_mid_turn(&self.state().await) {
            if Instant::now() > deadline {
                return Err(format!("{}: still at work {when}", self.name));
            }
            sleep(Duration::from_millis(50)).await;
        }
        self.keeps(Duration::from_secs(6), |state| !is_mid_turn(state), when).await
    }

    /// Reads only such states for all this time.
    async fn keeps(&self, during: Duration, right: impl Fn(&str) -> bool, when: &str) -> Result<(), String> {
        let deadline = Instant::now() + during;
        let mut samples = 0;
        let mut wrong = BTreeMap::<String, u32>::new();
        while Instant::now() < deadline {
            samples += 1;
            let now = self.state().await;
            if !right(&now) {
                *wrong.entry(now).or_default() += 1;
            }
            sleep(Duration::from_millis(100)).await;
        }
        let read = wrong.iter().map(|(state, times)| format!("read {state} in {times} of {samples} samples")).collect::<Vec<_>>();
        if read.is_empty() { Ok(()) } else { Err(format!("{}: {} {when}", self.name, read.join(", "))) }
    }
}

/// Plays a script up to the work named last in it, watches the chat while that
/// work runs, and lets it end.
async fn reads_working(app: &App, provider: &str, steps: &str) -> Result<(), String> {
    let chat = Scripted::start(app, provider, steps).await;
    let has = |step: &str| steps.split(' ').any(|one| one == step);
    if has("message") {
        chat.agent_is("waiting").await?;
        chat.hears_from_another_chat().await;
    }
    if has("wake") {
        chat.agent_is("waiting").await?;
        chat.becomes("idle").await?;
        chat.let_go("wake");
    }
    chat.agent_is("working").await?;
    // The app has yet to hear what its agent just said.
    sleep(Duration::from_secs(1)).await;
    chat.keeps(WATCHED, is_mid_turn, "while its agent worked").await?;
    if has("tool") && !app.drawn(&chat.id).await["items"].to_string().contains("scripted command") {
        return Err(format!("{}: the chat never showed the command", chat.name));
    }
    chat.let_go("finish");
    chat.becomes("idle").await
}

/// Runs every case at once and says all that went wrong.
async fn all<T: AsyncFn(&App, &str, &str) -> Result<(), String>>(cases: &[(&str, &str)], holds: T) {
    let app = app().await;
    let wrong: Vec<String> = join_all(cases.iter().map(|(provider, steps)| holds(&app, provider, steps))).await.into_iter().filter_map(Result::err).collect();
    assert!(wrong.is_empty(), "\n{}\n", wrong.join("\n"));
}

/// Something waits in the CLI when a turn ends, such as a background command
/// that finished during the last sentence or a Stop hook. The CLI answers the
/// prompt and goes straight on: it says neither `idle` nor a new `running`.
#[tokio::test(flavor = "multi_thread")]
async fn a_follow_up_that_begins_at_once_reads_working() {
    all(&[
        ("claude", "running text answer text tool finish text idle"),
        ("claude", "running text answer think text tool finish text idle"),
    ], reads_working).await;
}

/// A message from another chat goes into a turn that has just ended. Where the
/// answer to the first prompt comes late, the server was short of time: a task
/// of its own hands that answer over, so what the agent said after it can be
/// heard first.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_meets_a_finished_turn_reads_working() {
    all(&[
        ("claude", "running text message answer idle started running think tool finish idle"),
        ("claude", "running text message idle started running answer think tool finish idle"),
        ("claude", "running text message idle started running tool answer finish idle"),
        ("codex", "running text message idle answer started running think tool finish idle"),
        ("codex", "running text message idle started running answer think tool finish idle"),
    ], reads_working).await;
}

/// A background command ends, or Codex pursues a goal, long after the answer.
/// In the last two cases the agent does not say that it is at work: no CLI was
/// seen to do that, and the running command must be enough.
#[tokio::test(flavor = "multi_thread")]
async fn work_the_agent_starts_itself_reads_working() {
    all(&[
        ("claude", "running text answer idle wake running think tool finish idle"),
        ("codex", "running text idle answer wake running think tool finish idle"),
        ("claude", "text answer wake tool finish"),
        ("codex", "text answer wake tool finish"),
    ], reads_working).await;
}

/// The reply is written and on disk, and the user's Stop hooks still run. They
/// can send the agent back to work, so the CLI answers only after them.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_with_a_slow_stop_hook_reads_working() {
    all(&[("claude", "running text record finish answer idle")], reads_working).await;
}

/// The message began a turn that failed. Without an answer to the message
/// itself, nothing tells the chat.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_meets_a_finished_turn_reports_its_failure() {
    all(&[("claude", "running text message answer idle started running fail idle")], async |app: &App, provider: &str, steps: &str| {
        let chat = Scripted::start(app, provider, steps).await;
        chat.agent_is("waiting").await?;
        chat.hears_from_another_chat().await;
        chat.becomes("errored").await?;
        chat.keeps(Duration::from_secs(3), |state| state == "errored", "after its turn failed").await
    }).await;
}

/// Every way a turn was seen to end, the end of a turn that the agent said
/// nothing about, and one whose last `idle` was lost. What an agent may send
/// at any time does not make it look at work again.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_is_done_reads_idle() {
    all(&[
        ("claude", "running text tool finish answer idle metadata"),
        ("claude", "running text tool finish idle answer metadata"),
        ("codex", "running text tool finish idle answer metadata"),
        ("codex", "running tool finish answer idle metadata"),
        ("codex", "text answer metadata"),
        ("claude", "text tool finish answer metadata"),
        ("claude", "running text tool finish record answer metadata"),
    ], async |app: &App, provider: &str, steps: &str| {
        let chat = Scripted::start(app, provider, steps).await;
        chat.let_go("finish");
        chat.becomes("idle").await?;
        chat.keeps(Duration::from_secs(6), |state| state == "idle", "after its agent was done").await
    }).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_turn_stays_failed() {
    all(&[("claude", "running text fail idle metadata"), ("claude", "text fail metadata")], async |app: &App, provider: &str, steps: &str| {
        let chat = Scripted::start(app, provider, steps).await;
        chat.becomes("errored").await?;
        chat.keeps(Duration::from_secs(6), |state| state == "errored", "after its turn failed").await
    }).await;
}

const STOPPED: [(&str, &str); 5] = [
    ("claude", "running text tool finish"),
    ("claude", "running text answer text tool finish"),
    ("claude", "text tool finish"),
    ("codex", "running text tool finish"),
    ("codex", "running text idle answer running text tool finish"),
];

/// The last words of a stopped agent, and the end of its command, arrive after
/// the answer. They are not new work.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_agent_does_not_look_at_work_again() {
    all(&STOPPED, async |app: &App, provider: &str, steps: &str| {
        let chat = Scripted::start(app, provider, steps).await;
        chat.agent_is("working").await?;
        chat.app.command(json!({"type": "session.interrupt", "sessionId": chat.id})).await;
        chat.comes_to_rest("after the user stopped it").await
    }).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_chat_stays_stopped() {
    all(&STOPPED, async |app: &App, provider: &str, steps: &str| {
        let chat = Scripted::start(app, provider, steps).await;
        chat.agent_is("working").await?;
        chat.app.command(json!({"type": "session.stop", "sessionId": chat.id})).await;
        chat.becomes("stopped").await?;
        chat.keeps(Duration::from_secs(6), |state| state == "stopped", "after the user stopped it").await
    }).await;
}

/// The last thing a dead agent said is that it was at work. The chat says it is
/// over all the same, and the next message gets a new agent.
async fn ends_with_its_agent(app: &App, provider: &str, steps: &str) -> Result<(), String> {
    let chat = Scripted::start(app, provider, steps).await;
    chat.agent_is("working").await?;
    chat.comes_to_rest("after its agent died").await?;
    chat.play("text answer").await;
    chat.becomes("idle").await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dead_agent_does_not_look_at_work() {
    all(&[
        ("claude", "running text tool think exit"),
        ("claude", "running text answer text tool think exit"),
        ("codex", "running text tool think exit"),
        ("codex", "running text idle answer running tool think exit"),
    ], ends_with_its_agent).await;
}

/// The agent is the provider's program, and an adapter outlives it. Neither
/// adapter tells the app when that program dies while no message is open, and
/// Codex's does not tell it at any time.
#[tokio::test(flavor = "multi_thread")]
async fn a_dead_program_does_not_look_at_work() {
    all(&[
        ("claude", "running text answer idle running tool think killed"),
        ("claude", "running text answer text tool think killed"),
        ("codex", "running text tool think killed"),
        ("codex", "running text idle answer running tool think killed"),
    ], ends_with_its_agent).await;
}

async fn reads_working_after_a_message(app: &App, provider: &str, steps: &str) -> Result<(), String> {
    let chat = Scripted::start(app, provider, steps).await;
    chat.agent_is("working").await?;
    sleep(Duration::from_secs(1)).await;
    chat.hears_from_another_chat().await;
    chat.keeps(WATCHED, is_mid_turn, "while its agent worked").await?;
    chat.let_go("finish");
    chat.becomes("idle").await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_during_a_command_joins_the_turn() {
    all(&[("claude", "running text tool finish answer idle"), ("codex", "running text tool finish idle answer")], reads_working_after_a_message).await;
}

/// The message arrives during work that no message asked for. It must not take
/// that work for its own: the work goes on, and ends when the agent says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_during_work_the_agent_started_reads_working() {
    all(&[
        ("claude", "running text answer idle running text tool finish answer idle"),
        ("codex", "running text idle answer running text tool finish idle"),
    ], reads_working_after_a_message).await;
}
