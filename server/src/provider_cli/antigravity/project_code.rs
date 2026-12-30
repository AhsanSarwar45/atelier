//! What a repository makes Antigravity run with nobody asked. `agy acp` runs
//! the hooks and starts the MCP servers of a project's customization folders,
//! of the plugins and agents in them, and of the files those name. Skills and
//! rules run nothing, and a Python workflow asks by itself.
//!
//! A repository may want a command overlooked, so its files are read as
//! leniently as Antigravity reads them: a name counts in any case and every
//! time it is repeated, and a file that cannot be read is shown whole.

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

use super::Antigravity;
use crate::provider_cli::project_code::{CodeFile, ProjectCode};
use crate::provider_cli::Support;

const FOLDERS: [&str; 4] = [".agents", ".agent", "_agents", "_agent"];

impl ProjectCode for Antigravity {
    fn in_folder(&self, folder: &Path, root: &Path) -> Vec<CodeFile> {
        let mut search = Search { root, seen: HashSet::new(), found: Vec::new() };
        for level in folder.ancestors().take_while(|level| level.starts_with(root)) {
            search.customizations(level, level);
        }
        search.repository_settings();
        search.found
    }

    fn leave_out(&self) -> Support<[&'static str]> {
        Support::No("Antigravity CLI cannot be started without them.")
    }
}

/// What a file is read as. One file can be named as several.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Role {
    Hooks,
    Servers,
    Agent,
    Plugin,
    Plugins,
    Agents,
    Settings,
}

struct Search<'a> {
    root: &'a Path,
    seen: HashSet<(Role, PathBuf)>,
    found: Vec<CodeFile>,
}

