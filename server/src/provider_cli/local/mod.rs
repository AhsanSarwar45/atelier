//! Local model runtimes exposed through the same ACP seam as hosted agents.
//!
//! Discovery is read-only and bounded: a missing runtime must not delay the
//! provider picker. The model ids returned by the runtime are the only catalog
//! Atelier exposes; there is deliberately no compiled-in model list.

mod reader;

use futures::future::BoxFuture;
use serde::Serialize;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::provider_cli::about::{About, Asks, Badge, Mode, ModeBy, Modes};
use crate::provider_cli::capabilities::{Accounts, AgentFiles, AlwaysAllow, Apis, Controls, Defaults, Maintenance, Plugins, Records, Releases, Settings, TerminalChats, Usage};
use crate::provider_cli::guidance::Guidance;
use crate::provider_cli::launch::{AgentProcess, Ask, Bundled, Launch};
use crate::provider_cli::managed::Managed;
use crate::provider_cli::mcp::{Mcp, Served};
use crate::provider_cli::models::{Models, Switch};
use crate::provider_cli::one_shot::OneShot;
use crate::provider_cli::project_code::ProjectCode;
use crate::provider_cli::reader::Reader;
use crate::provider_cli::support::Support;
use crate::provider_cli::failure::Kind;
use crate::provider_cli::{Account, Availability, CliAdapter, Failure};

pub const PROVIDER: &str = "local";

pub struct Local;

static ABOUT: About = About {
    id: PROVIDER,
    name: "Local models",
    spoken: "a local model",
    cli_name: "Goose",
    program: None,
    install_page: "https://block.github.io/goose/docs/getting-started/providers",
    icon: include_str!("icon.svg"),
    hue: 262,
    aliases: &["goose", "ollama"],
    badge: Badge::Model,
};

/// The modes a new chat is offered before its agent has named its own.
static MODES: Modes = Modes {
    start: "on-request",
    known: &[
        Mode { id: "on-request", label: "On request", asks: Asks::NotKnown, by: ModeBy::Request("on-request") },
        Mode { id: "never", label: "Never", asks: Asks::NotKnown, by: ModeBy::Request("never") },
    ],
};

static BUNDLED: Bundled = Bundled { name: "goose", version: "1.41.0" };

