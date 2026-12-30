//! What the usage of an account was spent on. The program does not say it, so
//! it is counted from the transcripts of the conversations: each answer of the
//! model is one request.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use chrono::{DateTime, TimeDelta, Utc};

use super::transcript::{self, Kind, Step};
use super::{calls, conversations, models, plugins, records, summaries, workflows};
use crate::provider_cli::tools::{self, Call};
use crate::provider_cli::usage::{Driving, NamedShare, UsageTrait};

const SPANS: [(&str, TimeDelta); 2] = [("day", TimeDelta::days(1)), ("week", TimeDelta::days(7))];
/// More tokens than this before the answer are a long context.
const LONG_CONTEXT: i64 = 150_000;

/// What an agent of a workflow is called. Its script gives it no type.
const OF_A_WORKFLOW: &str = "workflow";

struct Conversation {
    /// The one the user has, which this one works for, or itself.
    session: String,
    /// The type of the subagent that has it. Empty when that is not known.
    agent: Option<String>,
    /// When its first and its last step were.
    times: (DateTime<Utc>, DateTime<Utc>),
    requests: Vec<Request>,
}

struct Request {
    at: DateTime<Utc>,
    cached: bool,
    /// The tokens before the answer.
    context: i64,
    skills: BTreeSet<String>,
    plugins: BTreeSet<String>,
    servers: BTreeSet<String>,
}

/// What the requests of the last day and of the last week were for.
pub fn of(account: &Path, now: DateTime<Utc>) -> Vec<Driving> {
    let since = now - SPANS[1].1;
    let recent: Vec<(String, PathBuf)> = records::with_transcripts(account).filter(|(_, transcript)| changed(transcript).is_none_or(|at| at >= since)).collect();
    let (starters, plugins) = (starters(account, &recent), plugins::names(account));
    let conversations: Vec<Conversation> = recent.iter().filter_map(|(id, transcript)| Conversation::read(id, transcript, &starters, &plugins)).collect();
    SPANS.map(|(span, long)| driving(span, now - long, &conversations)).into()
}

fn changed(file: &Path) -> Option<DateTime<Utc>> {
    Some(file.metadata().ok()?.modified().ok()?.into())
}

/// Which conversation started another one, and as what type of subagent.
fn starters(account: &Path, recent: &[(String, PathBuf)]) -> HashMap<String, (String, String)> {
    let mut starters: HashMap<String, (String, String)> = HashMap::new();
    for (by, id) in summaries::started(account).unwrap_or_default() {
        starters.insert(id, (by, String::new()));
    }
    for (by, _) in recent {
        for id in workflows::agents(account, by) {
            starters.insert(id, (by.clone(), OF_A_WORKFLOW.into()));
        }
        for id in conversations::subagents(account, by) {
            let kind = conversations::subagent(account, by, &id).map(|(kind, _)| kind).unwrap_or_default();
            starters.insert(id, (by.clone(), kind));
        }
    }
    starters
}

/// The conversation of the user that this one works for.
fn session_of(id: &str, starters: &HashMap<String, (String, String)>) -> String {
    let (mut session, mut seen) = (id, BTreeSet::from([id]));
    while let Some((by, _)) = starters.get(session).filter(|(by, _)| seen.insert(by)) {
        session = by;
    }
    session.to_string()
}

impl Conversation {
    fn read(id: &str, transcript: &Path, starters: &HashMap<String, (String, String)>, plugins: &[String]) -> Option<Self> {
        let (steps, shortened) = (transcript::steps(transcript), transcript::is_shortened(transcript));
        let times = (time(steps.first()?)?, time(steps.last()?)?);
        let (mut requests, mut skills) = (Vec::new(), BTreeSet::new());
        for step in &steps {
            match step.kind() {
                // A skill is read for one message.
                Kind::Message => skills.clear(),
                Kind::Answer => {
                    let calls: Vec<Call> = step.calls(shortened).into_iter().map(|(_, name, input)| calls::call(&name, input)).collect();
                    requests.extend(request(step, &calls, &skills, plugins));
                    skills.extend(calls.iter().filter_map(skill));
                }
                _ => {}
            }
        }
        let agent = starters.get(id).map(|(_, kind)| kind.clone());
        Some(Self { session: session_of(id, starters), agent, times, requests })
    }
}

