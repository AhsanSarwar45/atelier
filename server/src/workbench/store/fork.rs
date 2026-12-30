//! A chat's transcript copied into a new chat, up to one point of it.
//!
//! The copy is Atelier's own rows, so a fork is the same for every provider,
//! needs nothing of the source's agent and outlives the source. What belongs
//! to the source alone stays with it: its queued messages, its notices, what
//! waits for the user, and what it spent.

use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use super::{agent_is_finished, json_error, Session, Store, ANSWERED_BY_MESSAGE, OPEN_ASK, OPEN_PLAN, OPEN_QUESTION, TRANSCRIPT_FOLD_VERSION};
use crate::provider_cli::lines::COMPACTED;

const STOPPED: &str = "This tool call had not finished when the chat was forked.";
/// The items the conversation is made of; a notice after the last of them is
/// not something the provider's conversation has more of.
const CONVERSATION: &str = "substr(item_key, 1, instr(item_key, ':')) IN ('message:','thinking:','tool:','ask:','question:','plan:')";
/// Newer than every version of a provider's record reader, so the copy is never
/// replaced by what the provider keeps of the fork.
const NEVER_READ_AGAIN: i64 = i64::MAX;

/// Where a chat is forked: after the item at `position`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForkPoint {
    pub position: i64,
    /// Nothing was said or done after it.
    pub at_end: bool,
    /// Nothing was said or done before it.
    pub empty: bool,
}