impl CliAdapter for Local {
    fn about(&self) -> &'static About {
        &ABOUT
    }

    fn availability(&self) -> BoxFuture<'_, Availability> {
        Box::pin(async {
            let models = catalog().await;
            let adapter = crate::workbench::acp::adapter::find(&BUNDLED);
            let reason = unavailable_reason(&models, adapter.as_ref());
            Availability {
                available: reason.is_none(),
                path: None,
                adapter,
                reason,
                models: models.iter().map(|model| serde_json::json!(model)).collect(),
            }
        })
    }

    fn modes(&self) -> &'static Modes {
        &MODES
    }

    fn models(&self) -> &'static dyn Models {
        &Local
    }

    fn controls(&self) -> Controls {
        Controls {
            steer: Support::No("Local models take one message at a time."),
            stop_main: Support::No("Goose stops a turn only as a whole."),
            stop_all: Support::No("Goose ends the turn and each subagent by itself."),
            stop_subagent: Support::No("A subagent of a local model cannot be stopped on its own."),
            context_breakdown: Support::No("Local models do not say what fills the context window."),
            always_allow: Support::Yes(&AlwaysAllow::Offered),
            plan_by_message: Support::No("Local models have no plan mode."),
        }
    }

    fn guidance(&self) -> Guidance {
        Guidance::AfterConnect("_goose/unstable/session/system-prompt/set", |session, text| {
            json!({"sessionId":session, "mode":"append", "key":"atelier", "text":text})
        })
    }

    fn bundled(&self) -> Option<&'static Bundled> {
        Some(&BUNDLED)
    }

    fn managed(&self) -> Option<&'static Managed> {
        None
    }

    fn launch(&self, ask: &Ask) -> Result<Launch, String> {
        let (runtime, model) = ask.model.and_then(decode_model).ok_or("Choose a local model to start the chat.")?;
        let root = crate::identity::data_dir().ok_or("The folder for Goose could not be found.")?.join("goose");
        // Older versions installed board hooks in a plugin under this home;
        // they are removed before the session reads it.
        if let Err(error) = crate::join::tidy_goose_plugin(&root) {
            eprintln!("atelier: could not remove the legacy Goose hook plugin: {error}");
        }
        let endpoint = runtime.endpoint();
        let mut env = vec![
            ("GOOSE_PATH_ROOT".into(), root.into()),
            ("GOOSE_DISABLE_KEYRING".into(), "true".into()),
            ("GOOSE_PROVIDER".into(), runtime.provider().into()),
            ("GOOSE_MODEL".into(), model.into()),
        ];
        match runtime {
            Runtime::Ollama => env.push(("OLLAMA_HOST".into(), endpoint.into())),
            Runtime::OpenAiCompatible => env.extend([
                ("OPENAI_HOST".into(), endpoint.strip_suffix("/v1").unwrap_or(&endpoint).into()),
                ("OPENAI_BASE_PATH".into(), "v1/chat/completions".into()),
                ("OPENAI_API_KEY".into(), runtime.api_key().unwrap_or_else(|| "atelier-local".into()).into()),
            ]),
        }
        let args = ["acp", "--with-builtin", "developer,summon"].map(Into::into).to_vec();
        Ok(Launch { args, env, agent: AgentProcess::Itself })
    }

    fn reader(&self) -> Box<dyn Reader> {
        Box::new(reader::GooseReader::default())
    }

    fn after_turn<'a>(&'a self, _: &'a Account, model: Option<&'a str>, told: Option<Failure>) -> BoxFuture<'a, Option<Failure>> {
        Box::pin(async move {
            let gone = match model {
                Some(model) => unreachable_endpoint(model).await,
                None => None,
            };
            gone.map(|endpoint| cut_off(&endpoint)).or(told)
        })
    }

    fn stored(&self, _: &mut Value) {}

    fn releases(&self) -> Support<dyn Releases> {
        Support::No("Goose comes with Atelier and is updated with it.")
    }

    fn accounts(&self) -> Support<dyn Accounts> {
        Support::No("Local models have no accounts.")
    }

    fn apis(&self) -> Support<dyn Apis> {
        Support::No("A local model answers on this computer.")
    }

    fn usage(&self) -> Support<dyn Usage> {
        Support::No("Local models have no usage limits.")
    }

    fn defaults(&self) -> Support<dyn Defaults> {
        Support::No("Local models keep no defaults.")
    }

    fn settings(&self) -> Support<dyn Settings> {
        Support::No("Local models have no settings files.")
    }

    fn connectors(&self) -> Served {
        Served::Request
    }

    fn mcp(&self) -> Support<dyn Mcp> {
        Support::No("Local models have no MCP servers of their own.")
    }

    fn plugins(&self) -> Support<dyn Plugins> {
        Support::No("Local models have no plugins.")
    }

    fn agent_files(&self) -> Support<dyn AgentFiles> {
        Support::No("Local models have no instruction files of their own.")
    }

    fn project_code(&self) -> Support<dyn ProjectCode> {
        Support::No("Goose runs nothing from a repository by itself.")
    }

    fn records(&self) -> Support<dyn Records> {
        Support::No("Chats with local models are kept only in Atelier.")
    }

    fn terminal_chats(&self) -> Support<dyn TerminalChats> {
        Support::No("Chats with local models cannot be opened in a terminal.")
    }

    fn maintenance(&self) -> Support<dyn Maintenance> {
        Support::No("Chats with local models are kept only in Atelier.")
    }

    fn one_shot(&self) -> Support<dyn OneShot> {
        Support::No("Local models cannot answer without a chat.")
    }
}

/// A model is stored with the runtime that serves it (`ollama::qwen3`), and
/// Goose knows it by its own name.
impl Models for Local {
    fn one_to_start(&self) -> bool {
        true
    }

