//! Every `atelier` command, written down once.
//!
//! The chat's labels (`src/workbench/atelier-commands.generated.ts`), each
//! command's `--help` and the agent guidance are all checked against this list, so a
//! command cannot be added in one place and forgotten in the others. Dispatch
//! goes through `check_command` first: a path that is not here is refused, so a
//! command handled somewhere further down but missing from the list cannot be
//! reached at all.

use serde_json::{json, Value};

use crate::workbench::controls;

/// One command: the words after `atelier`, and what it is.
pub struct Spec {
    /// The words after `atelier`, separated by single spaces.
    pub path: &'static str,
    /// What follows the path, as the usage line prints it.
    pub args: &'static str,
    /// One line on what it does.
    pub summary: &'static str,
    /// A whole command line that runs it, for the chat's labels and the docs.
    pub example: &'static str,
    /// `read`, `write`, `delete` or `run`.
    pub effect: &'static str,
    /// `agent` when a chat's agent runs it, `owner` when a person does.
    pub audience: &'static str,
    /// The library item that teaches an agent command.
    pub guide: Option<&'static str>,
}

const fn owner(path: &'static str, args: &'static str, summary: &'static str, example: &'static str, effect: &'static str) -> Spec {
    Spec { path, args, summary, example, effect, audience: "owner", guide: None }
}

const fn agent(guide: &'static str, path: &'static str, args: &'static str, summary: &'static str, example: &'static str, effect: &'static str) -> Spec {
    Spec { path, args, summary, example, effect, audience: "agent", guide: Some(guide) }
}

const RULES: &str = "atelier-presentation";
const TASKS: &str = "atelier-tasks";
const GRIDS: &str = "atelier-grids";
const BROWSER: &str = "atelier-browser";
const LIBRARY: &str = "atelier-library";
const MEMORY: &str = "atelier-memory";
const WORKERS: &str = "atelier-workers";
const LEDGER: &str = "atelier-ledger";
const WORKFLOWS: &str = "atelier-workflows";
const CHATS: &str = "atelier-chats";
const PROJECTS: &str = "atelier-projects";
const SETTINGS: &str = "atelier-settings";
const SUDO: &str = "atelier-sudo";
const SIFT: &str = "atelier-sift";

