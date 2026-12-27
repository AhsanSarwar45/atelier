//! A question outlives the agent that asked it. It stays open until the user
//! answers it or sends the chat something else, whatever became of the agent's
//! own wait: Stop, Interrupt and Close end the wait, and so does an agent whose
//! process ended. An answer nothing waits for any more goes as a message, which
//! wakes the chat as any other message does.
//!
//! A question for a secret is the exception. A secret is never sent as a
//! message, so that question closes with its agent, as permissions and plans do.
use super::*;
use std::collections::HashSet;

/// The questions whose answers are on their way, by chat and request, so an
/// answer given twice at once is sent once.
pub(super) type Answering = Arc<std::sync::Mutex<HashSet<(String, String)>>>;

/// Holds one question's place in `Answering` until its answer is sent.
struct AnswerLease(Answering, (String, String));

impl AnswerLease {
    fn take(answering: &Answering, session_id: &str, request_id: &str) -> Result<Self, String> {
        let key = (session_id.to_string(), request_id.to_string());
        if !answering.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(key.clone()) {
            return Err("An answer to this question is already being sent.".into());
        }
        Ok(Self(answering.clone(), key))
    }
}

impl Drop for AnswerLease {
    fn drop(&mut self) {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(&self.1);
    }
}

/// Whether a question asks for a secret in any of its fields.
fn is_secret(card: &Value) -> bool {
    card["questions"].as_array().into_iter().flatten().any(|question| question["secret"] == true)
}

fn id_of(card: &Value) -> Option<String> {
    card["id"].as_str().map(str::to_string)
}

/// Whether a message with this `from` is the user's own. One Atelier or another
/// chat sent says where it came from.
pub(super) fn is_users_own(from: &Value) -> bool {
    !from.is_object()
}

/// The answers to `card` as the message that carries them, and the headers of
/// the questions answered. `None` when nothing was answered.
fn answers_as_message(card: &Value, answers: &[Value]) -> Option<(String, String)> {
    let mut headers = Vec::new();
    let mut paragraphs = Vec::new();
    for question in card["questions"].as_array().into_iter().flatten() {
        let Some(answer) = answers.iter().find(|answer| answer["questionId"] == question["id"]) else { continue };
        let written = |field: &str| answer[field].as_str().map(str::trim).filter(|text| !text.is_empty());
        let label = |id: &Value| {
            question["options"].as_array().into_iter().flatten()
                .find(|option| &option["id"] == id)
                .and_then(|option| option["label"].as_str())
                .or_else(|| id.as_str())
                .map(str::to_string)
        };
        // What a waiting agent is given (`acp::client::with_choices_written`):
        // written text goes after the choices where several answers are taken,
        // and replaces the choice elsewhere.
        let custom = written("customText").map(str::to_string);
        let choices = answer["optionIds"].as_array().into_iter().flatten().filter_map(label);
        let given = choices
            .filter(|_| custom.is_none() || question["selection"] == "multiple")
            .chain(custom.clone())
            .collect::<Vec<_>>()
            .join(", ");
        let note = written("note");
        if given.is_empty() && note.is_none() {
            continue;
        }
        let named = |field: &str| question[field].as_str().map(str::trim).filter(|text| !text.is_empty());
        let prompt = named("prompt");
        let header = named("header").or(prompt).unwrap_or("Question");
        let mut lines = Vec::new();
        // The question in full, for an agent whose context no longer holds it.
        lines.extend(prompt.filter(|prompt| *prompt != header).map(str::to_string));
        lines.push(format!("{header}: {}", if given.is_empty() { "No choice" } else { given.as_str() }));
        lines.extend(note.map(|note| format!("Note: {note}")));
        headers.push(header.to_string());
        paragraphs.push(lines.join("\n"));
    }
    if headers.is_empty() {
        return None;
    }
    let lead = if headers.len() == 1 { "My answer to your question:" } else { "My answers to your questions:" };
    Some((format!("{lead}\n\n{}", paragraphs.join("\n\n")), headers.join(", ")))
}

/// Record events for one chat, stamped as they are written.
async fn record(database: &ChatDb, session_id: &str, events: Vec<Value>) -> Result<(), String> {
    if events.is_empty() {
        return Ok(());
    }
    let at = chrono::Utc::now().to_rfc3339();
    let events = events
        .into_iter()
        .map(|mut event| {
            event["sessionId"] = json!(session_id);
            event["seq"] = json!(0);
            event["at"] = json!(at);
            serde_json::from_value(event).map_err(|error| error.to_string())
        })
        .collect::<Result<Vec<Event>, String>>()?;
    database.append_many(events).await.map(|_| ())
}

/// The questions chat `session_id` has open, to close once the user's own
/// message has reached its agent (`moved_on`). Read before the message goes,
/// so a question the agent asks about it stays open.
pub(super) async fn asked_before(database: &ChatDb, session_id: &str) -> Vec<String> {
    match database.open_questions(session_id.to_string()).await {
        Ok(cards) => cards.iter().filter_map(id_of).collect(),
        Err(error) => {
            tracing::warn!(session_id, %error, "a chat's open questions could not be read");
            Vec::new()
        }
    }
}

/// The user sent the chat something else instead of an answer: close the
/// questions `asked` before it that are still open.
pub(super) async fn moved_on(database: &ChatDb, session_id: &str, asked: Vec<String>) {
    if asked.is_empty() {
        return;
    }
    let mut open = asked_before(database, session_id).await;
    open.retain(|id| asked.contains(id));
    let closed = crate::workbench::lifecycle::abandoned_interactions([], open, []);
    if let Err(error) = record(database, session_id, closed).await {
        tracing::warn!(session_id, %error, "questions the user moved on from could not be closed");
    }
}