impl Store {
    /// The point a fork from message `at` is made at: after a reply, before a
    /// message of the user, which is theirs to write anew. The end of the chat
    /// without `at`. None when the chat has no such message.
    pub fn fork_point(&self, session_id: &str, at: Option<&str>) -> rusqlite::Result<Option<ForkPoint>> {
        let position = match at {
            None => self.connection.query_row(
                "SELECT COALESCE(MAX(position),0) FROM transcript_item WHERE session_id=?1",
                [session_id],
                |row| row.get(0),
            )?,
            Some(message) => {
                let found: Option<(i64, bool)> = self
                    .connection
                    .query_row(
                        "SELECT position, json_extract(json,'$.role')='user' FROM transcript_item
                          WHERE session_id=?1 AND item_key='message:'||?2 AND parent_id IS NULL",
                        params![session_id, message],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?;
                match found {
                    Some((position, users)) => position - i64::from(users),
                    None => return Ok(None),
                }
            }
        };
        self.fork_point_at(session_id, position).map(Some)
    }

    /// The point after `position`, as the chat is now.
    pub fn fork_point_at(&self, session_id: &str, position: i64) -> rusqlite::Result<ForkPoint> {
        let any = |side: &str| {
            self.connection.query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM transcript_item WHERE session_id=?1 AND position{side}?2 AND {CONVERSATION})"),
                params![session_id, position],
                |row| row.get::<_, bool>(0),
            )
        };
        Ok(ForkPoint { position, at_end: !any(">")?, empty: !any("<=")? })
    }

    /// Create `fork` with the transcript of `source` up to `point`, all of it or
    /// nothing. A fork without the provider's conversation (`external_id`) keeps
    /// its past for its agent's first message.
    pub fn fork_session(&self, source: &Session, fork: &Session, point: ForkPoint) -> rusqlite::Result<()> {
        self.store_grown_now()?;
        self.begin_event_batch()?;
        let made = self.copy_transcript(source, fork, point);
        match made {
            Ok(()) => self.commit_event_batch(),
            Err(error) => {
                self.rollback_event_batch();
                Err(error)
            }
        }
    }

    fn copy_transcript(&self, source: &Session, fork: &Session, point: ForkPoint) -> rusqlite::Result<()> {
        let (from, to) = (source.id.as_str(), fork.id.as_str());
        let connection = &self.connection;
        self.create_session(fork)?;
        connection.execute(
            "UPDATE session SET named_by_owner=?2, imported_at=?3, imported_recipe=?4 WHERE id=?1",
            params![to, fork.named_by_owner, fork.created_at, NEVER_READ_AGAIN],
        )?;
        connection.execute(
            &format!(
                "INSERT INTO transcript_item (session_id,item_key,position,updated_seq,visible,json)
                 SELECT ?2, item_key, position, 1, visible, json FROM transcript_item
                  WHERE session_id=?1 AND position<=?3 AND NOT ({OPEN_ASK})"
            ),
            params![from, to, point.position],
        )?;
        self.finish_copied_items(from, to)?;
        connection.execute(
            "INSERT INTO message (session_id, message_id, role, text, at)
             SELECT ?2, message_id, role, text, at FROM message
              WHERE session_id=?1 AND EXISTS (SELECT 1 FROM transcript_item
                WHERE session_id=?2 AND item_key='message:'||message.message_id)
              ORDER BY rowid",
            params![from, to],
        )?;
        self.copy_tool_details(source, fork)?;
        self.copy_agents(from, to, point)?;
        self.copy_choices(source, fork)?;
        self.count_copied(to)?;
        if fork.external_id.is_none() {
            let past = super::super::handoff::of(self, to)?;
            if !past.is_empty() {
                self.save_account_handoff(to, &past)?;
            }
        }
        Ok(())
    }

    /// Bring the copied items to rest: the text that was still arriving is
    /// added, and what had not finished is stopped, as no agent works on it.
    fn finish_copied_items(&self, from: &str, to: &str) -> rusqlite::Result<()> {
        let connection = &self.connection;
        let mut arriving = connection.prepare("SELECT item_key, text FROM pending_delta WHERE session_id=?1 ORDER BY seq")?;
        let arriving = arriving
            .query_map([from], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (key, text) in arriving {
            connection
                .prepare_cached(
                    "UPDATE transcript_item SET json=json_set(json,'$.text',COALESCE(json_extract(json,'$.text'),'')||?3)
                      WHERE session_id=?1 AND item_key=?2",
                )?
                .execute(params![to, key, text])?;
        }
        connection.execute(
            "UPDATE transcript_item SET json=json_set(json,'$.done',json('true'))
              WHERE session_id=?1 AND json_extract(json,'$.done')=0",
            [to],
        )?;
        const UNFINISHED: &str = "session_id=?1 AND item_key>='tool:' AND item_key<'tool;'
            AND json_extract(json,'$.status') IN ('running','pending')";
        connection.execute(
            &format!(
                "UPDATE transcript_item SET json=json_set(json,'$.output',?2)
                  WHERE {UNFINISHED} AND COALESCE(json_type(json,'$.output'),'null')='null'"
            ),
            params![to, STOPPED],
        )?;
        connection.execute(
            &format!("UPDATE transcript_item SET json=json_set(json,'$.status','failed','$.endedAt',?2) WHERE {UNFINISHED}"),
            params![to, chrono::Utc::now().timestamp_millis()],
        )?;
        connection.execute(
            &format!("UPDATE transcript_item SET json=json_set(json,'$.unanswered',json('true')) WHERE session_id=?1 AND {OPEN_QUESTION}"),
            [to],
        )?;
        connection.execute(
            &format!(
                "UPDATE transcript_item SET json=json_set(json,'$.status','dismissed')
                  WHERE session_id=?1 AND {OPEN_PLAN} AND NOT {ANSWERED_BY_MESSAGE}"
            ),
            [to],
        )?;
        Ok(())
    }

    /// The whole input, output and change of each copied call. Another
    /// provider's reader would not know the source's older rows, so those are
    /// written as they read now.
    fn copy_tool_details(&self, source: &Session, fork: &Session) -> rusqlite::Result<()> {
        let (from, to) = (source.id.as_str(), fork.id.as_str());
        self.connection.execute(
            "INSERT INTO tool_detail (session_id, tool_call_id, input, output, diff)
             SELECT ?2, tool_call_id, input, output, diff FROM tool_detail
              WHERE session_id=?1 AND EXISTS (SELECT 1 FROM transcript_item
                WHERE session_id=?2 AND item_key='tool:'||tool_detail.tool_call_id)",
            params![from, to],
        )?;
        if source.provider == fork.provider {
            return Ok(());
        }
        let calls = self
            .connection
            .prepare("SELECT tool_call_id FROM tool_detail WHERE session_id=?1 AND input IS NOT NULL")?
            .query_map([to], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for call in calls {
            if let Some(whole) = self.tool_details(from, &call)? {
                self.connection
                    .prepare_cached("UPDATE tool_detail SET input=?3 WHERE session_id=?1 AND tool_call_id=?2")?
                    .execute(params![to, call, whole["input"].to_string()])?;
            }
        }
        let items = self
            .connection
            .prepare("SELECT item_key, json FROM transcript_item WHERE session_id=?1")?
            .query_map([to], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (key, json) in items {
            let was: Value = serde_json::from_str(&json).map_err(json_error)?;
            let mut item = was.clone();
            crate::provider_cli::stored(&source.provider, &mut item);
            if item != was {
                self.connection
                    .prepare_cached("UPDATE transcript_item SET json=?3 WHERE session_id=?1 AND item_key=?2")?
                    .execute(params![to, key, item.to_string()])?;
            }
        }
        Ok(())
    }

    /// The subagents the copied calls started; one still at work is stopped.
    fn copy_agents(&self, from: &str, to: &str, point: ForkPoint) -> rusqlite::Result<()> {
        let started_by: i64 = self.connection.query_row(
            "SELECT COALESCE(MAX(json_extract(json,'$.at')),0) FROM transcript_item WHERE session_id=?1",
            [to],
            |row| row.get(0),
        )?;
        let mut finished = 0;
        for mut agent in self.projected_agents_without_ensuring(from)? {
            let copied = match agent["toolCallId"].as_str() {
                Some(call) => self
                    .connection
                    .prepare_cached("SELECT 1 FROM transcript_item WHERE session_id=?1 AND item_key='tool:'||?2")?
                    .exists(params![to, call])?,
                None => point.at_end || agent["startedAt"].as_i64().unwrap_or_default() <= started_by,
            };
            if !copied {
                continue;
            }
            if !agent_is_finished(&agent) {
                agent["state"] = json!("stopped");
                agent["doing"] = Value::Null;
            }
            finished += 1;
            self.connection
                .prepare_cached("INSERT INTO transcript_agent (session_id,agent_id,tool_call_id,json) VALUES (?1,?2,?3,?4)")?
                .execute(params![to, agent["id"].as_str().unwrap_or_default(), agent["toolCallId"].as_str(), agent.to_string()])?;
        }
        self.connection.execute(
            "INSERT INTO transcript_projection
               (session_id,projected_seq,reset_seq,fold_version,event_seq,live_agents,finished_agents,subagents)
             VALUES (?1,1,0,?2,1,'[]',?3,?3)",
            params![to, TRANSCRIPT_FOLD_VERSION, finished],
        )?;
        Ok(())
    }

    /// The options the user chose for the source, which are the provider's own
    /// words, and the fork's title, which the provider's own title for the new
    /// conversation does not replace.
    fn copy_choices(&self, source: &Session, fork: &Session) -> rusqlite::Result<()> {
        let mut chosen: Vec<(String, Value)> = Vec::new();
        if source.provider == fork.provider {
            let mut pins = self.connection.prepare(
                "SELECT slot, json FROM view_event WHERE session_id=?1 AND slot>='pin:' AND slot<'pin;' AND slot<>'pin:title' ORDER BY seq",
            )?;
            let mut rows = pins.query([&source.id])?;
            while let Some(row) = rows.next()? {
                let mut event: Value = serde_json::from_str(&row.get::<_, String>(1)?).map_err(json_error)?;
                event["sessionId"] = json!(fork.id);
                // A rename sets the choices it does not make to null.
                if let Some(fields) = event.as_object_mut() {
                    fields.remove("title");
                    fields.remove("titleSource");
                }
                chosen.push((row.get(0)?, event));
            }
        }
        if let Some(title) = &fork.title {
            chosen.push((
                "pin:title".into(),
                json!({"type":"session.pinned","sessionId":fork.id,"at":fork.created_at,"permissionMode":null,"model":null,
                       "effort":null,"collaborationMode":null,"title":title,"titleSource":"user"}),
            ));
        }
        for (place, (slot, mut event)) in chosen.into_iter().enumerate() {
            let seq = place as i64 + 1;
            event["seq"] = json!(seq);
            self.connection.execute(
                "INSERT INTO view_event (session_id, slot, seq, json) VALUES (?1,?2,?3,?4)",
                params![fork.id, slot, seq, event.to_string()],
            )?;
            self.connection.execute(
                "UPDATE transcript_projection SET event_seq=MAX(event_seq,?2), projected_seq=MAX(projected_seq,?2) WHERE session_id=?1",
                params![fork.id, seq],
            )?;
        }
        Ok(())
    }

    /// The counts an event would have kept as it arrived, read off the copy.
    fn count_copied(&self, to: &str) -> rusqlite::Result<()> {
        let count = |which: &str| format!("(SELECT COUNT(*) FROM transcript_item WHERE session_id=?1 AND {which})");
        let kind = |kind: &str| format!("(item_key>='{kind}:' AND item_key<'{kind};')");
        let (message, tool, note, ask) = (kind("message"), kind("tool"), kind("note"), kind("ask"));
        let reply = format!("{message} AND json_extract(json,'$.role')='assistant'");
        self.connection.execute(
            &format!(
                "UPDATE transcript_projection SET
                   entries={}, timeline={}+subagents, tool_calls={}, turns={}, forgettings={},
                   replied_seq=EXISTS(SELECT 1 FROM transcript_item WHERE session_id=?1 AND parent_id IS NULL AND {reply})
                 WHERE session_id=?1",
                count(&format!("({message} OR {tool})")),
                count(&format!("({message} OR {tool} OR {note} OR {ask})")),
                count(&tool),
                count(&reply),
                count(&format!("{note} AND json_extract(json,'$.noteKind')='{COMPACTED}'")),
            ),
            [to],
        )?;
        // The search and storage indexes read the chats that changed.
        self.connection.execute(
            "INSERT INTO chat_change (session_id, changed) VALUES (?1, (SELECT COALESCE(MAX(changed),0)+1 FROM chat_change))
             ON CONFLICT(session_id) DO UPDATE SET changed=excluded.changed",
            [to],
        )?;
        Ok(())
    }
}