pub const COMMANDS: &[Spec] = &[
    owner("run", "[--no-browser]", "Start Atelier and open it", "atelier run --no-browser", "run"),
    owner("init", "[folder]", "Configure a project", "atelier init .", "write"),
    owner("where", "", "Show the app's URLs", "atelier where", "read"),
    owner("tools", "", "Show dependencies", "atelier tools", "read"),
    owner("--data-dir", "", "Show the data directory", "atelier --data-dir", "read"),
    owner("help", "", "Show help", "atelier help", "read"),
    owner("version", "", "Show the version", "atelier version", "read"),
    agent(RULES, "commands", "[--json]", "List every atelier command", "atelier commands --json", "read"),
    owner("hook", "NAME", "Run a session hook named in a project's settings", "atelier hook doing", "run"),
    owner("service status", "", "Show whether Atelier starts at login", "atelier service status", "read"),
    owner("service install", "", "Start Atelier at login", "atelier service install", "write"),
    owner("service uninstall", "", "Disable starting Atelier at login", "atelier service uninstall", "write"),
    owner("remote status", "", "Show remote access status", "atelier remote status", "read"),
    owner("remote install", "[--yes]", "Install private remote access", "atelier remote install", "write"),
    owner("sudo setup", "[--yes]", "Set up root access for chats (asks for your password once)", "atelier sudo setup", "write"),
    owner("sudo disable", "[--yes]", "Disable root access for chats (asks for your password once)", "atelier sudo disable", "write"),
    owner("sudo enroll-code", "[--json]", "Print a setup code for adding a passkey (run as root)", "atelier sudo enroll-code", "write"),
    owner("sudo serve", "[--socket PATH] [--state DIR] [--rp-id NAME]...", "Run the root helper service (runs as root)", "atelier sudo serve", "run"),
    owner("sudo approve", "ID", "Approve a grant with a passkey assertion on stdin", "atelier sudo approve g1a2b3c4d < assertion.json", "write"),
    owner("sudo deny", "ID", "Deny a grant that is waiting", "atelier sudo deny g1a2b3c4d", "write"),
    owner("sudo revoke", "ID", "End an approved grant now", "atelier sudo revoke g1a2b3c4d", "write"),
    owner("sudo undo", "ID", "Undo every change a grant made", "atelier sudo undo g1a2b3c4d", "write"),
    agent(SUDO, "sudo request", "[--json]", "Ask the user for root access from JSON on stdin", "atelier sudo request < grant.json", "write"),
    agent(SUDO, "sudo wait", "ID [--timeout SECONDS]", "Wait for the user to answer a grant", "atelier sudo wait g1a2b3c4d", "read"),
    agent(SUDO, "sudo status", "ID", "Show a grant and what it changed", "atelier sudo status g1a2b3c4d", "read"),
    agent(SUDO, "sudo list", "", "List root access grants", "atelier sudo list", "read"),
    agent(SUDO, "sudo extend", "ID [--json]", "Request additional permissions for a grant from JSON on stdin", "atelier sudo extend g1a2b3c4d < more.json", "write"),
    agent(SUDO, "sudo package", "install|reinstall|remove ID PACKAGE...", "Install, reinstall or remove packages a grant lists", "atelier sudo package install g1a2b3c4d pipewire", "run"),
    agent(SUDO, "sudo service", "ID ACTION NAME", "Start, stop, restart, reload, enable or disable a service a grant lists", "atelier sudo service g1a2b3c4d restart wireplumber", "run"),
    agent(SUDO, "sudo write", "ID PATH", "Write a file a grant lists from stdin", "atelier sudo write g1a2b3c4d /etc/pipewire/pipewire.conf < pipewire.conf", "write"),
    agent(SUDO, "sudo run", "ID -- COMMAND...", "Run a command the grant names, or any command under a full-access grant", "atelier sudo run g1a2b3c4d -- grub2-mkconfig -o /boot/grub2/grub.cfg", "run"),
    agent(SUDO, "sudo log", "ID", "Print the audit log of a grant", "atelier sudo log g1a2b3c4d", "read"),
    agent(RULES, "tool present widget", "[--input FILE]", "Show a widget in the chat from JSON", "atelier tool present widget --input widget.json", "write"),
    agent(RULES, "tool present image", "--file PATH --alt TEXT", "Show an image in the chat", "atelier tool present image --file screen.png --alt screen", "write"),
    agent(RULES, "tool present compare", "--before PATH --after PATH --before-alt TEXT --after-alt TEXT", "Show a before and after comparison in the chat", "atelier tool present compare --before old.png --after new.png --before-alt old --after-alt new", "write"),
    agent(RULES, "tool present artifact", "--file FILE", "Show a diagram, scene or mockup in the chat", "atelier tool present artifact --file report.json", "write"),
    agent(BROWSER, "tool screen-check capture", "--recipe FILE | --window-id ID | --target IMAGE", "Capture a screenshot once the page is idle, or save an image, as an asset", "atelier tool screen-check capture --recipe recipe.json", "run"),
    agent(BROWSER, "tool screen-check check", "--recipe FILE | --window-id ID | --target IMAGE", "Capture a screen as an asset to check", "atelier tool screen-check check --recipe recipe.json", "run"),
    agent(BROWSER, "tool screen-check windows", "", "List native windows a screen check can capture", "atelier tool screen-check windows", "read"),
    agent(BROWSER, "tool screen-check compare", "--before PATH --after PATH", "Compare two images and store their difference", "atelier tool screen-check compare --before old.png --after new.png", "run"),
    agent(BROWSER, "tool chrome up", "[--headless]", "Start this worktree's private Chrome", "atelier tool chrome up", "run"),
    agent(BROWSER, "tool chrome env", "", "Print the CDP address of this worktree's Chrome", "atelier tool chrome env", "read"),
    agent(BROWSER, "tool chrome status", "", "Show whether this worktree's Chrome is running", "atelier tool chrome status", "read"),
    agent(BROWSER, "tool chrome down", "[--wipe]", "Stop this worktree's Chrome", "atelier tool chrome down", "run"),
    agent(BROWSER, "tool chrome mcp", "[--headed] [--cwd DIR]", "Serve this worktree's Chrome to an MCP client", "atelier tool chrome mcp", "run"),
    agent(LIBRARY, "tool skills locations", "[--project PATH]", "Print library file paths", "atelier tool skills locations", "read"),
    agent(LIBRARY, "tool skills list", "", "Print the library items that apply in this folder", "atelier tool skills list", "read"),
    agent(LIBRARY, "tool skills read", "REVISION ID [RESOURCE]", "Read a skill pinned for this chat", "atelier tool skills read 5ce0852b atelier-reference", "read"),
    agent(LIBRARY, "tool skills mcp", "REVISION", "Serve pinned skills to an MCP client", "atelier tool skills mcp 5ce0852b", "run"),
    agent(MEMORY, "tool memory locations", "", "Print memory storage paths", "atelier tool memory locations", "read"),
    agent(MEMORY, "tool memory list", "[--scope global|project] [--json]", "List saved memories", "atelier tool memory list", "read"),
    agent(MEMORY, "tool memory show", "ID [--scope global|project] [--json]", "Read one memory", "atelier tool memory show port", "read"),
    agent(MEMORY, "tool memory add", "ID --scope global|project --description TEXT [--type TYPE] (--body TEXT | --body-file PATH | --body -)", "Save a memory", "atelier tool memory add port --scope project --description Port --body 3008", "write"),
    agent(MEMORY, "tool memory edit", "ID [--scope global|project] [--rename NEW-ID] [--description TEXT] [--type TYPE] [--body TEXT]", "Change a memory", "atelier tool memory edit port --body 3009", "write"),
    agent(MEMORY, "tool memory remove", "ID [--scope global|project]", "Remove a memory", "atelier tool memory remove port", "delete"),
    agent(WORKERS, "tool worker start", "--title TITLE [--brief FILE | --text TEXT] [--despite N --reason TEXT]", "Start a worker chat from an orchestrator", "atelier tool worker start --title Tests --text Run the tests", "run"),
    agent(WORKERS, "tool worker send", "ID [--urgent | --queue] [--message FILE | --text TEXT] [--despite N --reason TEXT]", "Send a worker chat a message", "atelier tool worker send chat-2 --text Continue", "write"),
    agent(WORKERS, "tool worker cancel", "ID [MESSAGE_ID]", "Cancel messages queued for a worker chat", "atelier tool worker cancel chat-2", "write"),
    agent(WORKERS, "tool worker list", "", "List this orchestrator's workers", "atelier tool worker list", "read"),
    agent(WORKERS, "tool worker read", "ID [--all]", "Read a worker chat's latest turn", "atelier tool worker read chat-2", "read"),
    agent(WORKERS, "tool worker stop", "ID", "Stop a worker chat's turn", "atelier tool worker stop chat-2", "run"),
    agent(WORKERS, "tool worker close", "ID", "Close a worker chat and end its process", "atelier tool worker close chat-2", "run"),
    agent(LEDGER, "tool ledger topic create", "SLUG --name NAME [--summary TEXT]", "Create a ledger topic for an area of work", "atelier tool ledger topic create tiles --name \"Tile lookup speed\"", "write"),
    agent(LEDGER, "tool ledger topic list", "", "List this project's ledger topics", "atelier tool ledger topic list", "read"),
    agent(LEDGER, "tool ledger attach", "SLUG", "Attach this chat to a ledger topic", "atelier tool ledger attach tiles", "write"),
    agent(LEDGER, "tool ledger detach", "SLUG", "Detach this chat from a ledger topic", "atelier tool ledger detach tiles", "write"),
    agent(LEDGER, "tool ledger add", "SLUG [--file FILE]", "Record a ledger entry from JSON", "atelier tool ledger add tiles --file entry.json", "write"),
    agent(LEDGER, "tool ledger fields", "[TYPE]", "List the fields each ledger entry type takes", "atelier tool ledger fields tried", "read"),
    agent(LEDGER, "tool ledger list", "SLUG [--type TYPE]", "List a topic's ledger entries", "atelier tool ledger list tiles", "read"),
    agent(LEDGER, "tool ledger search", "SLUG WORDS [--type TYPE]", "Search a topic's ledger entries", "atelier tool ledger search tiles HashMap", "read"),
    agent(LEDGER, "tool ledger contest", "SLUG N --reason TEXT --evidence TEXT", "Dispute a ledger entry with evidence", "atelier tool ledger contest tiles 3 --reason \"not hashing\" --evidence \"perf: page faults\"", "write"),
    agent(LEDGER, "tool ledger explain", "SLUG N --explanation TEXT --evidence TEXT", "Record why an attempt succeeded or failed", "atelier tool ledger explain tiles 3 --explanation \"hashing 64-byte keys\" --evidence \"perf record\"", "write"),
    agent(LEDGER, "tool ledger finish", "SLUG N [--file FILE]", "Record the outcome of an in-progress entry", "atelier tool ledger finish tiles 4 --file outcome.json", "write"),
    agent(LEDGER, "tool ledger context", "", "Print this chat's ledger context", "atelier tool ledger context", "read"),
    agent(LEDGER, "tool ledger suggest", "TEXT", "List topics related to some text", "atelier tool ledger suggest tile lookup", "read"),
    agent(LEDGER, "tool watcher presets", "", "List the watcher presets this chat can add", "atelier tool watcher presets", "read"),
    agent(LEDGER, "tool watcher preset show", "ID", "Print a watcher preset's prompt and settings", "atelier tool watcher preset show scribe", "read"),
    agent(LEDGER, "tool watcher preset save", "--scope project|install [--file FILE]", "Save a watcher preset from JSON on stdin", "atelier tool watcher preset save --scope project < preset.json", "write"),
    agent(LEDGER, "tool watcher preset delete", "ID --scope project|install", "Delete a saved watcher preset; a built-in goes back to its default", "atelier tool watcher preset delete scribe --scope project", "write"),
    agent(LEDGER, "tool watcher add", "PRESET [--cooldown SECONDS]", "Add a watcher to this chat", "atelier tool watcher add redundancy", "write"),
    agent(LEDGER, "tool watcher list", "", "List this chat's watchers", "atelier tool watcher list", "read"),
    agent(LEDGER, "tool watcher show", "ID", "Print every setting a watcher of this chat runs with", "atelier tool watcher show verification", "read"),
    agent(LEDGER, "tool watcher set", "ID [--every SECONDS] [--tool-calls N] [--events LIST] [--notes-to WHERE] [--file FILE]", "Change when a watcher of this chat runs, where its notes go and its limits", "atelier tool watcher set verification --every 300 --tool-calls 20", "write"),
    agent(LEDGER, "tool watcher pause", "ID", "Pause a watcher", "atelier tool watcher pause redundancy", "write"),
    agent(LEDGER, "tool watcher resume", "ID", "Resume a paused watcher", "atelier tool watcher resume redundancy", "write"),
    agent(LEDGER, "tool watcher run", "ID", "Run a watcher now", "atelier tool watcher run redundancy", "run"),
    agent(LEDGER, "tool watcher runs", "ID", "List a watcher's recent runs", "atelier tool watcher runs redundancy", "read"),
    agent(LEDGER, "tool watcher remove", "ID", "Remove a watcher from this chat", "atelier tool watcher remove redundancy", "write"),
    agent(LEDGER, "tool watcher notes", "", "List the watcher notes sent to or about this chat", "atelier tool watcher notes", "read"),
    agent(LEDGER, "tool watcher dismiss", "NOTE --reason TEXT", "Dismiss a watcher note with the reason it is wrong or not needed", "atelier tool watcher dismiss 4 --reason \"the patch is in the timed build\"", "write"),
    agent(TASKS, "task types", "[TYPE]", "List task types, or print one type's payloads", "atelier task types feature", "read"),
    agent(TASKS, "task types create", "[--scope install|project]", "Add a task type from JSON on stdin", "atelier task types create < type.json", "write"),
    agent(TASKS, "task types edit", "TYPE [--scope install|project]", "Change a task type from JSON on stdin", "atelier task types edit feature < type.json", "write"),
    agent(TASKS, "task types disable", "TYPE [--item ID] [--scope install|project]", "Disable a task type or one of its items", "atelier task types disable docs", "write"),
    agent(TASKS, "task types enable", "TYPE [--item ID] [--scope install|project]", "Enable a task type or one of its items", "atelier task types enable docs", "write"),
    agent(TASKS, "task types undo", "[--scope install|project]", "Undo the last task type change", "atelier task types undo", "write"),
    agent(TASKS, "task create", "[--input FILE]", "Create a task from JSON on stdin", "atelier task create < task.json", "write"),
    agent(TASKS, "task propose", "[--input FILE]", "Propose a task to the user from JSON on stdin", "atelier task propose < task.json", "write"),
    agent(TASKS, "task start", "N", "Start a task", "atelier task start 12", "run"),
    agent(TASKS, "task check", "N ITEM", "Run an item's checks and mark it done when all pass", "atelier task check 12 export", "run"),
    agent(TASKS, "task block", "N --cause TEXT --needs TEXT", "Block a task", "atelier task block 12 --cause CI is down --needs CI back", "write"),
    agent(TASKS, "task unblock", "N", "Unblock a task", "atelier task unblock 12", "write"),
    agent(TASKS, "task amend", "N [--input FILE]", "Change a task's plan from JSON on stdin", "atelier task amend 12 < plan.json", "write"),
    agent(TASKS, "task done", "N [--input FILE]", "Finish a task from JSON on stdin", "atelier task done 12 < done.json", "write"),
    agent(TASKS, "task cancel", "N --reason TEXT", "Cancel a task", "atelier task cancel 12 --reason Not needed", "write"),
    agent(TASKS, "task take", "N", "Take over a task from another chat", "atelier task take 12", "write"),
    agent(TASKS, "task note", "N --text TEXT", "Leave a note on a task", "atelier task note 12 --text Check the logs", "write"),
    agent(TASKS, "task list", "[--all]", "List this chat's tasks", "atelier task list", "read"),
    agent(TASKS, "task show", "N", "Show a task", "atelier task show 12", "read"),
    agent(GRIDS, "grid list", "[--rows]", "List coverage grids", "atelier grid list", "read"),
    agent(GRIDS, "grid show", "SLUG [ROW COL]", "Read a grid or one cell", "atelier grid show login", "read"),
    agent(GRIDS, "grid next", "SLUG [--row ROW | --col COL] [--batch N]", "Read the next cells to work on", "atelier grid next login", "read"),
    agent(GRIDS, "grid template list", "", "List grid templates", "atelier grid template list", "read"),
    agent(GRIDS, "grid template set", "NAME [--input FILE]", "Save a grid template from JSON on stdin", "atelier grid template set web < template.json", "write"),
    agent(GRIDS, "grid draft", "[--input FILE]", "Draft a grid from JSON on stdin", "atelier grid draft < grid.json", "write"),
    agent(GRIDS, "grid checks", "SLUG [--input FILE]", "Set a grid's column checks from JSON on stdin", "atelier grid checks login < checks.json", "write"),
    agent(GRIDS, "grid change", "SLUG [--input FILE]", "Add or remove a grid's rows and columns", "atelier grid change login < change.json", "write"),
    agent(GRIDS, "grid order", "SLUG [--input FILE]", "Set a grid's working order", "atelier grid order login < order.json", "write"),
    agent(GRIDS, "grid cases", "SLUG ROW COL [--input FILE]", "Set a cell's cases", "atelier grid cases login mobile proof < cases.json", "write"),
    agent(GRIDS, "grid review", "SLUG ROW COL", "Ask a new agent to find missing test cases for a cell", "atelier grid review login mobile proof", "run"),
    agent(GRIDS, "grid discover", "SLUG", "Rerun a grid's row search", "atelier grid discover login", "run"),
    agent(GRIDS, "grid prove", "SLUG ROW COL [--input FILE]", "Run a cell's checks and mark it proved when they pass", "atelier grid prove login mobile proof < proof.json", "run"),
    agent(GRIDS, "grid verify", "SLUG [ROW COL]", "Rerun the checks of proved cells", "atelier grid verify login", "run"),
    agent(GRIDS, "grid na", "SLUG ROW COL --reason TEXT", "Mark a cell N/A", "atelier grid na login mobile proof --reason No phone", "write"),
    agent(GRIDS, "grid pass", "SLUG ROW COL [--note TEXT]", "Pass a cell in an audit", "atelier grid pass login mobile proof", "write"),
    agent(GRIDS, "grid note", "SLUG [--row ROW] [--col COL] --text TEXT", "Leave a note on a grid", "atelier grid note login --text Slow", "write"),
    agent(GRIDS, "grid reopen", "SLUG ROW COL --reason TEXT", "Reopen a cell", "atelier grid reopen login mobile proof --reason Broke", "write"),
    agent(GRIDS, "grid audit", "SLUG [--done]", "List the proved cells to audit", "atelier grid audit login", "read"),
    agent(GRIDS, "case", "SLUG/ROW/COL/CASE -- COMMAND", "Run a grid case's command and print its CASE line", "atelier case login/mobile/proof/one -- npm test", "run"),
    agent(WORKFLOWS, "workflow show", "[ID [--json]]", "Show a workflow (with --json, in the format save accepts), or with no ID the current run's workflow", "atelier workflow show review", "read"),
    agent(WORKFLOWS, "workflow done", "OUTCOME", "Finish the run's current stage with an outcome", "atelier workflow done pass", "write"),
    agent(WORKFLOWS, "workflow wait", "--minutes N --for TEXT", "Wait in the current stage", "atelier workflow wait --minutes 10 --for CI", "write"),
    agent(WORKFLOWS, "workflow block", "--needs TEXT", "Stop the run for the user", "atelier workflow block --needs A token", "write"),
    agent(WORKFLOWS, "workflow list", "", "List this project's workflows", "atelier workflow list", "read"),
    agent(WORKFLOWS, "workflow save", "[--input FILE]", "Add or replace a workflow from JSON on stdin", "atelier workflow save < review.json", "write"),
    agent(WORKFLOWS, "workflow delete", "ID", "Delete a workflow", "atelier workflow delete review", "delete"),
    agent(WORKFLOWS, "workflow start", "ID [--item JSON]", "Start a run of a workflow", "atelier workflow start review", "run"),
    agent(WORKFLOWS, "workflow runs", "", "List this project's workflow runs", "atelier workflow runs", "read"),
    agent(WORKFLOWS, "workflow stop", "RUN", "Stop a workflow run", "atelier workflow stop run-1", "run"),
    agent(CHATS, "chat list", "[--all]", "List this project's chats", "atelier chat list", "read"),
    agent(CHATS, "chat read", "ID [--message ITEM-ID]", "Read a whole chat, or one item of it, such as a message or a tool call", "atelier chat read chat-1", "read"),
    agent(CHATS, "chat rename", "ID TITLE", "Rename a chat", "atelier chat rename chat-1 Login fix", "write"),
    agent(CHATS, "chat reload", "", "Reload this chat's guidance and tools without closing the conversation", "atelier chat reload", "run"),
    agent(CHATS, "chat who", "[--all]", "List this project's other active chats and the files each edited lately", "atelier chat who", "read"),
    agent(CHATS, "chat send", "ID [--urgent | --queue] [--reply-to MSG] [--text TEXT | --message FILE]", "Send another chat a message", "atelier chat send chat-2 --text I renamed login()", "write"),
    agent(CHATS, "chat move", "NAME|PATH | --new BRANCH", "Move this chat to another worktree when its turn ends", "atelier chat move --new fix/login", "write"),
    agent(PROJECTS, "project list", "", "List the projects", "atelier project list", "read"),
    agent(PROJECTS, "project show", "", "Show the current project", "atelier project show", "read"),
    agent(PROJECTS, "project set", "[--input FILE]", "Change the project settings named in the JSON on stdin", "atelier project set < changes.json", "write"),
    agent(PROJECTS, "worktree list", "", "List this project's worktrees", "atelier worktree list", "read"),
    agent(PROJECTS, "worktree delete", "PATH [--force]", "Delete a worktree and its folder", "atelier worktree delete ../repo-job", "delete"),
    agent(SIFT, "sift videos", "[--search TEXT] [--list LIST] [--topic NAME] [--limit N]", "List or search Sift's videos with their scores", "atelier sift videos --search rice prices", "read"),
    agent(SIFT, "sift show", "ID", "Show a video's score, summary, points, claims and chapters", "atelier sift show yt:dQw4w9WgXcQ", "read"),
    agent(SIFT, "sift transcript", "ID [--original]", "Print a video's transcript with the time of each line", "atelier sift transcript yt:dQw4w9WgXcQ", "read"),
    agent(SIFT, "sift rate", "ID like|dislike|none", "Like or dislike a video, or remove the rating", "atelier sift rate yt:dQw4w9WgXcQ like", "write"),
    agent(SIFT, "sift save", "ID [--remove]", "Save a video to the library, or remove it from there", "atelier sift save yt:dQw4w9WgXcQ", "write"),
    agent(SIFT, "sift score", "ID", "Score a video now, ahead of the queue", "atelier sift score yt:dQw4w9WgXcQ", "run"),
    agent(SIFT, "sift topic list", "", "List the topics Sift searches", "atelier sift topic list", "read"),
    agent(SIFT, "sift topic add", "NAME [--notes TEXT]", "Add a topic to search", "atelier sift topic add Railways --notes Freight only", "write"),
    agent(SIFT, "sift topic edit", "NAME [--name NEW] [--notes TEXT] [--enable | --disable]", "Rename a topic, change its notes, or enable or disable its search", "atelier sift topic edit Railways --disable", "write"),
    agent(SIFT, "sift topic delete", "NAME", "Delete a topic and its unscored videos", "atelier sift topic delete Railways", "delete"),
    agent(SIFT, "sift settings show", "", "Print Sift's settings as JSON", "atelier sift settings show", "read"),
    agent(SIFT, "sift settings set", "[--input FILE]", "Change the Sift settings named in the JSON on stdin", "atelier sift settings set < changes.json", "write"),
    agent(LIBRARY, "library list", "[--scope global|project]", "List instructions, skills and styles", "atelier library list", "read"),
    agent(LIBRARY, "library show", "ID", "Show a library item", "atelier library show deploy-notes", "read"),
    agent(LIBRARY, "library save", "--scope global|project [--input FILE]", "Add or replace a library item from JSON on stdin", "atelier library save --scope project < item.json", "write"),
    agent(LIBRARY, "library delete", "ID --scope global|project", "Delete a library item", "atelier library delete deploy-notes --scope project", "delete"),
    agent(SETTINGS, "settings list", "", "List the settings an agent may read and change", "atelier settings list", "read"),
    agent(SETTINGS, "settings get", "NAME", "Print one group of settings as JSON", "atelier settings get search", "read"),
    agent(SETTINGS, "settings set", "NAME [--input FILE]", "Replace one group of settings from JSON on stdin", "atelier settings set search < search.json", "write"),
    agent(SETTINGS, "app controls", "[--json]", "List the app's settings: what each changes, where it is and who can change it", "atelier app controls --json", "read"),
    agent(SETTINGS, "app find", "TEXT [--json]", "Search settings by description", "atelier app find sign in to an mcp server", "read"),
    agent(SETTINGS, "app show", "CONTROL [NAME=VALUE ...]", "Show one of the app's controls to the user in the chat", "atelier app show setting group=new-chat", "read"),
    agent(SETTINGS, "connector list", "[WORDS] [--provider PROVIDER] [--json]", "List the connectors and MCP servers this chat has, those that need the user first, and the services the user can connect", "atelier connector list calendar", "read"),
    agent(SETTINGS, "connector show", "NAME|ADDRESS|COMMAND", "Show the user a connector or an MCP server in the chat, to connect it, sign in or turn it on", "atelier connector show slack", "read"),
    agent(SETTINGS, "mcp list", "[WORDS] [--provider PROVIDER] [--json]", "The same as connector list", "atelier mcp list", "read"),
    agent(SETTINGS, "mcp login", "ID [--provider PROVIDER]", "Show the user the sign-in for a connector or an MCP server", "atelier mcp login linear", "read"),
    agent(SETTINGS, "mcp logout", "ID [--provider PROVIDER]", "Show the user the sign-out for a connector or an MCP server", "atelier mcp logout linear", "read"),
    agent(SETTINGS, "plugin list", "[--provider PROVIDER] [--json]", "List an account's plugins and whether each is enabled", "atelier plugin list", "read"),
    agent(SETTINGS, "plugin find", "WORDS [--provider PROVIDER] [--json]", "Search the plugins the user can install", "atelier plugin find code review", "read"),
    agent(SETTINGS, "plugin show", "ID [--provider PROVIDER]", "Show the user a plugin in the chat, to install it or turn it on", "atelier plugin show skilltap@market", "read"),
    agent(SETTINGS, "plugin enable", "ID [--provider PROVIDER]", "Enable a plugin", "atelier plugin enable skilltap@market", "write"),
    agent(SETTINGS, "plugin disable", "ID [--provider PROVIDER]", "Disable a plugin", "atelier plugin disable skilltap@market", "write"),
];