/// The chat's agent ended: close what only that agent could take an answer to.
pub(super) async fn agent_ended(database: &ChatDb, session_id: &str) -> Result<(), String> {
    let approvals = database.open_approvals(session_id.to_string()).await?;
    let of = |kind: &str| approvals.iter().filter(|card| card["kind"] == kind).filter_map(id_of).collect::<Vec<_>>();
    let questions = database.open_questions(session_id.to_string()).await?;
    let secrets = questions.iter().filter(|card| is_secret(card)).filter_map(id_of).collect::<Vec<_>>();
    record(database, session_id, crate::workbench::lifecycle::abandoned_interactions(of("ask"), secrets, of("plan"))).await
}

impl WorkbenchRegistry {
    /// Give the chat the user's answer to a question it asked: to its agent
    /// while that waits for it, and otherwise as a message. The question stays
    /// open when the message cannot be sent.
    pub(super) async fn answer_question(&self, command: &Command) -> Result<Value, String> {
        let session_id = Self::field(command, "sessionId")?;
        let request_id = Self::field(command, "requestId")?;
        let _lease = AnswerLease::take(&self.answering, session_id, request_id)?;
        if self.has_driver(session_id).await {
            let reply = self.driver_command(command).await?;
            if reply["pending"] != false {
                return Ok(reply);
            }
        }
        let card = self
            .database
            .open_questions(session_id.to_string())
            .await?
            .into_iter()
            .find(|card| card["id"] == request_id)
            .ok_or("This question is closed.")?;
        if is_secret(&card) {
            return Err("The agent that asked for this has stopped. A secret is not sent as a message.".into());
        }
        let answers = command.at("response")["answers"].as_array().cloned().unwrap_or_default();
        let (text, headers) = answers_as_message(&card, &answers).ok_or("Answer the question first.")?;
        let message = |kind| Command {
            kind,
            fields: serde_json::Map::from_iter([
                ("sessionId".into(), json!(session_id)),
                ("text".into(), json!(text)),
                ("images".into(), json!([])),
                // The user's own words, so what they asked for (`Store::asks`).
                ("from".into(), json!({"kind": "answer", "label": format!("You answered: {headers}"), "asks": true})),
            ]),
        };
        // A turn already running goes on, and reads the answer after its
        // current tool call.
        if self.mid_turn(session_id).await? {
            if !self.steer(&message(CommandKind::PromptSend)).await {
                Box::pin(self.execute(&message(CommandKind::PromptQueue))).await?;
            }
        } else {
            Box::pin(self.execute(&message(CommandKind::PromptSend))).await?;
        }
        record(&self.database, session_id, vec![json!({"type": "question.resolved", "requestId": request_id, "answers": answers})]).await?;
        Ok(json!({"ok": true}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> Value {
        json!({"questions": [
            {"id": "db", "header": "Database", "prompt": "Which database?", "options": [{"id": "pg", "label": "Postgres"}]},
            {"id": "checks", "header": "", "prompt": "Which checks?", "options": [{"id": "unit", "label": "Unit tests"}]},
        ]})
    }

    #[test]
    fn an_answer_names_its_question_and_its_choices() {
        let (text, headers) = answers_as_message(&card(), &[
            json!({"questionId": "db", "optionIds": ["pg"]}),
            json!({"questionId": "checks", "optionIds": ["unit"], "customText": " Lint only ", "note": "Once"}),
        ]).unwrap();
        assert_eq!(text, "My answers to your questions:\n\nWhich database?\nDatabase: Postgres\n\nWhich checks?: Lint only\nNote: Once");
        assert_eq!(headers, "Database, Which checks?");
    }

    #[test]
    fn a_written_answer_goes_after_the_choices_where_several_are_taken() {
        let mut card = card();
        card["questions"][1]["selection"] = json!("multiple");
        let (text, _) = answers_as_message(&card, &[json!({"questionId": "checks", "optionIds": ["unit"], "customText": "Lint"})]).unwrap();
        assert_eq!(text, "My answer to your question:\n\nWhich checks?: Unit tests, Lint");
    }

    #[test]
    fn a_question_left_blank_is_not_in_the_message() {
        let (text, headers) = answers_as_message(&card(), &[
            json!({"questionId": "db", "optionIds": ["pg"]}),
            json!({"questionId": "checks", "optionIds": [], "customText": "  "}),
        ]).unwrap();
        assert_eq!((text.as_str(), headers.as_str()), ("My answer to your question:\n\nWhich database?\nDatabase: Postgres", "Database"));
        assert!(answers_as_message(&card(), &[json!({"questionId": "db", "optionIds": []})]).is_none());
        assert!(answers_as_message(&card(), &[]).is_none());
    }

    /// Two windows answer at once: one message is sent, not two.
    #[test]
    fn an_answer_on_its_way_refuses_a_second_one() {
        let answering = Answering::default();
        let first = AnswerLease::take(&answering, "chat", "question-1").unwrap();
        assert!(AnswerLease::take(&answering, "chat", "question-1").is_err());
        assert!(AnswerLease::take(&answering, "chat", "question-2").is_ok());
        drop(first);
        assert!(AnswerLease::take(&answering, "chat", "question-1").is_ok());
    }
}