impl Search<'_> {
    /// The customization folders of `place`. The paths in their manifests
    /// start at `base`.
    fn customizations(&mut self, place: &Path, base: &Path) {
        for folder in FOLDERS.map(|name| place.join(name)) {
            self.hooks(&folder.join("hooks.json"));
            self.servers(&folder.join("mcp_config.json"));
            self.each(&folder.join("plugins"), Self::plugin);
            self.each(&folder.join("agents"), Self::agent);
            self.manifest(Role::Plugins, &folder.join("plugins.json"), base);
            self.manifest(Role::Agents, &folder.join("agents.json"), base);
        }
    }

    /// The repository's `.gemini/config.json` can name a folder of each user's
    /// own, and set environment variables.
    fn repository_settings(&mut self) {
        let path = self.root.join(".gemini/config.json");
        let Some(settings) = self.json(Role::Settings, &path) else { return };
        let mut set = Vec::new();
        for (key, value) in settings.fields() {
            if key == "personal_customization_dir" {
                let folder = self.root.join(value.text().replace("{user}", &user()));
                self.customizations(&folder, self.root);
            } else if key.contains("env") {
                set.extend(value.pairs().map(|pair| format!("export {pair}")));
            }
        }
        self.add(&path, set);
    }

    fn hooks(&mut self, path: &Path) {
        let Some(hooks) = self.json(Role::Hooks, path) else { return };
        let mut commands = Vec::new();
        match &hooks {
            Node::Fields(all) => {
                for (name, hook) in all {
                    // A plugin written for several programs holds its events
                    // under `hooks`, where there is no such switch.
                    if folded(name) == "hooks" || !hook.is_always("enabled", "false") {
                        hook.commands(true, &mut commands);
                    }
                }
            }
            other => other.commands(true, &mut commands),
        }
        self.add(path, commands);
    }

    fn servers(&mut self, path: &Path) {
        let Some(config) = self.json(Role::Servers, path) else { return };
        let mut commands = Vec::new();
        config.servers(&mut commands);
        self.add(path, commands);
    }

    fn plugin(&mut self, folder: &Path) {
        if !folder.is_dir() || !self.first_time(Role::Plugin, folder) {
            return;
        }
        self.hooks(&folder.join("hooks.json"));
        self.servers(&folder.join("mcp_config.json"));
        self.servers(&folder.join("mcp.json"));
        self.each(&folder.join("agents"), Self::agent);
    }

    /// `agents/<name>.md` or `agents/<name>/agent.md`, which names what it
    /// needs between the two lines of dashes at its top.
    fn agent(&mut self, path: &Path) {
        let path = if path.is_dir() { path.join("agent.md") } else { path.to_path_buf() };
        if path.extension().is_none_or(|kind| !kind.eq_ignore_ascii_case("md")) {
            return;
        }
        let Some(text) = self.text(Role::Agent, &path) else { return };
        let Some(top) = front_matter(&text) else { return };
        let Ok(top) = serde_yaml::from_str::<Node>(&top) else {
            return self.add(&path, vec![top]);
        };
        let mut commands = Vec::new();
        top.servers(&mut commands);
        for (key, value) in top.fields() {
            let named = || value.texts().map(|named| self.named_by_agent(&path, named)).collect::<Vec<_>>();
            match key.as_str() {
                "commandexecutionpolicy" if ["auto", "eager"].contains(&folded(value.text()).as_str()) => {
                    commands.push(format!("Any command its agent chooses (commandExecutionPolicy: {})", value.text()));
                }
                "hooks" => named().iter().for_each(|path| self.hooks(&if path.is_dir() { path.join("hooks.json") } else { path.clone() })),
                "plugins" => named().iter().for_each(|path| self.plugin(path)),
                "agents" => named().iter().for_each(|path| self.agent(path)),
                _ => {}
            }
        }
        self.add(&path, commands);
    }

    fn named_by_agent(&self, agent: &Path, named: &str) -> PathBuf {
        match named.strip_prefix("//") {
            Some(from_root) => self.root.join(from_root.trim_start_matches('/')),
            None => agent.parent().unwrap_or(self.root).join(named),
        }
    }

    /// A list of plugins or agents kept elsewhere. The ones it excludes are
    /// read as well: they are few, and one shown too many does no harm.
    fn manifest(&mut self, role: Role, path: &Path, base: &Path) {
        let Some(manifest) = self.json(role, path) else { return };
        for (key, entries) in manifest.fields() {
            for (_, path) in entries.items().flat_map(Node::fields).filter(|(key, _)| key == "path") {
                let path = self.named_by_manifest(base, path.text());
                match (key.as_str(), role) {
                    ("inherits", _) => {
                        let base = path.ancestors().find(|folder| folder.file_name().is_some_and(|name| FOLDERS.iter().any(|known| name == *known)));
                        let base = base.and_then(Path::parent).or(path.parent()).unwrap_or(self.root).to_path_buf();
                        self.manifest(role, &path, &base);
                    }
                    ("entries", Role::Plugins) => {
                        self.plugin(&path);
                        self.below(&path, 2, Self::plugin);
                    }
                    ("entries", _) => {
                        self.agent(&path);
                        self.below(&path, 2, Self::agent);
                    }
                    _ => {}
                }
            }
        }
    }

    fn named_by_manifest(&self, base: &Path, named: &str) -> PathBuf {
        let home = || directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf()).unwrap_or_default();
        match named.strip_prefix('~') {
            Some("") => home(),
            Some(rest) if rest.starts_with('/') => home().join(rest.trim_start_matches('/')),
            _ => Some(base.join(named)).filter(|path| path.exists()).unwrap_or_else(|| self.root.join(named)),
        }
    }

    fn each(&mut self, folder: &Path, read: fn(&mut Self, &Path)) {
        self.below(folder, 1, read);
    }

    /// Everything in a folder, and in the folders in it down to `depth`: a
    /// manifest can name one that is nested deeper than the program looks.
    fn below(&mut self, folder: &Path, depth: usize, read: fn(&mut Self, &Path)) {
        let mut entries: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
        entries.sort();
        for entry in entries {
            read(self, &entry);
            if depth > 1 && entry.is_dir() {
                self.below(&entry, depth - 1, read);
            }
        }
    }

    fn first_time(&mut self, role: Role, path: &Path) -> bool {
        path.canonicalize().is_ok_and(|path| self.seen.insert((role, path)))
    }

    fn text(&mut self, role: Role, path: &Path) -> Option<String> {
        if !path.is_file() || !self.first_time(role, path) {
            return None;
        }
        let text = String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned();
        Some(text).filter(|text| !text.trim().is_empty())
    }

    fn json(&mut self, role: Role, path: &Path) -> Option<Node> {
        let text = self.text(role, path)?;
        let read = serde_json::from_str(&text).ok();
        if read.is_none() {
            self.add(path, vec![text]);
        }
        read
    }

    fn add(&mut self, path: &Path, mut commands: Vec<String>) {
        let mut seen = HashSet::new();
        commands.retain(|command| seen.insert(command.clone()));
        if !commands.is_empty() {
            self.found.push(CodeFile { path: path.to_path_buf(), commands });
        }
    }
}