/// Areas reached as `atelier tool AREA …` as well as `atelier AREA …`.
const TOOL_ALIASES: &[&str] = &["task", "grid", "case", "workflow", "chat", "project", "worktree", "library", "settings", "app", "connector", "mcp", "plugin"];

/// The list as `atelier commands --json` prints it.
pub fn json() -> Value {
    Value::Array(
        COMMANDS
            .iter()
            .map(|c| {
                json!({
                    "path": c.path, "args": c.args, "summary": c.summary, "example": c.example,
                    "effect": c.effect, "audience": c.audience, "guide": c.guide,
                })
            })
            .collect(),
    )
}

fn usage_line(spec: &Spec) -> String {
    if spec.args.is_empty() {
        format!("atelier {}", spec.path)
    } else {
        format!("atelier {} {}", spec.path, spec.args)
    }
}

/// The help one command prints: its usage line and summary.
pub fn help_for(spec: &Spec) -> String {
    format!("usage: {}\n  {}\n{}{}", usage_line(spec), spec.summary, providers(spec.path), more(spec.guide))
}

/// What `PROVIDER` may be in the commands of the area `path` is in, or nothing
/// for an area without it.
fn providers(path: &str) -> String {
    let ids = match path.split(' ').next() {
        Some("connector" | "mcp") => controls::with_connectors(),
        Some("plugin") => controls::with_plugins(),
        _ => return String::new(),
    };
    format!("PROVIDER: {}. Without it, the provider of the chat this runs in, else the default provider.\n", ids.join(", "))
}