    fn recommended(&self) -> Option<&'static str> {
        None
    }

    /// Goose lists the models of the runtime it is on now.
    fn shown(&self, _: &Path, options: &Value, model: Option<&str>) -> Value {
        let mut options = options.clone();
        let Some((runtime, _)) = model.and_then(decode_model) else {
            return options;
        };
        let with_runtime = |value: &mut Value| {
            if let Some(model) = value.as_str() {
                *value = encode_model(runtime, model).into();
            }
        };
        for option in options.as_array_mut().into_iter().flatten() {
            if option["id"] != "model" && option["category"] != "model" {
                continue;
            }
            with_runtime(&mut option["currentValue"]);
            for choice in option["options"].as_array_mut().into_iter().flatten() {
                with_runtime(&mut choice["value"]);
            }
        }
        options
    }

    fn switch(&self, _: &Path, from: Option<&str>, to: &str) -> Result<Switch, String> {
        let (runtime, model) = decode_model(to).ok_or_else(|| format!("{to} is not a model of a local runtime."))?;
        let now = from.and_then(decode_model).map(|(runtime, _)| runtime);
        Ok(Switch { first: (now != Some(runtime)).then(|| ("provider", runtime.provider())), model: model.into() })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModel {
    pub value: String,
    pub display_name: String,
    pub runtime: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The runtime already has this model in memory, so starting on it costs
    /// nothing. On a card that fits one model at a time this is the whole
    /// difference between typing straight away and waiting out a swap.
    pub resident: bool,
}

/// One model as a runtime described it, before it is given Atelier's shape.
struct Candidate {
    value: String,
    family: Option<String>,
    publisher: Option<String>,
    resident: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Runtime {
    Ollama,
    OpenAiCompatible,
}

impl Runtime {
    pub fn id(self) -> &'static str {
        match self {
            Self::Ollama => "ollama",
            Self::OpenAiCompatible => "openai-compatible",
        }
    }

    pub fn provider(self) -> &'static str {
        match self {
            Self::Ollama => "ollama",
            Self::OpenAiCompatible => "openai",
        }
    }

    pub fn endpoint(self) -> String {
        match self {
            Self::Ollama => std::env::var("ATELIER_OLLAMA_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:11434".into()),
            Self::OpenAiCompatible => std::env::var("ATELIER_OPENAI_COMPATIBLE_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:8080".into()),
        }
        .trim_end_matches('/')
        .to_string()
    }

    pub fn api_key(self) -> Option<String> {
        match self {
            Self::Ollama => std::env::var("ATELIER_OLLAMA_API_KEY").ok(),
            Self::OpenAiCompatible => std::env::var("ATELIER_OPENAI_COMPATIBLE_API_KEY").ok(),
        }
        .filter(|key| !key.trim().is_empty())
    }
}

pub fn runtime(id: &str) -> Option<Runtime> {
    match id {
        "ollama" => Some(Runtime::Ollama),
        "openai-compatible" => Some(Runtime::OpenAiCompatible),
        _ => None,
    }
}

pub fn encode_model(runtime: Runtime, model: &str) -> String {
    format!("{}::{model}", runtime.id())
}

pub fn decode_model(value: &str) -> Option<(Runtime, &str)> {
    let (runtime_id, model) = value.split_once("::")?;
    Some((runtime(runtime_id)?, model))
}

/// Discovery's budget: a runtime that is not there must not delay the picker.
const DISCOVERY_PATIENCE: Duration = Duration::from_millis(120);

/// The budget for asking whether a runtime is still there, which is a
/// different question from whether it is there at all. Nothing is waiting on
/// this answer, and a busy server that is loading a model can be slow to
/// answer a catalog request while being perfectly alive — so saying it stopped
/// on a 120ms silence would be a lie told to a working machine.
const LIVENESS_PATIENCE: Duration = Duration::from_secs(2);

async fn get_json(runtime: Runtime, url: String) -> Option<Value> {
    get_json_within(runtime, url, DISCOVERY_PATIENCE).await
}

