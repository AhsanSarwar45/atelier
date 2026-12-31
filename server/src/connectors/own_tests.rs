//! The rules for a provider's own servers, on an account and a project made
//! for the test.

use std::fs;

use super::*;
use crate::provider_cli::system_folders;

const NOTES: &str = "https://notes.example/mcp";

struct Computer {
    world: World,
    account: Account,
    folder: PathBuf,
    project: Project,
    _folder: tempfile::TempDir,
}

impl Computer {
    /// An account of Claude's with this `.claude.json`, made from the path of
    /// the one project.
    fn new(state: impl FnOnce(&str) -> Value) -> Self {
        let temporary = tempfile::tempdir().unwrap();
        let home = temporary.path().join("home");
        let repository = home.join("app");
        fs::create_dir_all(&repository).unwrap();
        crate::identity::use_test_data_dir(temporary.path());
        let profiles = Profiles::new(temporary.path().join("profiles"), system_folders(&home));
        let made = profiles.create("claude", "Work").unwrap();
        let folder = profiles.chat_dir("claude", Some(&made.id));
        let project = Project { id: "p".into(), path: repository.to_string_lossy().into_owned() };
        fs::write(folder.join(".claude.json"), state(&project.path).to_string()).unwrap();
        let world = World { profiles, home, projects: vec![(project.clone(), "App".into())] };
        Self { world, account: Account::new("claude", Some(&made.id)), folder, project, _folder: temporary }
    }

    fn write(&self, path: &str, content: Value) {
        let path = Path::new(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content.to_string()).unwrap();
    }

    /// Two plugins, `design` and `engineering`, that bring the same server.
    fn with_plugins(self) -> Self {
        let plugins = self.folder.join("plugins/synced/bucket");
        let file = |name: &str| plugins.join(name).to_string_lossy().into_owned();
        self.write(&file("manifest.json"), json!({"plugins": [{"name": "design"}, {"name": "engineering"}]}));
        for name in ["design", "engineering"] {
            self.write(&file(&format!("{name}/.claude-plugin/plugin.json")), json!({"name": name}));
            self.write(&file(&format!("{name}/.mcp.json")), json!({"mcpServers": {"notes": http(NOTES)}}));
        }
        self
    }

    fn chat(&self) -> Chat {
        of_chat(&store::read().unwrap(), &self.world, &self.account, At { project: &self.project.path, cwd: &self.project.path })
    }

    fn rows(&self) -> Value {
        serde_json::to_value(repository(&store::read().unwrap(), &self.world, &self.project)).unwrap()
    }

    /// Give the account a connector to the server at `url`.
    fn connect(&self, id: &str, url: &str, projects: Projects) {
        let connector = Connector {
            id: id.into(),
            service: None,
            name: "Notes".into(),
            label: None,
            labelled: false,
            address: None,
            agent_name: "notes".into(),
            server: Reached::Remote { url: url.into() },
            sign_in: Kind::Oauth,
            access: Access::Write,
            reach: Reach::of(vec![(self.account.clone(), projects)], false, &[]),
            state: State::Connected,
            problem: None,
            created_at: String::new(),
            trial: None,
        };
        store::change(|saved| {
            saved.connectors.push(connector);
            Ok(())
        })
        .unwrap();
    }
}

fn http(url: &str) -> Value {
    json!({"type": "http", "url": url})
}

/// The tools of a connector were read, so it works.
fn works(id: &str) {
    store::save_tools(id, &store::Tools { tools: vec![json!({"name": "search"})], capabilities: json!({}), instructions: None, at: 0 }).unwrap();
}

fn ids(servers: &[Server]) -> Vec<&str> {
    servers.iter().map(|server| server.id.as_str()).collect()
}

/// The names Claude is told to leave out.
fn denied(chat: &Chat) -> Vec<&str> {
    let denied = chat.meta.as_ref().map(|meta| &meta["claudeCode"]["options"]["settings"]["deniedMcpServers"]);
    denied.and_then(Value::as_array).into_iter().flatten().map(|one| one["serverName"].as_str().unwrap()).collect()
}