/// Where the detail behind a command is: the library skill that teaches it.
fn more(guide: Option<&str>) -> String {
    match guide {
        // The always-on rules carry the rest; the presenter's detail is a skill.
        Some(RULES) => "Details: the atelier-reference skill.\n".into(),
        Some(TASKS) | None => String::new(),
        Some(id) => format!("Details: the {id} skill.\n"),
    }
}

/// Every command under `prefix`, one usage line and summary each.
pub fn area_help(prefix: &str) -> String {
    let mut out = format!("usage: atelier {prefix} <command>\n");
    for spec in COMMANDS.iter().filter(|c| c.path.starts_with(&format!("{prefix} "))) {
        out.push_str(&format!("  {}\n      {}\n", usage_line(spec), spec.summary));
    }
    let guide = COMMANDS.iter().find(|c| c.path.starts_with(&format!("{prefix} "))).and_then(|c| c.guide);
    out + &providers(prefix) + &more(guide)
}

fn is_help(word: Option<&String>) -> bool {
    matches!(word.map(String::as_str), Some("--help" | "-h" | "help"))
}

/// The arguments with `tool` dropped in front of an area that is also a word
/// of its own, so both spellings reach one command.
fn canonical(args: &[String]) -> Vec<String> {
    match args {
        [tool, area, rest @ ..] if tool == "tool" && TOOL_ALIASES.contains(&area.as_str()) => {
            std::iter::once(area.clone()).chain(rest.iter().cloned()).collect()
        }
        [service, remove, rest @ ..] if service == "service" && remove == "remove" => {
            ["service".to_string(), "uninstall".to_string()].into_iter().chain(rest.iter().cloned()).collect()
        }
        _ => args.to_vec(),
    }
}