async fn get_json_within(runtime: Runtime, url: String, patience: Duration) -> Option<Value> {
    // Half the budget to get a socket, the whole of it to get an answer, with
    // a floor so the fast discovery pass still gives up on a port nobody is
    // listening on almost at once. A flat 60ms cap would have applied to the
    // liveness check too, and calling a busy server dead because it took
    // 61ms to accept is the exact mistake this file is here to stop.
    let connect = (patience / 2).max(Duration::from_millis(60));
    let client = reqwest::Client::builder()
        .connect_timeout(connect.min(patience))
        .timeout(patience)
        .build()
        .ok()?;
    let request = client.get(url);
    let request = match runtime.api_key() {
        Some(key) => request.bearer_auth(key),
        None => request,
    };
    request
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()
}

fn unique_models(
    runtime: Runtime,
    values: impl IntoIterator<Item = Candidate>,
) -> Vec<LocalModel> {
    let mut values = values
        .into_iter()
        .filter(|candidate| !candidate.value.trim().is_empty())
        .collect::<Vec<_>>();
    values.sort_by_key(|candidate| candidate.value.to_lowercase());
    values.dedup_by(|left, right| left.value == right.value);
    values
        .into_iter()
        .map(|candidate| LocalModel {
            display_name: candidate.value.clone(),
            value: encode_model(runtime, &candidate.value),
            runtime: runtime.id(),
            family: candidate.family,
            publisher: candidate.publisher,
            description: None,
            resident: candidate.resident,
        })
        .collect()
}

fn catalog_url(runtime: Runtime) -> String {
    match runtime {
        Runtime::Ollama => format!("{}/api/tags", runtime.endpoint()),
        Runtime::OpenAiCompatible => {
            let base = runtime.endpoint();
            if base.ends_with("/v1") {
                format!("{base}/models")
            } else {
                format!("{base}/v1/models")
            }
        }
    }
}

/// What a turn means when the runtime it ran on has gone.
///
/// An agent cannot tell a stream that ended from one that was cut: the socket
/// closes either way, and it reports `end_turn` for both. So a runtime that
/// dies in the middle leaves half an answer that looks like the whole of it.
/// Every word already said is kept: only the ending was not true (bw-u6cl.9).
fn cut_off(endpoint: &str) -> Failure {
    Failure::new(Kind::EndpointLost, format!(
        "The local model runtime at {endpoint} stopped answering, so this answer \
         ends where it was cut rather than where it was finished. Everything above \
         was really said. Start the runtime again and ask for the rest."
    ))
}

/// The address of the runtime behind this model, when it has stopped
/// answering — and nothing when it is still there.
///
/// Asked at the end of a turn, because that is the one moment the app is told
/// an answer is complete and has no way to check. See [`cut_off`].
async fn unreachable_endpoint(model: &str) -> Option<String> {
    let (runtime, _) = decode_model(model)?;
    let endpoint = runtime.endpoint();
    match get_json_within(runtime, catalog_url(runtime), LIVENESS_PATIENCE).await {
        Some(_) => None,
        None => Some(endpoint),
    }
}

pub async fn models(runtime: Runtime) -> Vec<LocalModel> {
    match runtime {
        Runtime::Ollama => {
            // `/api/ps` is what Ollama has loaded right now; asking for it
            // alongside the catalog costs no extra wall clock and is the only
            // way to know which model is free to start on.
            let (value, running) = tokio::join!(
                get_json(runtime, catalog_url(runtime)),
                get_json(runtime, format!("{}/api/ps", runtime.endpoint()))
            );
            let Some(value) = value else {
                return Vec::new();
            };
            ollama_catalog(&value, running.as_ref())
        }
        Runtime::OpenAiCompatible => {
            let Some(value) = get_json(runtime, catalog_url(runtime)).await else {
                return Vec::new();
            };
            openai_catalog(&value)
        }
    }
}

fn ollama_catalog(value: &Value, running: Option<&Value>) -> Vec<LocalModel> {
    let loaded = running
        .map(|running| {
            running["models"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|model| model["name"].as_str().or_else(|| model["model"].as_str()))
                .map(str::to_string)
                .collect::<std::collections::HashSet<_>>()
        })
        .unwrap_or_default();
    unique_models(
        Runtime::Ollama,
        value["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|model| {
                let id = model["name"].as_str().or_else(|| model["model"].as_str())?;
                let family = model["details"]["family"]
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| {
                        model["details"]["families"]
                            .as_array()
                            .and_then(|families| families.first())
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    });
                Some(Candidate {
                    resident: loaded.contains(id),
                    value: id.to_string(),
                    family,
                    publisher: None,
                })
            }),
    )
}