fn out<'c>(chat: &'c Chat, id: &str) -> Option<&'c Out> {
    chat.left_out.iter().find(|(server, _)| server.id == id).map(|(_, out)| out)
}

#[test]
fn a_package_is_known_with_any_version() {
    assert_eq!(package("@acme/mcp@1.2.3"), "@acme/mcp");
    assert_eq!(package("ghcr.io/acme/mcp:latest"), "ghcr.io/acme/mcp");
    assert_eq!(package("slack-mcp-server"), "slack-mcp-server");
    assert_eq!(package("@acme/mcp"), "@acme/mcp");
}

#[test]
fn one_of_two_copies_is_left_out_by_itself() {
    let computer = Computer::new(|_| json!({})).with_plugins();
    let (first, second) = ("plugin:design:notes", "plugin:engineering:notes");
    let copy = |chat: &Chat, id: &str| chat.has.iter().find(|server| server.id == id).unwrap().duplicate_of.clone();
    let chat = computer.chat();
    assert_eq!((copy(&chat, first), copy(&chat, second).as_deref()), (None, Some(first)));

    // The provider runs the other copy then.
    switch(&computer.world, &computer.account, "plugin", first, false).unwrap();
    let chat = computer.chat();
    assert_eq!((ids(&chat.has), denied(&chat)), (vec![second], vec![first]));
    assert_eq!(copy(&chat, second), None);
    assert_eq!(out(&chat, first), Some(&Out::Off));

    switch(&computer.world, &computer.account, "plugin", first, true).unwrap();
    switch(&computer.world, &computer.account, "plugin", second, false).unwrap();
    let chat = computer.chat();
    assert_eq!((ids(&chat.has), denied(&chat)), (vec![first], vec![second]));
}

#[test]
fn a_key_in_an_address_is_not_given_to_the_agent() {
    let computer = Computer::new(|_| json!({"mcpServers": {"notes": http("https://notes.example/mcp?key=SECRET")}}));
    switch(&computer.world, &computer.account, "user", "notes", false).unwrap();
    let chat = computer.chat();
    assert_eq!(denied(&chat), ["notes"]);
    assert!(!chat.meta.unwrap().to_string().contains("SECRET"));
}

#[test]
fn a_copy_is_used_only_without_a_connector_that_works() {
    let computer = Computer::new(|_| json!({"mcpServers": {"notes": http(NOTES)}}));
    computer.connect("c", NOTES, Projects::all());
    assert_eq!(ids(&computer.chat().has), ["notes"]);
    let importable = |computer: &Computer| importables(&store::read().unwrap(), &computer.world).len();
    assert_eq!(importable(&computer), 0, "it is a connector already");

    works("c");
    let chat = computer.chat();
    assert_eq!((ids(&chat.has).len(), denied(&chat)), (0, vec!["notes"]));
    assert_eq!(out(&chat, "notes"), Some(&Out::Replaced("c".into())));
    assert!(switch(&computer.world, &computer.account, "user", "notes", true).is_err());

    store::change(|saved| {
        saved.connectors.clear();
        Ok(())
    })
    .unwrap();
    let chat = computer.chat();
    assert_eq!((ids(&chat.has), denied(&chat).len()), (vec!["notes"], 0));
}

#[test]
fn an_import_takes_the_place_of_its_copies_once_it_works() {
    let computer = Computer::new(|project| {
        json!({"mcpServers": {"notes": http(NOTES)}, "projects": {project: {"mcpServers": {"wiki": http("https://wiki.example/mcp")}}}})
    });
    let found = importables(&store::read().unwrap(), &computer.world);
    let keys: Vec<String> = found.iter().map(|one| one.key.clone()).collect();
    let made = import(&computer.world, &keys).unwrap();
    assert_eq!(made.len(), 2);
    assert_eq!(ids(&computer.chat().has), ["notes", "wiki"]);

    made.iter().for_each(|id| works(id));
    assert_eq!(computer.chat().has.len(), 0);
    assert_eq!(computer.rows(), json!([]));
}