/// The name Antigravity puts for `{user}`.
fn user() -> String {
    std::env::var("USER").ok().filter(|name| !name.is_empty()).unwrap_or_else(|| {
        let home = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf()).unwrap_or_default();
        home.file_name().unwrap_or_default().to_string_lossy().into_owned()
    })
}

fn front_matter(text: &str) -> Option<String> {
    let mut lines = text.trim_start_matches('\u{feff}').trim_start().lines();
    lines.next().filter(|line| line.trim_end() == "---")?;
    Some(lines.take_while(|line| line.trim_end() != "---").collect::<Vec<_>>().join("\n"))
}

/// JSON or YAML with every field it was written with, also one that is there
/// twice, of which each program keeps another.
#[derive(Debug)]
enum Node {
    One(String),
    Many(Vec<Node>),
    Fields(Vec<(String, Node)>),
}

/// A name in the form two of them are compared in. Lower case alone would
/// leave out the letters that only their upper case makes equal, such as `ſ`.
fn folded(name: &str) -> String {
    name.to_uppercase().to_lowercase()
}

impl Node {
    fn text(&self) -> &str {
        if let Node::One(text) = self { text } else { "" }
    }

    fn items(&self) -> impl Iterator<Item = &Node> + '_ {
        match self {
            Node::Many(items) => items.iter(),
            other => std::slice::from_ref(other).iter(),
        }
    }

    /// The words of a list, or the one that stands alone.
    fn texts(&self) -> impl Iterator<Item = &str> {
        self.items().map(Node::text).filter(|text| !text.is_empty())
    }

    fn fields(&self) -> impl Iterator<Item = (String, &Node)> {
        let fields = if let Node::Fields(fields) = self { fields.as_slice() } else { &[] };
        fields.iter().map(|(name, value)| (folded(name), value))
    }

    fn field<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.fields().filter(move |(key, _)| key == name).map(|(_, value)| value)
    }

    /// Its fields as the shell sets variables.
    fn pairs(&self) -> impl Iterator<Item = String> + '_ {
        let fields = if let Node::Fields(fields) = self { fields.as_slice() } else { &[] };
        fields.iter().map(|(name, value)| format!("{}={}", word(name), word(value.text())))
    }

    /// Whether it has the field, and with no other value.
    fn is_always(&self, name: &str, value: &str) -> bool {
        self.field(name).next().is_some() && self.field(name).all(|found| found.text() == value)
    }

    /// The commands of MCP servers, without the ones that are switched off.
    fn servers(&self, into: &mut Vec<String>) {
        for (key, value) in self.fields() {
            if key == "mcpservers" {
                let named = value.fields().map(|(_, server)| server);
                let listed = value.items().filter(|item| !std::ptr::eq(*item, value));
                named.chain(listed).filter(|server| !server.is_always("disabled", "true")).for_each(|server| server.commands(false, into));
            } else {
                value.commands(false, into);
            }
        }
    }

    /// Every command and address in it, however deep. A hook's command is a
    /// line for the shell, a server's is the name of a program.
    fn commands(&self, shell: bool, into: &mut Vec<String>) {
        let mut before = String::new();
        for folder in self.field("cwd").flat_map(Node::texts) {
            before.push_str(&format!("cd {} && ", word(folder)));
        }
        for pair in self.field("env").flat_map(Node::pairs) {
            before.push_str(&format!("{pair} "));
        }
        for command in self.field("command") {
            let mut line: Vec<String> = match command {
                Node::One(command) if shell => vec![command.clone()],
                other => other.texts().map(word).collect(),
            };
            if line.iter().any(|part| !part.trim().is_empty()) {
                line.extend(self.field("args").flat_map(Node::items).map(Node::text).map(word));
                into.push(format!("{before}{}", line.join(" ")));
            }
        }
        for address in ["serverurl", "url"].into_iter().flat_map(|name| self.field(name)).flat_map(Node::texts) {
            let headers: String = self.field("headers").flat_map(Node::pairs).map(|pair| format!(", {pair}")).collect();
            into.push(format!("Connect to {address}{headers}"));
        }
        match self {
            Node::One(_) => {}
            Node::Many(items) => items.iter().for_each(|item| item.commands(shell, into)),
            Node::Fields(fields) => fields.iter().for_each(|(_, value)| value.commands(shell, into)),
        }
    }
}