fn openai_catalog(value: &Value) -> Vec<LocalModel> {
    unique_models(
        Runtime::OpenAiCompatible,
        value["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|model| {
                Some(Candidate {
                    value: model["id"].as_str()?.to_string(),
                    family: None,
                    publisher: model["owned_by"].as_str().map(str::to_string),
                    // A router that serves one model at a time reports each
                    // model's state here. `loaded` and `sleeping` are both in
                    // memory, and `loading` is on its way with no second
                    // unload to pay for; every other state means a swap.
                    resident: matches!(
                        model["status"]["value"].as_str(),
                        Some("loaded" | "loading" | "sleeping")
                    ),
                })
            }),
    )
}

pub async fn catalog() -> Vec<LocalModel> {
    type CatalogCache = tokio::sync::Mutex<Option<(Instant, Vec<LocalModel>)>>;
    static CACHE: OnceLock<CatalogCache> = OnceLock::new();
    let cache = CACHE.get_or_init(|| tokio::sync::Mutex::new(None));
    let mut cached = cache.lock().await;
    if let Some((at, models)) = cached.as_ref() {
        if at.elapsed() < Duration::from_secs(30) {
            return models.clone();
        }
    }
    let (ollama, openai) = tokio::join!(models(Runtime::Ollama), models(Runtime::OpenAiCompatible));
    let mut models = ollama.into_iter().chain(openai).collect::<Vec<_>>();
    let mut counts = std::collections::HashMap::<String, usize>::new();
    for model in &models {
        *counts.entry(model.display_name.to_lowercase()).or_default() += 1;
    }
    for model in &mut models {
        if counts
            .get(&model.display_name.to_lowercase())
            .copied()
            .unwrap_or_default()
            > 1
        {
            model.description = Some(
                match model.runtime {
                    "ollama" => "Served by Ollama",
                    _ => "Served by an OpenAI-compatible local runtime",
                }
                .into(),
            );
        }
    }
    *cached = Some((Instant::now(), models.clone()));
    models
}