/// The listed command `words` start with, longest first.
fn matched(words: &[String]) -> Option<&'static Spec> {
    COMMANDS
        .iter()
        .filter(|spec| {
            let path: Vec<&str> = spec.path.split(' ').collect();
            path.len() <= words.len() && path.iter().zip(words).all(|(p, w)| *p == w)
        })
        .max_by_key(|spec| spec.path.split(' ').count())
}

/// Whether `words` name an area: a prefix of a listed path, longer than it.
fn area(words: &[String]) -> bool {
    let prefix = words.join(" ");
    !prefix.is_empty() && COMMANDS.iter().any(|c| c.path.starts_with(&format!("{prefix} ")))
}

/// What happens before dispatch.
pub enum CommandCheck {
    /// The list has nothing to say: hand the arguments on.
    Pass(Vec<String>),
    /// Answered here, with this exit code.
    Done(i32),
}

/// Answer `--help`, `commands`, an area with no command, and anything that is
/// not listed, before any command runs.
pub fn check_command(args: &[String]) -> CommandCheck {
    let words = canonical(args);
    let Some(first) = words.first().cloned() else { return CommandCheck::Pass(words) };
    // The program's own flags are commands of their own.
    let words: Vec<String> = match first.as_str() {
        "--help" | "-h" => std::iter::once("help".to_string()).chain(words[1..].iter().cloned()).collect(),
        "--version" | "-V" => std::iter::once("version".to_string()).chain(words[1..].iter().cloned()).collect(),
        _ => words,
    };
    if let Some(spec) = matched(&words) {
        let depth = spec.path.split(' ').count();
        if is_help(words.get(depth)) && !(spec.path == "help" && words.len() == 1) {
            print!("{}", help_for(spec));
            return CommandCheck::Done(0);
        }
        if spec.path == "commands" {
            match words.get(1).map(String::as_str) {
                Some("--json") => println!("{}", serde_json::to_string_pretty(&json()).unwrap_or_default()),
                None => COMMANDS.iter().for_each(|c| println!("{:<34} {}", usage_line(c).chars().take(34).collect::<String>(), c.summary)),
                Some(other) => {
                    eprintln!("atelier: unknown command `{other}`.\n{}", help_for(spec));
                    return CommandCheck::Done(2);
                }
            }
            return CommandCheck::Done(0);
        }
        return CommandCheck::Pass(words);
    }
    // An area alone, or asked for its help, lists what it holds. `service`
    // and `remote` alone ask for their status, as they always have.
    let mut depth = words.len();
    while depth > 0 && !area(&words[..depth]) {
        depth -= 1;
    }
    if depth > 0 {
        let prefix = words[..depth].join(" ");
        let next = words.get(depth);
        if next.is_none() && matches!(prefix.as_str(), "service" | "remote") {
            return CommandCheck::Pass(words);
        }
        if next.is_none() || is_help(next) {
            print!("{}", area_help(&prefix));
            return CommandCheck::Done(0);
        }
        // A flag where a command would be goes to the area itself
        // (`atelier tool screen-check --schema`).
        if next.is_some_and(|w| w.starts_with('-')) {
            return CommandCheck::Pass(words);
        }
        eprintln!("atelier: unknown command `{}`.\n{}", next.unwrap(), area_help(&prefix));
        return CommandCheck::Done(2);
    }
    eprintln!("atelier: unknown command `{first}`.\nRun `atelier commands` to list every command.");
    CommandCheck::Done(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn the_longest_listed_path_wins() {
        assert_eq!(matched(&words("task types create")).unwrap().path, "task types create");
        assert_eq!(matched(&words("task types feature")).unwrap().path, "task types");
        assert!(matched(&words("task frobnicate")).is_none());
    }

    #[test]
    fn the_tool_prefix_is_dropped_for_an_area_of_its_own() {
        assert_eq!(canonical(&words("tool task show 1")), words("task show 1"));
        assert_eq!(canonical(&words("tool memory list")), words("tool memory list"));
    }

    #[test]
    fn every_path_is_unique_and_every_example_runs_its_path() {
        let mut seen = std::collections::BTreeSet::new();
        for spec in COMMANDS {
            assert!(seen.insert(spec.path), "{} is listed twice", spec.path);
            assert!(spec.example.starts_with(&format!("atelier {}", spec.path)), "{}", spec.path);
        }
    }
}