fn time(step: &Step) -> Option<DateTime<Utc>> {
    step.at().parse().ok()
}

/// An answer that used tokens of the plan. Another maker's models have limits
/// of their own, which are not shown.
fn request(step: &Step, calls: &[Call], skills: &BTreeSet<(String, Option<String>)>, plugins: &[String]) -> Option<Request> {
    let (tokens, model) = (step.tokens(), step.model().0);
    if tokens.total == 0 || !(model.is_empty() || models::is_gemini(model)) {
        return None;
    }
    let servers: BTreeSet<String> = calls.iter().filter_map(|call| Some(call.mcp.as_ref()?.server.clone())).collect();
    // A plugin's server has the plugin's name before its own.
    let with_a_server = plugins.iter().filter(|plugin| servers.iter().any(|server| server.strip_prefix(plugin.as_str()).is_some_and(|rest| rest.starts_with('_'))));
    Some(Request {
        at: time(step)?,
        cached: tokens.cache_read > 0,
        context: tokens.input + tokens.cache_read,
        plugins: skills.iter().filter_map(|(_, plugin)| plugin.clone()).chain(with_a_server.cloned()).collect(),
        skills: skills.iter().map(|(skill, _)| skill.clone()).collect(),
        servers,
    })
}

/// The skill a call reads, and the plugin it belongs to:
/// `…/plugins/<plugin>/skills/<skill>/SKILL.md`.
fn skill(call: &Call) -> Option<(String, Option<String>)> {
    let path = call.input["file_path"].as_str().filter(|_| call.name == tools::READ)?;
    let mut folders = path.strip_suffix("/SKILL.md")?.rsplit('/');
    let skill = folders.next().filter(|name| !name.is_empty())?.to_string();
    let plugin = (folders.next() == Some("skills")).then(|| folders.next()).flatten().filter(|_| folders.next() == Some("plugins"));
    Some((skill, plugin.map(str::to_string)))
}

fn driving(span: &'static str, since: DateTime<Utc>, conversations: &[Conversation]) -> Driving {
    let of_the_span = |conversation: &'_ &Conversation| conversation.requests.iter().any(|request| request.at >= since);
    let conversations: Vec<&Conversation> = conversations.iter().filter(of_the_span).collect();
    let mut requests: Vec<&Request> = Vec::new();
    // The requests of each session, and when its subagents were at work.
    let mut sessions: BTreeMap<&str, (usize, Vec<(DateTime<Utc>, DateTime<Utc>)>)> = BTreeMap::new();
    let mut agents: BTreeMap<&str, usize> = BTreeMap::new();
    for conversation in conversations {
        let before = requests.len();
        requests.extend(conversation.requests.iter().filter(|request| request.at >= since));
        let (count, session) = (requests.len() - before, sessions.entry(&conversation.session).or_default());
        session.0 += count;
        if let Some(kind) = &conversation.agent {
            session.1.push(conversation.times);
            *agents.entry(kind).or_default() += count;
        }
    }
    let all = requests.len();
    let matching = |what: fn(&Request) -> bool| requests.iter().filter(|request| what(request)).count();
    let in_sessions = |what: fn(&[(DateTime<Utc>, DateTime<Utc>)]) -> bool| sessions.values().filter(|(_, agents)| what(agents)).map(|(count, _)| count).sum();
    let traits = BTreeMap::from([
        ("cache_miss", matching(|request| !request.cached)),
        ("long_context", matching(|request| request.context > LONG_CONTEXT)),
        ("subagent_heavy", in_sessions(|agents| !agents.is_empty())),
        ("high_parallel", in_sessions(at_the_same_time)),
    ]);
    let named = |of: fn(&Request) -> &BTreeSet<String>| {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        requests.iter().flat_map(|request| of(request)).for_each(|name| *counts.entry(name).or_default() += 1);
        shares(counts, all)
    };
    Driving {
        span,
        requests: all as i64,
        sessions: sessions.len() as i64,
        traits: shares(traits, all).into_iter().map(|share| UsageTrait::new(share.name, share.pct)).collect(),
        agents: shares(agents, all),
        skills: named(|request| &request.skills),
        plugins: named(|request| &request.plugins),
        servers: named(|request| &request.servers),
    }
}