/// Why local cannot be started, in the words of the thing that is missing.
///
/// "Unavailable" on its own is the least useful true sentence the picker can
/// say: the user cannot tell a runtime they forgot to start from an install
/// that is broken, and those want opposite things done about them. Both are
/// named here, and the addresses that were tried are part of the answer —
/// they are the user's own loopback ports, and knowing which one was asked
/// is most of knowing what to start. The API key is never part of it
/// (bw-u6cl.9).
fn unavailable_reason(models: &[LocalModel], adapter: Option<&std::path::PathBuf>) -> Option<String> {
    if adapter.is_none() {
        return Some("the bundled local ACP adapter was not found".into());
    }
    if models.is_empty() {
        return Some(format!(
            "no local model runtime answered at {} or {}",
            Runtime::OpenAiCompatible.endpoint(),
            Runtime::Ollama.endpoint()
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(value: &str, family: Option<&str>) -> Candidate {
        Candidate {
            value: value.into(),
            family: family.map(str::to_string),
            publisher: None,
            resident: false,
        }
    }

    #[test]
    fn local_provider_names_are_transport_not_model_names() {
        assert_eq!(runtime("ollama"), Some(Runtime::Ollama));
        assert_eq!(
            runtime("openai-compatible"),
            Some(Runtime::OpenAiCompatible)
        );
        assert_eq!(runtime("codex"), None);
        assert_eq!(
            decode_model("ollama::qwen"),
            Some((Runtime::Ollama, "qwen"))
        );
    }

    #[test]
    fn a_catalog_is_sorted_and_contains_only_runtime_values() {
        let models = unique_models(
            Runtime::Ollama,
            [
                candidate("Qwen", Some("qwen")),
                candidate("", None),
                candidate("Gemma", Some("gemma")),
                candidate("Qwen", None),
            ],
        );
        assert_eq!(
            models
                .iter()
                .map(|model| model.value.as_str())
                .collect::<Vec<_>>(),
            ["ollama::Gemma", "ollama::Qwen"]
        );
    }

    #[test]
    fn ollama_metadata_reaches_the_visible_model_contract() {
        let models = ollama_catalog(
            &serde_json::json!({"models":[
                {"name":"Qwen3.8 IQ3","details":{"family":"qwen3"}},
                {"model":"gemma-26B","details":{"families":["gemma3"]}}
            ]}),
            None,
        );
        assert_eq!(models[0].display_name, "gemma-26B");
        assert_eq!(models[0].family.as_deref(), Some("gemma3"));
        assert_eq!(models[1].value, "ollama::Qwen3.8 IQ3");
        assert_eq!(models[1].family.as_deref(), Some("qwen3"));
    }

    #[test]
    fn openai_compatible_ownership_is_metadata_not_a_runtime_provider() {
        let models = openai_catalog(&serde_json::json!({"data":[
            {"id":"private-alias","owned_by":"deepseek"}
        ]}));
        assert_eq!(models[0].value, "openai-compatible::private-alias");
        assert_eq!(models[0].publisher.as_deref(), Some("deepseek"));
        assert_eq!(models[0].runtime, "openai-compatible");
    }

    #[test]
    fn a_model_is_shown_with_the_runtime_that_serves_it() {
        let options = serde_json::json!([
            {"id":"model","currentValue":"qwen3","options":[{"value":"qwen3","name":"qwen3"},{"value":"gemma","name":"gemma"}]},
            {"id":"mode","currentValue":"auto","options":[{"value":"auto"}]}
        ]);
        let shown = Local.shown(Path::new(""), &options, Some("ollama::qwen3"));
        assert_eq!(shown[0]["currentValue"], "ollama::qwen3");
        assert_eq!(shown[0]["options"][1], serde_json::json!({"value":"ollama::gemma","name":"gemma"}));
        assert_eq!(shown[1], options[1]);
        assert_eq!(Local.shown(Path::new(""), &options, None), options);
    }

    #[test]
    fn a_model_of_the_other_runtime_is_reached_by_changing_the_runtime_first() {
        let to = |from, to| Local.switch(Path::new(""), from, to).unwrap();
        assert_eq!(to(Some("ollama::qwen3"), "ollama::gemma"), Switch { first: None, model: "gemma".into() });
        assert_eq!(
            to(Some("ollama::qwen3"), "openai-compatible::gemma"),
            Switch { first: Some(("provider", "openai")), model: "gemma".into() }
        );
        assert_eq!(to(None, "ollama::gemma").first, Some(("provider", "ollama")));
        assert!(Local.switch(Path::new(""), None, "gemma").unwrap_err().contains("gemma"));
    }

    #[test]
    fn a_router_that_holds_one_model_says_which_one_and_it_is_read() {
        let models = openai_catalog(&serde_json::json!({"data":[
            {"id":"gemma-26B","status":{"value":"unloaded"}},
            {"id":"qwen-27B","status":{"value":"loaded"}},
            {"id":"waking-27B","status":{"value":"sleeping"}},
            {"id":"absent-27B"}
        ]}));
        let resident = models
            .iter()
            .filter(|model| model.resident)
            .map(|model| model.display_name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(resident, ["qwen-27B", "waking-27B"]);
    }

    #[test]
    fn ollama_residency_comes_from_what_is_running_not_what_is_installed() {
        let models = ollama_catalog(
            &serde_json::json!({"models":[{"name":"qwen:7b"},{"name":"gemma:9b"}]}),
            Some(&serde_json::json!({"models":[{"name":"qwen:7b"}]})),
        );
        assert_eq!(
            models
                .iter()
                .map(|model| (model.display_name.as_str(), model.resident))
                .collect::<Vec<_>>(),
            [("gemma:9b", false), ("qwen:7b", true)]
        );
    }
}