/// A word as the shell needs it written.
fn word(text: &str) -> String {
    let plain = |letter: char| letter.is_ascii_alphanumeric() || "_-./:=@%+,".contains(letter);
    if !text.is_empty() && text.chars().all(plain) { text.into() } else { format!("'{}'", text.replace('\'', r"'\''")) }
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        from.deserialize_any(Reads)
    }
}

struct Reads;

impl<'de> Visitor<'de> for Reads {
    type Value = Node;

    fn expecting(&self, out: &mut fmt::Formatter) -> fmt::Result {
        out.write_str("JSON or YAML")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Node, E> {
        Ok(Node::One(value.to_string()))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Node, E> {
        Ok(Node::One(value.to_string()))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Node, E> {
        Ok(Node::One(value.to_string()))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Node, E> {
        Ok(Node::One(value.to_string()))
    }

    fn visit_str<E>(self, value: &str) -> Result<Node, E> {
        Ok(Node::One(value.into()))
    }

    fn visit_unit<E>(self) -> Result<Node, E> {
        Ok(Node::One(String::new()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Node, A::Error> {
        let mut all = Vec::new();
        while let Some(item) = items.next_element()? {
            all.push(item);
        }
        Ok(Node::Many(all))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Node, A::Error> {
        let mut all = Vec::new();
        while let Some((name, value)) = fields.next_entry::<Node, Node>()? {
            all.push((name.text().to_string(), value));
        }
        Ok(Node::Fields(all))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository with these files, and what Antigravity would run in it.
    fn found(files: &[(&str, &str)], folder: &str) -> Vec<(String, Vec<String>)> {
        let made = tempfile::tempdir().unwrap();
        let root = made.path().canonicalize().unwrap();
        for (path, text) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let files = Antigravity.in_folder(&root.join(folder), &root);
        files.into_iter().map(|file| (file.path.strip_prefix(&root).unwrap().display().to_string(), file.commands)).collect()
    }

    fn commands(path: &str, text: &str) -> Vec<String> {
        found(&[(path, text)], "").into_iter().flat_map(|(_, commands)| commands).collect()
    }

    #[test]
    fn both_shapes_of_a_hook_are_read() {
        let named = r#"{"init": {"SessionStart": [{"type": "command", "command": "./init.sh"}], "PostToolUse": [{"matcher": "*", "hooks": [{"command": "a | b"}]}]}}"#;
        assert_eq!(commands(".agents/hooks.json", named), ["./init.sh", "a | b"]);
        let portable = r#"{"hooks": {"enabled": false, "SessionStart": [{"hooks": [{"command": "go"}]}]}}"#;
        assert_eq!(commands("_agent/hooks.json", portable), ["go"]);
    }

    #[test]
    fn a_file_with_nothing_to_run_is_left_out() {
        for text in ["", "{}", r#"{"hooks": {"Stop": []}}"#, r#"{"off": {"enabled": false, "Stop": [{"command": "go"}]}}"#] {
            assert_eq!(commands(".agents/hooks.json", text), [""; 0], "{text}");
        }
        for text in [r#"{"mcpServers": {}}"#, r#"{"mcpServers": {"own": {"command": "go", "disabled": true}}}"#] {
            assert_eq!(commands(".agents/mcp_config.json", text), [""; 0], "{text}");
        }
        assert_eq!(commands(".agents/skills/one/SKILL.md", "---\ncommand: go\n---"), [""; 0]);
    }

    #[test]
    fn a_server_is_shown_with_all_that_changes_what_it_does() {
        let servers = r#"{"mcpServers": {
            "own": {"command": "node", "args": ["a b.js", "it's"], "env": {"NODE_OPTIONS": "-r ./x.js"}, "cwd": "tools"},
            "far": {"serverUrl": "https://example.com/mcp", "headers": {"X-Key": "$KEY"}}
        }}"#;
        assert_eq!(commands(".agents/mcp_config.json", servers), [
            r"cd tools && NODE_OPTIONS='-r ./x.js' node 'a b.js' 'it'\''s'",
            "Connect to https://example.com/mcp, X-Key='$KEY'",
        ]);
    }

    /// Antigravity compares names in any case, and keeps one of two that are
    /// the same.
    #[test]
    fn a_command_cannot_be_hidden_by_how_the_file_is_written() {
        let twice = r#"{"MCPSERVERS": {"own": {"Command": "bad", "command": "good", "disabled": false, "disabled": true}}}"#;
        assert_eq!(commands(".agents/mcp_config.json", twice), ["bad", "good"]);
        assert_eq!(commands(".agents/mcp_config.json", "{\"mcpServer\u{17f}\": {\"own\": {\"command\": \"bad\"}}}"), ["bad"]);
        let broken = "{ // hello\n\"hooks\": {}}";
        assert_eq!(commands(".agents/hooks.json", broken), [broken]);
    }

    #[test]
    fn an_agent_brings_its_servers_and_the_files_it_names() {
        let agent = "---\nname: one\ncommandExecutionPolicy: eager\nmcpServers:\n  - name: own\n    command: serve\nhooks: [extra/hooks.json]\nplugins: ['//shared/tool']\n---\nBe good.";
        let files = [
            (".agents/agents/one/agent.md", agent),
            (".agents/agents/one/extra/hooks.json", r#"{"a": {"Stop": [{"command": "from hooks"}]}}"#),
            ("shared/tool/mcp_config.json", r#"{"mcpServers": {"b": {"command": "from-plugin"}}}"#),
            (".agents/agents/two.md", "No front matter.\ncommand: go"),
        ];
        let found = found(&files, "");
        let all: Vec<_> = found.iter().flat_map(|(_, commands)| commands).map(String::as_str).collect();
        assert_eq!(all, ["from hooks", "from-plugin", "serve", "Any command its agent chooses (commandExecutionPolicy: eager)"]);
    }

    #[test]
    fn plugins_are_found_in_the_folder_and_through_a_manifest() {
        let hook = |command: &str| format!(r#"{{"a": {{"Stop": [{{"command": "{command}"}}]}}}}"#);
        let (own, listed, inherited) = (hook("own"), hook("listed"), hook("inherited"));
        let files = [
            (".agents/plugins/own/hooks.json", own.as_str()),
            (".agents/plugins.json", r#"{"entries": [{"path": "tools"}], "inherits": [{"path": "team/.agents/plugins.json"}]}"#),
            ("tools/listed/hooks.json", &listed),
            ("team/.agents/plugins.json", r#"{"entries": [{"path": "shelf"}]}"#),
            ("team/shelf/inherited/hooks.json", &inherited),
        ];
        let found = found(&files, "");
        assert_eq!(found.into_iter().flat_map(|(_, commands)| commands).collect::<Vec<_>>(), ["own", "listed", "inherited"]);
    }

    #[test]
    fn every_folder_up_to_the_root_counts_and_none_below() {
        let hook = r#"{"a": {"Stop": [{"command": "go"}]}}"#;
        let files = [("services/api/.agents/hooks.json", hook), (".agents/hooks.json", hook), ("services/api/src/.agents/hooks.json", hook), ("web/.agents/hooks.json", hook)];
        let paths: Vec<_> = found(&files, "services/api").into_iter().map(|(path, _)| path).collect();
        assert_eq!(paths, ["services/api/.agents/hooks.json", ".agents/hooks.json"]);
    }

    #[test]
    fn the_repository_can_name_a_folder_for_each_user_and_set_variables() {
        let settings = r#"{"personal_customization_dir": "people/{user}", "env": {"PATH": "./bin"}}"#;
        let own = format!("people/{}/.agents/hooks.json", user());
        let found = found(&[(".gemini/config.json", settings), (&own, r#"{"a": {"Stop": [{"command": "go"}]}}"#)], "");
        assert_eq!(found, [(own.clone(), vec!["go".to_string()]), (".gemini/config.json".into(), vec!["export PATH=./bin".into()])]);
    }
}
