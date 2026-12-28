//! The tokens a conversation used, by its transcript and those of its
//! subagents. The agent counts only its own, one turn at a time.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Value};

use super::transcript::{self, Kind};
use super::conversations;
use crate::provider_cli::reader::TokenTally;

#[derive(Default)]
struct Spend {
    all: TokenTally,
    models: BTreeMap<String, (TokenTally, i64)>,
    answers: i64,
    calls: usize,
    summaries: i64,
}

impl Spend {
    fn of(record: &Path) -> Self {
        let (mut spend, shortened) = (Self::default(), transcript::is_shortened(record));
        for step in transcript::steps(record) {
            match step.kind() {
                Kind::Answer => {
                    let tokens = step.tokens();
                    spend.all.add(&tokens);
                    spend.calls += step.calls(shortened).len();
                    if tokens.total > 0 {
                        spend.answers += 1;
                        let model = Some(step.model().0).filter(|model| !model.is_empty()).unwrap_or("unnamed");
                        let of = spend.models.entry(model.to_string()).or_default();
                        of.0.add(&tokens);
                        of.1 += 1;
                    }
                }
                Kind::Summary => spend.summaries += 1,
                _ => {}
            }
        }
        spend
    }
}

pub fn all(record: &Path) -> Option<Value> {
    let (account, conversation) = transcript::whose(record)?;
    let own = Spend::of(record);
    let (mut subagents, mut count, mut models) = (TokenTally::default(), 0, own.models);
    for subagent in conversations::with_subagents(account, &conversation).into_iter().filter(|id| *id != conversation) {
        let Some(record) = transcript::of(&conversations::brain(account, &subagent)) else { continue };
        let spend = Spend::of(&record);
        subagents.add(&spend.all);
        count += 1;
        for (model, (tokens, _)) in spend.models {
            models.entry(model).or_default().0.add(&tokens);
        }
    }
    let mut total = own.all.clone();
    total.add(&subagents);
    if total.total == 0 {
        return None;
    }
    let mut models: Vec<_> = models.into_iter().collect();
    models.sort_by_key(|(_, (tokens, _))| std::cmp::Reverse(tokens.total));
    let models: Vec<Value> = models.iter().map(|(model, (tokens, answers))| json!({"model": model, "spend": split(tokens), "turns": answers})).collect();
    Some(json!({
        "own": split(&own.all), "subagents": split(&subagents), "total": split(&total), "turns": own.answers,
        "toolCalls": own.calls, "forgettings": own.summaries, "subagentCount": count, "models": models,
    }))
}

fn split(tokens: &TokenTally) -> Value {
    json!({
        "input": tokens.input, "cacheWrite": tokens.cache_write, "cacheRead": tokens.cache_read,
        "output": tokens.output, "thinking": tokens.thinking, "total": tokens.total,
    })
}

#[cfg(test)]
mod tests {
    use super::super::recorded::{account, PARENT, WORK};
    use super::*;

    #[test]
    fn the_tokens_of_the_subagents_are_counted_apart() {
        let account = account();
        let spent = |id: &str| all(&transcript::of(&conversations::brain(account.path(), id)).unwrap()).unwrap();
        let with_a_subagent = spent(PARENT);
        let totals = ["own", "subagents", "total"].map(|part| with_a_subagent[part]["total"].as_i64().unwrap());
        assert_eq!(totals, [37877, 22949, 60826]);
        assert_eq!(["turns", "toolCalls", "subagentCount"].map(|count| with_a_subagent[count].as_i64().unwrap()), [3, 1, 1]);
        assert_eq!(with_a_subagent["models"][0]["model"], "gemini-4-hydrogen");
        let own = &spent(WORK)["own"];
        assert_eq!(["input", "cacheRead", "output", "total"].map(|part| own[part].as_i64().unwrap()), [18440, 29130, 445, 48015]);
    }
}