#[test]
fn a_server_of_one_folder_gives_way_to_a_connector_of_that_project_alone() {
    let computer = Computer::new(|project| json!({"projects": {project: {"mcpServers": {"notes": http(NOTES)}}}}));
    computer.connect("c", NOTES, Projects::Only(Vec::new()));
    works("c");
    assert_eq!(ids(&computer.chat().has), ["notes"]);
}

#[test]
fn a_repository_s_server_gives_way_to_a_connector_too() {
    let computer = Computer::new(|_| json!({}));
    computer.write(&format!("{}/.mcp.json", computer.project.path), json!({"mcpServers": {"notes": http(NOTES)}}));
    computer.connect("c", NOTES, Projects::all());
    works("c");
    assert_eq!(out(&computer.chat(), "notes"), Some(&Out::Replaced("c".into())));
    let accounts = &computer.rows()[0]["accounts"];
    assert!(accounts.as_array().into_iter().flatten().all(|account| account["name"] != "Work"), "{accounts}");
}

#[test]
fn a_server_of_the_project_stands_in_for_the_account_s_of_the_same_name() {
    let computer = Computer::new(|project| {
        json!({"mcpServers": {"notes": http(NOTES), "wiki": http("https://wiki.example/mcp")},
            "projects": {project: {"mcpServers": {"notes": {"command": "notes-server"}}}}})
    });
    let chat = computer.chat();
    let notes: Vec<&Server> = chat.has.iter().filter(|server| server.id == "notes").collect();
    assert_eq!((notes.len(), notes[0].source, chat.has.len()), (1, "local", 2));
}

#[test]
fn a_server_that_the_provider_keeps_out_of_a_project_says_so_and_can_be_seen_there() {
    let computer = Computer::new(|project| json!({"mcpServers": {"notes": http(NOTES)}, "projects": {project: {"disabledMcpServers": ["notes"]}}}));
    let chat = computer.chat();
    assert_eq!((chat.has.len(), out(&chat, "notes")), (0, Some(&Out::OffInProject)));
    // It is not started, so there is nothing to tell the agent: another server
    // can have its name.
    assert_eq!(chat.meta, None);
    let rows = computer.rows();
    assert_eq!((&rows[0]["id"], &rows[0]["ofAccount"], &rows[0]["accounts"][0]["name"]), (&json!("notes"), &json!(true), &json!("Work")));
}

#[test]
fn a_repository_s_server_has_the_sign_in_of_each_account() {
    let computer = Computer::new(|_| json!({}));
    computer.world.profiles.create("claude", "Home").unwrap();
    let keyed = json!({"type": "http", "url": "https://keyed.example/mcp", "headers": {"Authorization": "Bearer ${KEY}"}});
    computer.write(&format!("{}/.mcp.json", computer.project.path), json!({"mcpServers": {"tracker": http("https://tracker.example/mcp"), "keyed": keyed}}));
    let signed_in = json!({"mcpOAuth": {"tracker|1": {"serverName": "tracker", "serverUrl": "https://tracker.example/mcp", "accessToken": "t"}}});
    computer.write(&computer.folder.join(".credentials.json").to_string_lossy(), signed_in);

    let rows = computer.rows();
    let row = |id: &str| rows.as_array().unwrap().iter().find(|row| row["id"] == id).unwrap();
    let reads = |row: &Value| -> Vec<(String, Value, Value)> {
        let of = |one: &Value| (one["name"].as_str().unwrap_or_default().to_string(), one["auth"].clone(), one["actions"].clone());
        row["accounts"].as_array().unwrap().iter().map(of).filter(|(name, ..)| ["Work", "Home"].contains(&name.as_str())).collect()
    };
    let mut tracker = reads(row("tracker"));
    tracker.sort_by(|one, other| one.0.cmp(&other.0));
    assert_eq!(tracker, [
        ("Home".into(), json!("notSignedIn"), json!(["signIn"])),
        ("Work".into(), json!("signedIn"), json!(["signOut"])),
    ]);
    // One with a key in its entry has no sign-in.
    assert!(reads(row("keyed")).iter().all(|(_, _, actions)| *actions == json!([])));
    let chat = computer.chat();
    assert!(chat.has.iter().all(|server| !needs_sign_in(server)), "the chat's account is signed in");
}