/// The share each one has of all requests, the largest first. What is less
/// than half a percent is left out.
fn shares(counts: BTreeMap<&str, usize>, all: usize) -> Vec<NamedShare> {
    let share = |(name, count): (&str, usize)| NamedShare { name: name.to_string(), pct: (100.0 * count as f64 / all.max(1) as f64).round() };
    let mut shares: Vec<NamedShare> = counts.into_iter().map(share).filter(|share| share.pct > 0.0 && !share.name.is_empty()).collect();
    shares.sort_by(|a, b| b.pct.total_cmp(&a.pct));
    shares
}

fn at_the_same_time(times: &[(DateTime<Utc>, DateTime<Utc>)]) -> bool {
    let mut times = times.to_vec();
    times.sort();
    times.windows(2).any(|two| two[1].0 < two[0].1)
}

#[cfg(test)]
mod tests {
    use super::super::recorded::{account, answers, asks, keep, lines};
    use super::*;
    use serde_json::{json, Value};

    const CHAT: &str = "11111111-1111-4111-8111-111111111111";

    /// An answer with these tokens, of one model.
    fn answer(model: &str, input: i64, cached: i64, calls: &[(&str, Value)]) -> Value {
        let mut answer = answers("", calls);
        answer.as_object_mut().unwrap().extend(json!({"model": model, "input_tokens": input, "cache_read_tokens": cached}).as_object().unwrap().clone());
        answer
    }

    fn day(steps: &[Value]) -> Driving {
        let account = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(account.path().join("config/plugins/greeter")).unwrap();
        keep(account.path(), CHAT, &lines(steps));
        of(account.path(), "2026-12-27T20:00:00Z".parse().unwrap()).remove(0)
    }

    fn named(shares: &[NamedShare]) -> Vec<(&str, i64)> {
        shares.iter().map(|share| (share.name.as_str(), share.pct as i64)).collect()
    }

    #[test]
    fn another_makers_models_do_not_use_these_limits() {
        assert_eq!(day(&[asks("Hi"), answer("gemini-4-neon-high", 9, 1, &[]), answer("claude-opus-5-6", 9, 0, &[]), answer("gemini-4-neon-high", 0, 0, &[])]).requests, 2);
    }

    #[test]
    fn a_skill_counts_until_the_next_message() {
        let read = |path: &str| [("read_file", json!({"Path": path}))];
        let day = day(&[
            asks("Hi"),
            answer("gemini-4-neon-high", 9, 1, &read("/home/me/.gemini/config/skills/brewing/SKILL.md")),
            answer("gemini-4-neon-high", 9, 1, &read("/work/.agents/plugins/garden/skills/pruning/SKILL.md")),
            answer("gemini-4-neon-high", 9, 1, &[("call_mcp_tool", json!({"ServerName": "greeter_notes", "ToolName": "a"}))]),
            asks("And now?"),
            answer("gemini-4-neon-high", 9, 1, &read("/work/README.md")),
        ]);
        assert_eq!(named(&day.skills), [("brewing", 50), ("pruning", 25)]);
        assert_eq!(named(&day.plugins), [("garden", 25), ("greeter", 25)]);
        assert_eq!(named(&day.servers), [("greeter_notes", 25)]);
    }

    #[test]
    fn subagents_one_after_the_other_are_not_parallel() {
        let at = |second: i64| DateTime::from_timestamp(second, 0).unwrap();
        assert!(!at_the_same_time(&[(at(0), at(5)), (at(5), at(9))]));
        assert!(at_the_same_time(&[(at(4), at(9)), (at(0), at(5))]));
    }

    #[test]
    fn a_recorded_subagent_is_a_part_of_its_session() {
        let account = account();
        let week = of(account.path(), "2026-12-28T00:00:00Z".parse().unwrap()).remove(1);
        assert_eq!((week.requests, week.sessions), (9, 2));
        assert!(week.traits.iter().any(|kind| kind.key == "subagent_heavy" && kind.label != kind.key), "{:?}", week.traits);
    }

    #[test]
    fn an_account_without_conversations_spent_nothing() {
        let account = tempfile::tempdir().unwrap();
        let spans = of(account.path(), Utc::now());
        assert_eq!(spans.iter().map(|span| (span.span, span.requests, span.traits.len())).collect::<Vec<_>>(), [("day", 0, 0), ("week", 0, 0)]);
    }
}
