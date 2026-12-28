//! A question outlives the agent that asked it. It stays open until the user
//! answers it or sends the chat something else, whatever became of the agent's
//! own wait: Stop, Interrupt and Close end the wait, and so does an agent whose
//! process ended. An answer nothing waits for any more goes as a message, which
//! wakes the chat as any other message does.
//!
//! A question for a secret is the exception. A secret is never sent as a
//! message, so that question closes with its agent, as permissions and plans do.
use super::*;
use crate::workbench::protocol::EventKind;
use tokio::sync::Mutex;

/// The chats an answer is being given to. Answers to one chat go one after
/// another, so two at once start its agent once, and a second answer to the
/// same question finds it closed.
pub(super) type Answering = Arc<std::sync::Mutex<HashMap<String, Arc<Mutex<()>>>>>;

/// Wait until no other answer is being given to chat `session_id`.
pub(super) async fn one_at_a_time(answering: &Answering, session_id: &str) -> tokio::sync::OwnedMutexGuard<()> {
    let chat = {
        let mut chats = answering.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        chats.retain(|_, chat| Arc::strong_count(chat) > 1);
        chats.entry(session_id.to_string()).or_default().clone()
    };
    chat.lock_owned().await
}

/// Whether a question asks for a secret in any of its fields.
fn is_secret(card: &Value) -> bool {
    card["questions"].as_array().into_iter().flatten().any(|question| question["secret"] == true)
}

pub(super) fn id_of(card: &Value) -> Option<String> {
    card["id"].as_str().map(str::to_string)
}

/// Whether a message with this `from` is the user's own. One Atelier or another
/// chat sent says where it came from.
pub(super) fn is_users_own(from: &Value) -> bool {
    !from.is_object()
}

/// Whether the user is there: they wrote the message, or did what it is about
/// just now. What Atelier and other chats send by themselves can come when
/// nobody is at the computer.
pub(crate) fn is_from_the_user(from: &Value) -> bool {
    is_users_own(from) || from["byUser"] == true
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
pub(super) async fn record(database: &ChatDb, session_id: &str, events: Vec<Value>) -> Result<(), String> {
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

/// When the message `command` sends was written, in milliseconds: one that
/// waited in the queue says so (`queued_as_prompt`), any other is written now.
pub(super) fn written_at(command: &Command) -> i64 {
    command.at("writtenAt").as_i64().unwrap_or_else(|| chrono::Utc::now().timestamp_millis())
}

/// The user sent the chat something else instead of an answer: close the
/// questions, and the plans a message answers, that it had asked when that message was written, at `written_at`. One
/// asked since, about the message or while it was in the queue, stays open.
pub(super) async fn moved_on(database: &ChatDb, session_id: &str, written_at: i64) {
    let closed = async {
        let open = database.open_questions(session_id.to_string()).await?;
        let plans = plans::answered_by_message(database, session_id).await?;
        let seen = |cards: &[Value]| cards.iter()
            .filter(|card| card["askedAt"].as_i64().unwrap_or(0) <= written_at)
            .filter_map(id_of)
            .collect::<Vec<_>>();
        record(database, session_id, crate::workbench::lifecycle::abandoned_interactions([], seen(&open), seen(&plans))).await
    };
    if let Err(error) = closed.await {
        tracing::warn!(session_id, %error, "questions the user moved on from could not be closed");
    }
}

/// The chat's agent ended: close what only that agent could take an answer to.
pub(super) async fn agent_ended(database: &ChatDb, session_id: &str) -> Result<(), String> {
    let approvals = database.open_approvals(session_id.to_string()).await?;
    let of = |kind: &str| approvals.iter()
        .filter(|card| card["kind"] == kind && !plans::is_answered_by_message(card))
        .filter_map(id_of)
        .collect::<Vec<_>>();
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
        let _turn = one_at_a_time(&self.answering, session_id).await;
        if self.has_driver(session_id).await {
            match self.driver_command(command).await {
                Ok(reply) if reply["pending"] != false => return Ok(reply),
                Err(error) if self.has_driver(session_id).await => return Err(error),
                // Nothing waits for it any more, or the agent has just ended.
                Ok(_) | Err(_) => {}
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
        self.send_answer(session_id, &text, &format!("You answered: {headers}")).await?;
        record(&self.database, session_id, vec![json!({"type": "question.resolved", "requestId": request_id, "answers": answers})]).await?;
        Ok(json!({"ok": true}))
    }

    /// Send an answer nothing waits for as a message. `label` says what the
    /// user answered.
    pub(super) async fn send_answer(&self, session_id: &str, text: &str, label: &str) -> Result<(), String> {
        // One id for every attempt below, so the transcript shows it once.
        let id = uuid::Uuid::new_v4().to_string();
        let message = |kind| Command {
            kind,
            fields: serde_json::Map::from_iter([
                ("sessionId".into(), json!(session_id)),
                ("messageId".into(), json!(id)),
                ("text".into(), json!(text)),
                ("images".into(), json!([])),
                // The user's own words, so what they asked for (`Store::asks`).
                ("from".into(), json!({"kind": "answer", "label": label, "asks": true, "byUser": true})),
            ]),
        };
        // A turn already running goes on, and reads the answer after its
        // current tool call.
        let steered = self.mid_turn(session_id).await? && self.steer(&message(CommandKind::PromptSend)).await;
        if !steered {
            // The queue is sent when a turn ends. A chat whose agent has ended
            // has no turn to end, so its agent is started again.
            let kind = if self.turn_goes_on(session_id).await? { CommandKind::PromptQueue } else { CommandKind::PromptSend };
            Box::pin(self.execute(&message(kind))).await?;
        }
        Ok(())
    }

    /// Whether the chat's turn goes on after its agent refused a message. An
    /// agent refuses one its turn cannot take, and also when its process is
    /// ending, which shows a moment later.
    async fn turn_goes_on(&self, session_id: &str) -> Result<bool, String> {
        for _ in 0..10 {
            if !self.mid_turn(session_id).await? {
                return Ok(false);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok(true)
    }

    /// `event` was read from the record of a chat the user is working in
    /// outside Atelier. A message they typed there, instead of an answer,
    /// closes the chat's questions as one sent from here does.
    pub(crate) async fn read_elsewhere(&self, event: &Event) {
        let field = |name: &str| event.fields.get(name).unwrap_or(&Value::Null);
        let typed = event.kind == EventKind::MessageStarted
            && field("role") == "user"
            && field("parentToolCallId").is_null()
            && is_users_own(field("from"));
        if let (true, Some(session_id)) = (typed, field("sessionId").as_str()) {
            moved_on(&self.database, session_id, crate::workbench::projection::millis(event)).await;
        }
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

    /// A chat's entry goes once no answer to it is on its way.
    #[tokio::test]
    async fn answers_to_one_chat_go_one_after_another() {
        let answering = Answering::default();
        let first = one_at_a_time(&answering, "chat").await;
        let mut second = Box::pin(one_at_a_time(&answering, "chat"));
        assert!(futures::poll!(&mut second).is_pending(), "two answers to one chat went at once");
        drop(one_at_a_time(&answering, "another").await);
        drop(first);
        drop(second.await);
        drop(one_at_a_time(&answering, "third").await);
        assert_eq!(answering.lock().unwrap().keys().collect::<Vec<_>>(), ["third"]);
    }
}
