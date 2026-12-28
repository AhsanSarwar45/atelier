//! A plan some agents end their turn with, and wait for the user's next message
//! about. Its card is answered like a question nothing waits for: approving it
//! and asking for changes each send a message.
use super::questions::{one_at_a_time, record};
use super::*;
use crate::provider_cli::about::ModeBy;
use crate::workbench::acp::plans::PlanAnswer;

pub(super) fn is_answered_by_message(card: &Value) -> bool {
    card["asMessage"] == true
}

/// The chat's open plans that a message answers.
pub(super) async fn answered_by_message(database: &ChatDb, session_id: &str) -> Result<Vec<Value>, String> {
    let mut cards = database.open_approvals(session_id.to_string()).await?;
    cards.retain(is_answered_by_message);
    Ok(cards)
}

impl WorkbenchRegistry {
    /// Give the chat the user's answer to its plan: to the agent that waits for
    /// it, or as a message to one that ended its turn with the plan.
    pub(super) async fn answer_plan(&self, command: &Command) -> Result<Value, String> {
        let session_id = Self::field(command, "sessionId")?;
        let proposal_id = Self::field(command, "proposalId")?;
        let turn = one_at_a_time(&self.answering, session_id).await;
        if !answered_by_message(&self.database, session_id).await?.iter().any(|card| card["id"] == proposal_id) {
            drop(turn);
            return self.driver_command(command).await;
        }
        let answer = PlanAnswer::of(command)?;
        let session = self.database.get_session(session_id.to_string()).await?.ok_or("This chat no longer exists.")?;
        let cli = provider_cli::find(&ProviderId::stored(&session.provider))?;
        let by_message = cli.controls().plan_by_message.or_refuse()?;
        match &answer {
            PlanAnswer::Approved => {
                let planning = session.permission_mode == by_message.mode;
                if planning {
                    let account = self.profiles.chat_dir(&session.provider, session.profile.as_deref());
                    let mode = mode_after_the_plan(cli, &account, Path::new(&session.project_path), by_message.mode);
                    self.set_mode(session_id, &mode).await?;
                }
                if let Err(error) = self.send_answer(session_id, by_message.approved, "You approved the plan").await {
                    // The plan is still open, so the chat is still planning.
                    if planning {
                        self.set_mode(session_id, by_message.mode).await?;
                    }
                    return Err(error);
                }
            }
            PlanAnswer::Changes(changes) => self.send_answer(session_id, changes, "You asked for changes to the plan").await?,
        }
        record(&self.database, session_id, vec![json!({
            "type": "plan.resolved", "proposalId": proposal_id, "status": answer.status(),
            "actionId": answer.action(), "feedback": answer.feedback(),
        })]).await?;
        Ok(json!({"ok": true}))
    }

    async fn set_mode(&self, session_id: &str, mode: &str) -> Result<(), String> {
        let command = Command {
            kind: CommandKind::SessionMode,
            fields: serde_json::Map::from_iter([("sessionId".into(), json!(session_id)), ("mode".into(), json!(mode))]),
        };
        Box::pin(self.execute(&command)).await.map(|_| ())
    }
}

/// The mode an approved plan is carried out in: the one new chats of this
/// account start in, unless that is the planning mode too or takes a restart.
fn mode_after_the_plan(cli: &dyn CliAdapter, account: &Path, project: &Path, planning: &str) -> String {
    let modes = cli.modes();
    cli.defaults().yes()
        .and_then(|defaults| defaults.for_chat(account, project).permission_mode)
        .filter(|mode| mode != planning)
        .filter(|mode| modes.find(mode).is_some_and(|mode| matches!(mode.by, ModeBy::Request(_))))
        .unwrap_or_else(|| modes.start.to_string())
}
