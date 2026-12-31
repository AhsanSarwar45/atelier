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
#[derive(Copy,Clone)]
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

pub(crate) mod guides;

const ACCOUNTS: &str = "atelier-accounts";
const REVIEWS: &str = "atelier-reviews";
const ACTIVITY: &str = "atelier-activity";
const RECOVERY: &str = "atelier-recovery";
const DEVICES: &str = "atelier-devices";
const CONNECTORS: &str = "atelier-connectors";
const FILES: &str = "atelier-files";
const GIT: &str = "atelier-git";
const TERMINAL: &str = "atelier-terminal";
const SYSTEM: &str = "atelier-system";
const TASK_TOOLS: &str = "atelier-task-tools";
const REFERENCE: &str = "atelier-reference";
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

pub const ORIGINAL: &[Spec] = &[
    owner("run", "[--no-browser]", "Start Atelier and open it", "atelier run --no-browser", "run"),
    owner("init", "[folder]", "Configure a project", "atelier init .", "write"),
    owner("where", "", "Show the app's URLs", "atelier where", "read"),
    owner("tools", "", "Show dependencies", "atelier tools", "read"),
    owner("--data-dir", "", "Show the data directory", "atelier --data-dir", "read"),
    owner("help", "", "Show help", "atelier help", "read"),
    owner("version", "", "Show the version", "atelier version", "read"),
    agent(REFERENCE, "commands", "[--groups] [--json]", "List commands or browse groups and their guides", "atelier commands --json", "read"),
    owner("hook", "NAME", "Run a session hook named in a project's settings", "atelier hook doing", "run"),
    agent(SYSTEM, "service status", "", "Show whether Atelier starts at login", "atelier service status", "read"),
    agent(SYSTEM, "service install", "", "Start Atelier at login", "atelier service install", "write"),
    agent(SYSTEM, "service uninstall", "", "Disable starting Atelier at login", "atelier service uninstall", "write"),
    agent(SYSTEM, "remote status", "", "Show remote access status", "atelier remote status", "read"),
    owner("remote install", "[--yes]", "Install private remote access", "atelier remote install", "write"),
    owner("sudo setup", "[--yes]", "Set up root access for chats (asks for your password once)", "atelier sudo setup", "write"),
    owner("sudo disable", "[--yes]", "Disable root access for chats (asks for your password once)", "atelier sudo disable", "write"),
    owner("sudo enroll-code", "[--json]", "Print a setup code for adding a passkey (run as root)", "atelier sudo enroll-code", "write"),
    owner("sudo serve", "[--socket PATH] [--state DIR] [--rp-id NAME]...", "Run the root helper service (runs as root)", "atelier sudo serve", "run"),
    owner("sudo approve", "ID", "Approve a grant with a passkey assertion on stdin", "atelier sudo approve g1a2b3c4d < assertion.json", "write"),
    owner("sudo deny", "ID", "Deny a grant that is waiting", "atelier sudo deny g1a2b3c4d", "write"),
    agent(SUDO, "sudo revoke", "ID", "End an approved grant now", "atelier sudo revoke g1a2b3c4d", "write"),
    agent(SUDO, "sudo undo", "ID", "Undo every change a grant made", "atelier sudo undo g1a2b3c4d", "write"),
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
    agent(REFERENCE, "tool present widget", "[--input FILE]", "Show a widget in the chat from JSON", "atelier tool present widget --input widget.json", "write"),
    agent(REFERENCE, "tool present image", "--file PATH --alt TEXT", "Show an image in the chat", "atelier tool present image --file screen.png --alt screen", "write"),
    agent(REFERENCE, "tool present compare", "--before PATH --after PATH --before-alt TEXT --after-alt TEXT", "Show a before and after comparison in the chat", "atelier tool present compare --before old.png --after new.png --before-alt old --after-alt new", "write"),
    agent(REFERENCE, "tool present artifact", "--file FILE", "Show a diagram, scene or mockup in the chat", "atelier tool present artifact --file report.json", "write"),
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
    agent(TASK_TOOLS, "task types", "[TYPE]", "List task types, or print one type's payloads", "atelier task types feature", "read"),
    agent(TASK_TOOLS, "task types create", "[--scope install|project]", "Add a task type from JSON on stdin", "atelier task types create < type.json", "write"),
    agent(TASK_TOOLS, "task types edit", "TYPE [--scope install|project]", "Change a task type from JSON on stdin", "atelier task types edit feature < type.json", "write"),
    agent(TASK_TOOLS, "task types disable", "TYPE [--item ID] [--scope install|project]", "Disable a task type or one of its items", "atelier task types disable docs", "write"),
    agent(TASK_TOOLS, "task types enable", "TYPE [--item ID] [--scope install|project]", "Enable a task type or one of its items", "atelier task types enable docs", "write"),
    agent(TASK_TOOLS, "task types undo", "[--scope install|project]", "Undo the last task type change", "atelier task types undo", "write"),
    agent(TASK_TOOLS, "task create", "[--input FILE]", "Create a task from JSON on stdin", "atelier task create < task.json", "write"),
    agent(TASK_TOOLS, "task propose", "[--input FILE]", "Propose a task to the user from JSON on stdin", "atelier task propose < task.json", "write"),
    agent(TASK_TOOLS, "task start", "N", "Start a task", "atelier task start 12", "run"),
    agent(TASK_TOOLS, "task check", "N ITEM", "Run an item's checks and mark it done when all pass", "atelier task check 12 export", "run"),
    agent(TASK_TOOLS, "task block", "N --cause TEXT --needs TEXT", "Block a task", "atelier task block 12 --cause CI is down --needs CI back", "write"),
    agent(TASK_TOOLS, "task unblock", "N", "Unblock a task", "atelier task unblock 12", "write"),
    agent(TASK_TOOLS, "task amend", "N [--input FILE]", "Change a task's plan from JSON on stdin", "atelier task amend 12 < plan.json", "write"),
    agent(TASK_TOOLS, "task done", "N [--input FILE]", "Finish a task from JSON on stdin", "atelier task done 12 < done.json", "write"),
    agent(TASK_TOOLS, "task cancel", "N --reason TEXT", "Cancel a task", "atelier task cancel 12 --reason Not needed", "write"),
    agent(TASK_TOOLS, "task take", "N", "Take over a task from another chat", "atelier task take 12", "write"),
    agent(TASK_TOOLS, "task note", "N --text TEXT", "Leave a note on a task", "atelier task note 12 --text Check the logs", "write"),
    agent(TASK_TOOLS, "task list", "[--all]", "List this chat's tasks", "atelier task list", "read"),
    agent(TASK_TOOLS, "task show", "N", "Show a task", "atelier task show 12", "read"),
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
    agent(PROJECTS, "project show", "[ID]", "Show a project and its settings", "atelier project show", "read"),
    agent(PROJECTS, "project set", "[ID] [--input FILE]", "Update project settings from a JSON object on stdin or in a file", "atelier project set < changes.json", "write"),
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
    agent(SETTINGS, "settings set", "NAME [VALUE] [--input FILE]", "Set a single field or replace a settings group from JSON", "atelier settings set search < search.json", "write"),
    agent(SETTINGS, "app controls", "[--json] [--resolved]", "List controls and commands. Use --resolved for provider pages and choices", "atelier app controls --json", "read"),
    agent(SETTINGS, "app find", "TEXT [--json]", "Search Atelier commands and settings by intent", "atelier app find sign in to an mcp server", "read"),
    agent(SETTINGS, "app show", "CONTROL [NAME=VALUE ...]", "Show one of the app's controls to the user in the chat", "atelier app show setting group=new-chat", "read"),
    // `connector_cli.rs` runs these. What gives access, a sign-in or a program is
    // the user's: such a command shows its control ([`shows_a_control`]).
    agent(CONNECTORS, "connector list", "[WORDS] [--provider PROVIDER] [--account ID] [--project ID] [--json]", "List the connectors and MCP servers this chat has, those that need the user first, and the services the user can connect", "atelier connector list calendar", "read"),
    agent(CONNECTORS, "connector show", "NAME|ADDRESS|COMMAND", "Show the user a connector or an MCP server in the chat, to connect it, sign in or turn it on", "atelier connector show slack", "read"),
    agent(CONNECTORS, "connector add", "NAME (--input FILE | --data JSON)", "Show the user an MCP server to connect, from its JSON configuration", "atelier connector add notes --data '{\"url\":\"https://notes.example/mcp\"}'", "read"),
    agent(CONNECTORS, "connector import", "NAME [--provider PROVIDER] [--account ID]", "Make a connector of an MCP server that an account has of its own, and show it to the user", "atelier connector import codegraph", "write"),
    agent(CONNECTORS, "connector login", "NAME", "Show the user the sign-in for a connector", "atelier connector login slack", "read"),
    agent(CONNECTORS, "connector reconnect", "NAME", "Show the user the sign-in for a connector again", "atelier connector reconnect slack", "read"),
    agent(CONNECTORS, "connector enable", "NAME", "Show the user the switch that gives this chat a connector", "atelier connector enable slack", "read"),
    agent(CONNECTORS, "connector logout", "NAME", "Show the user the sign-out for a connector", "atelier connector logout slack", "read"),
    agent(CONNECTORS, "connector remove", "NAME", "Show the user a connector to disconnect", "atelier connector remove slack", "read"),
    agent(CONNECTORS, "connector tools", "NAME", "List a connector's tools and which of them its access allows", "atelier connector tools slack", "read"),
    agent(CONNECTORS, "connector configure", "NAME (--input FILE | --data JSON)", "Rename a connector or make it read-only", "atelier connector configure slack --data '{\"label\":\"Acme\",\"access\":\"read\"}'", "write"),
    agent(CONNECTORS, "connector disable", "NAME [--all-projects | --project ID] [--provider PROVIDER] [--account ID]", "Turn a connector off for this account in this project, or in all its projects", "atelier connector disable slack", "write"),
    agent(CONNECTORS, "connector cancel", "NAME", "Cancel a connector's pending sign-in", "atelier connector cancel slack", "write"),
    agent(CONNECTORS, "mcp list", "[WORDS] [--provider PROVIDER] [--account ID] [--project ID] [--json]", "The same as connector list", "atelier mcp list", "read"),
    agent(CONNECTORS, "mcp add", "ID (--input FILE | --data JSON)", "The same as connector add", "atelier mcp add notes --data '{\"url\":\"https://notes.example/mcp\"}'", "read"),
    agent(CONNECTORS, "mcp login", "ID [--provider PROVIDER] [--account ID]", "Show the user the sign-in for a connector or an MCP server", "atelier mcp login linear", "read"),
    agent(CONNECTORS, "mcp logout", "ID [--provider PROVIDER] [--account ID]", "Show the user the sign-out for a connector or an MCP server", "atelier mcp logout linear", "read"),
    agent(CONNECTORS, "plugin list", "[--provider PROVIDER] [--account ID] [--json]", "List an account's plugins and whether each is enabled", "atelier plugin list", "read"),
    agent(CONNECTORS, "plugin find", "WORDS [--provider PROVIDER] [--account ID] [--json]", "Search the plugins the user can install", "atelier plugin find code review", "read"),
    agent(CONNECTORS, "plugin show", "ID [--provider PROVIDER] [--account ID]", "Show the user a plugin in the chat, to install it or turn it on", "atelier plugin show skilltap@market", "read"),
    agent(CONNECTORS, "plugin enable", "ID [--provider PROVIDER] [--account ID]", "Enable a plugin", "atelier plugin enable skilltap@market", "write"),
    agent(CONNECTORS, "plugin disable", "ID [--provider PROVIDER] [--account ID]", "Disable a plugin", "atelier plugin disable skilltap@market", "write"),
];
pub const EXTRA: &[Spec] = &[
    agent(ACTIVITY, "context", "[--startup]", "Show the current chat, project, worktree, accounts, tools and pending work", "atelier context --startup", "read"),
    agent(ACTIVITY, "status", "", "Show the current chat's state and active settings", "atelier status", "read"),
    agent(ACTIVITY, "capabilities", "", "List registered commands, effective permissions and available tools", "atelier capabilities", "read"),
    agent(SETTINGS, "history", "[--chat ID] [--status STATUS]", "List changes and denied actions in this project", "atelier history --status applied", "read"),
    agent(SETTINGS, "undo", "CHANGE_ID", "Undo a recorded change if the current value still matches", "atelier undo CHANGE_ID", "write"),
    agent(RECOVERY, "doctor", "[--chat ID | --worker ID | --workflow RUN | --provider PROVIDER [--model MODEL] | --connector ID | --plugin ID] [--resume | --fix [--stalled-after SECONDS] [--compact-at PERCENT]]", "Diagnose a failure or attempt recovery with --fix", "atelier doctor --chat self", "run"),
    agent(ACCOUNTS, "provider list", "[--all]", "List installed providers or include unavailable providers with --all", "atelier provider list --all", "read"),
    agent(ACCOUNTS, "provider show", "PROVIDER", "Show a provider's installation, version, models and features", "atelier provider show PROVIDER", "read"),
    agent(ACCOUNTS, "provider models", "PROVIDER [--account ID] [--model MODEL]", "List models and effort levels for a provider account", "atelier provider models PROVIDER --account ID", "read"),
    agent(ACCOUNTS, "provider capabilities", "PROVIDER", "Inspect supported tools, settings and permission modes", "atelier provider capabilities PROVIDER", "read"),
    agent(ACCOUNTS, "provider defaults", "[PROVIDER] [--account ID]", "Read the default model, effort and permission mode", "atelier provider defaults PROVIDER --account ID", "read"),
    agent(ACCOUNTS, "provider settings", "[PROVIDER] [--account ID] [--project ID]", "List provider configuration files and writable layers", "atelier provider settings PROVIDER", "read"),
    agent(ACCOUNTS, "provider configure", "[PROVIDER] [--account ID] [--project ID] --layer LAYER (--input FILE | --data JSON)", "Apply a JSON patch to a writable provider settings layer", "atelier provider configure PROVIDER --layer LAYER --input patch.json", "write"),
    agent(ACCOUNTS, "provider update", "PROVIDER", "Start an update for the selected provider", "atelier provider update PROVIDER", "run"),
    agent(ACCOUNTS, "account list", "[--provider PROVIDER]", "List accounts, sign-in status, usage and availability", "atelier account list", "read"),
    agent(ACCOUNTS, "account show", "ID [--provider PROVIDER]", "Inspect an account's identity, usage, models and tools", "atelier account show ID --provider PROVIDER", "read"),
    agent(ACCOUNTS, "account usage", "[ID] [--provider PROVIDER]", "Show usage windows, remaining capacity and reset times", "atelier account usage ID --provider PROVIDER", "read"),
    agent(ACCOUNTS, "account refresh", "[ID] [--provider PROVIDER]", "Refresh account status and resume eligible queued chats", "atelier account refresh --provider PROVIDER", "run"),
    agent(ACCOUNTS, "account available", "[--provider PROVIDER]", "List signed-in accounts that can start work", "atelier account available", "read"),
    agent(ACCOUNTS, "account recommend", "[--for ROLE] [--provider PROVIDER] [--account ID] [--selection auto|preferred|strict] [--model MODEL] [--effort LEVEL] [--tool TOOL] [--reviewer NAME] [--prefer ID] [--refresh] [--allow-paid BOOL] [--require-paid] [--budget AMOUNT]", "Recommend a compatible account and explain alternatives and exclusions", "atelier account recommend --for external-review", "read"),
    agent(ACCOUNTS, "account create", "NAME [--provider PROVIDER]", "Create a provider account profile", "atelier account create Review --provider PROVIDER", "write"),
    agent(ACCOUNTS, "account rename", "ID NAME [--provider PROVIDER]", "Rename a provider account profile", "atelier account rename ID Review --provider PROVIDER", "write"),
    agent(ACCOUNTS, "account default", "ID [--provider PROVIDER]", "Choose the default account for new chats with this provider", "atelier account default ID --provider PROVIDER", "write"),
    agent(ACCOUNTS, "account delete", "ID [--provider PROVIDER]", "Delete a provider account profile", "atelier account delete ID --provider PROVIDER", "delete"),
    agent(ACCOUNTS, "account login", "ID [--provider PROVIDER]", "Start account sign-in and show any required authentication step", "atelier account login ID --provider PROVIDER", "run"),
    agent(ACCOUNTS, "account logout", "ID [--provider PROVIDER]", "Sign out of an account", "atelier account logout ID --provider PROVIDER", "write"),
    agent(ACCOUNTS, "account copy", "SOURCE_ID TARGET_ID [--provider PROVIDER]", "Copy model, effort and permission defaults between accounts", "atelier account copy SOURCE_ID TARGET_ID --provider PROVIDER", "write"),
    agent(ACCOUNTS, "account wait", "ID [--provider PROVIDER] [--available] [--timeout SECONDS]", "Wait for an account to become available", "atelier account wait ID --provider PROVIDER --timeout 60", "read"),
    agent(REVIEWS, "review available", "[--provider PROVIDER] [--account ID] [--reviewer NAME]", "List eligible accounts for an independent external review", "atelier review available", "read"),
    agent(REVIEWS, "review recommend", "[--provider PROVIDER] [--account ID] [--reviewer NAME] [--selection auto|preferred|strict]", "Choose a compatible reviewer and account", "atelier review recommend --reviewer reviewer", "read"),
    agent(REVIEWS, "review start", "--base REV --head REV [--provider PROVIDER] [--account ID] [--reviewer NAME] [--criteria TEXT] [--evidence TEXT] [--timeout SECONDS]", "Start an independent review of the diff between two commits", "atelier review start --base HEAD^ --head HEAD", "run"),
    agent(REVIEWS, "review status", "ID", "Show the state and selected account for a review", "atelier review status ID", "read"),
    agent(REVIEWS, "review result", "ID [--wait SECONDS]", "Read a completed review's verdict and findings", "atelier review result ID --wait 60", "read"),
    agent(CHATS, "chat show", "ID", "Show a chat's state, account, revision and settings", "atelier chat show self", "read"),
    agent(CHATS, "chat settings", "ID", "Inspect a chat's current model, permissions and options", "atelier chat settings self", "read"),
    agent(CHATS, "chat create", "[--provider PROVIDER] [--account ID] [--model MODEL] [--effort LEVEL] [--permission-mode MODE] [--collaboration-mode MODE] [--auto-approve BOOL] [--option KEY=VALUE] [--title TITLE] [--selection auto|preferred|strict] [--preset ID] [--project ID] [--cwd PATH | --new-branch BRANCH] [--instructions TEXT] [--topic SLUG] [--skill ID] [--output-style ID] [--watcher ID] [--attach FILE] [--request-id KEY] [--wait-for-account] [--text TEXT] [--workers on]", "Create a chat and optionally send the first message", "atelier chat create --title \"Build review\" --text \"Investigate the failure\" --selection auto", "write"),
    agent(CHATS, "chat set", "ID [--provider PROVIDER] [--account ID] [--model MODEL] [--effort LEVEL] [--permission-mode MODE] [--collaboration-mode MODE] [--auto-approve BOOL] [--option KEY=VALUE] [--title TITLE] [--apply now|after-turn|interrupt] [--revision REV] [--retry-conflicts] [--dry-run]", "Update chat settings or preview changes with --dry-run", "atelier chat set ID --effort high --dry-run", "write"),
    agent(CHATS, "chat switch", "ID [--provider PROVIDER] [--account ID] [--model MODEL] [--effort LEVEL] [--permission-mode MODE] [--collaboration-mode MODE] [--auto-approve BOOL] [--option KEY=VALUE] [--title TITLE] [--apply now|after-turn|interrupt] [--revision REV] [--retry-conflicts] [--dry-run]", "Switch the provider or account now or after the current turn", "atelier chat switch ID --account auto --apply after-turn", "write"),
    agent(CHATS, "chat fork", "ID [--at MESSAGE] [--provider PROVIDER] [--account ID]", "Start a new chat from an existing conversation", "atelier chat fork ID", "write"),
    agent(CHATS, "chat stop", "ID", "Stop work and keep the chat session open", "atelier chat stop ID", "run"),
    agent(CHATS, "chat close", "ID", "End the chat process and retain the conversation", "atelier chat close ID", "run"),
    agent(CHATS, "chat resume", "ID", "Resume a closed chat with its history", "atelier chat resume ID", "run"),
    agent(CHATS, "chat archive", "ID", "Close and archive a chat", "atelier chat archive ID", "write"),
    agent(CHATS, "chat restore", "ID", "Remove a chat from the archive", "atelier chat restore ID", "write"),
    agent(CHATS, "chat delete", "ID", "Close and delete a chat session", "atelier chat delete ID", "delete"),
    agent(CHATS, "chat messages", "ID [--limit N] [--before SEQ] [--include-queued]", "Read chat messages and optionally include the queue", "atelier chat messages self --limit 20", "read"),
    agent(CHATS, "chat queue", "ID", "List queued messages for a chat in delivery order", "atelier chat queue ID", "read"),
    agent(CHATS, "chat cancel", "ID MESSAGE", "Remove one queued chat message", "atelier chat cancel ID MESSAGE", "delete"),
    agent(CHATS, "chat reorder", "ID MESSAGE --before OTHER_MESSAGE", "Move a queued message before another message", "atelier chat reorder ID MESSAGE --before OTHER_MESSAGE", "write"),
    agent(CHATS, "chat export", "ID [--limit N] [--before SEQ] [--include-queued]", "Export transcript entries as JSON", "atelier chat export ID", "read"),
    agent(CHATS, "chat import", "(--input FILE | --data JSON) [--provider PROVIDER] [--account ID] [--title TITLE]", "Create a chat with an imported transcript as context", "atelier chat import --input transcript.json", "write"),
    agent(CHATS, "chat history", "ID [--limit N] [--before SEQ] [--include-queued]", "Read transcript entries including messages and tool calls", "atelier chat history self --limit 20", "read"),
    agent(CHATS, "chat tools", "ID [--limit N] [--before SEQ] [--include-queued]", "List tool calls in a chat", "atelier chat tools self", "read"),
    agent(CHATS, "chat processes", "ID", "List the processes running for a chat", "atelier chat processes self", "read"),
    agent(CHATS, "chat questions", "ID [--wait SECONDS]", "Read pending questions and optionally wait for one", "atelier chat questions ID --wait 5", "read"),
    agent(CHATS, "chat answer", "ID REQUEST (--input FILE | --data JSON)", "Answer a pending chat question with a JSON response", "atelier chat answer ID REQUEST --input answer.json", "write"),
    agent(CHATS, "chat stop-main", "ID", "Stop the main agent in a chat", "atelier chat stop-main ID", "run"),
    agent(CHATS, "chat compact", "ID", "Ask the agent to compact the conversation", "atelier chat compact ID", "run"),
    agent(CHATS, "chat restore-folder", "ID [--branch BRANCH]", "Restore a missing chat folder", "atelier chat restore-folder ID", "write"),
    agent(CHATS, "chat wait", "ID [--timeout SECONDS]", "Wait until a chat finishes its turn or needs input", "atelier chat wait ID --timeout 60", "read"),
    agent(WORKERS, "worker enable", "[--provider PROVIDER] [--account ID] [--model MODEL] [--effort LEVEL] [--permission-mode MODE] [--collaboration-mode MODE] [--auto-approve BOOL] [--option KEY=VALUE] [--lock FIELD,...]", "Enable delegation and configure worker defaults", "atelier worker enable --account auto", "write"),
    agent(WORKERS, "worker disable", "", "Disable new workers in this chat", "atelier worker disable", "write"),
    agent(WORKERS, "worker defaults", "", "Show the current chat's worker defaults and locked fields", "atelier worker defaults", "read"),
    agent(WORKERS, "worker start", "--text BRIEF [--provider PROVIDER] [--account ID] [--model MODEL] [--effort LEVEL] [--permission-mode MODE] [--collaboration-mode MODE] [--auto-approve BOOL] [--option KEY=VALUE] [--title TITLE] [--selection auto|preferred|strict] [--preset ID] [--project ID] [--cwd PATH | --new-branch BRANCH] [--instructions TEXT] [--topic SLUG] [--skill ID] [--output-style ID] [--watcher ID] [--attach FILE] [--request-id KEY] [--wait-for-account] [--close-on-accept]", "Start a worker with a brief and selected settings", "atelier worker start --title Verification --text \"Run the focused tests\"", "run"),
    agent(WORKERS, "worker show", "ID", "Show a worker's state, account, revision and settings", "atelier worker show ID", "read"),
    agent(WORKERS, "worker settings", "ID", "Inspect a worker's current model, permissions and options", "atelier worker settings ID", "read"),
    agent(WORKERS, "worker set", "ID [--provider PROVIDER] [--account ID] [--model MODEL] [--effort LEVEL] [--permission-mode MODE] [--collaboration-mode MODE] [--auto-approve BOOL] [--option KEY=VALUE] [--title TITLE] [--apply now|after-turn|interrupt] [--revision REV] [--retry-conflicts] [--dry-run]", "Update worker settings or preview changes with --dry-run", "atelier worker set ID --effort high --dry-run", "write"),
    agent(WORKERS, "worker switch", "ID [--provider PROVIDER] [--account ID] [--model MODEL] [--effort LEVEL] [--permission-mode MODE] [--collaboration-mode MODE] [--auto-approve BOOL] [--option KEY=VALUE] [--title TITLE] [--apply now|after-turn|interrupt] [--revision REV] [--retry-conflicts] [--dry-run]", "Switch the provider or account now or after the current turn", "atelier worker switch ID --account auto --apply after-turn", "write"),
    agent(WORKERS, "worker list", "", "List this chat's workers", "atelier worker list", "read"),
    agent(WORKERS, "worker read", "ID [--limit N] [--before SEQ] [--include-queued]", "Read a worker's transcript", "atelier worker read ID --limit 20", "read"),
    agent(WORKERS, "worker send", "ID --text TEXT [--queue | --urgent]", "Send a worker a message now or queue it for later", "atelier worker send ID --text \"Report the failing test\" --queue", "run"),
    agent(WORKERS, "worker queue", "ID", "List queued messages for a worker in delivery order", "atelier worker queue ID", "read"),
    agent(WORKERS, "worker cancel", "ID MESSAGE", "Remove one queued worker message", "atelier worker cancel ID MESSAGE", "delete"),
    agent(WORKERS, "worker stop", "ID | --all", "Stop work and keep the worker session open", "atelier worker stop ID", "run"),
    agent(WORKERS, "worker close", "ID | --all", "End the worker process and retain the conversation", "atelier worker close ID", "run"),
    agent(WORKERS, "worker resume", "ID", "Resume a closed worker with its history", "atelier worker resume ID", "run"),
    agent(WORKERS, "worker restart", "ID", "Close and resume a worker session", "atelier worker restart ID", "run"),
    agent(WORKERS, "worker accept", "ID", "Accept a worker's result and close it if configured", "atelier worker accept ID", "write"),
    agent(WORKERS, "worker answer", "ID REQUEST (--input FILE | --data JSON)", "Answer a pending worker question with a JSON response", "atelier worker answer ID REQUEST --input answer.json", "write"),
    agent(WORKERS, "worker transfer", "ID --to WORKER", "Send a worker's transcript to another worker as a handoff", "atelier worker transfer ID --to WORKER", "run"),
    agent(WORKERS, "worker tree", "", "Show the parent chat and its workers", "atelier worker tree", "read"),
    agent(WORKERS, "worker progress", "ID", "Show a worker's current state and progress", "atelier worker progress ID", "read"),
    agent(WORKERS, "worker usage", "ID", "Inspect a worker's usage, cost and context", "atelier worker usage ID", "read"),
    agent(WORKERS, "worker reports", "", "List the current chat's worker sessions and states", "atelier worker reports", "read"),
    agent(WORKERS, "worker wait", "ID [--timeout SECONDS]", "Wait until a worker finishes its turn or needs input", "atelier worker wait ID --timeout 60", "read"),
    agent(WORKERS, "worker reload", "ID", "Reload a worker's tools and guidance", "atelier worker reload ID", "run"),
    agent(WORKERS, "worker archive", "ID", "Close and archive a worker", "atelier worker archive ID", "write"),
    agent(WORKERS, "worker restore", "ID", "Remove a worker from the archive", "atelier worker restore ID", "write"),
    agent(WORKERS, "worker delete", "ID", "Close and delete a worker session", "atelier worker delete ID", "delete"),
    agent(WORKERS, "worker defaults set", "[--provider PROVIDER] [--account ID] [--model MODEL] [--effort LEVEL] [--permission-mode MODE] [--collaboration-mode MODE] [--auto-approve BOOL] [--option KEY=VALUE] [--lock FIELD,...]", "Update the default settings for new workers", "atelier worker defaults set --effort high", "write"),
    agent(SETTINGS, "permissions set", "[--chat ID] [--deny NAME,...] [--allow NAME,...]", "Restrict permissions or delegate a subset to a child worker", "atelier permissions set --chat ID --deny file.write", "write"),
    agent(SETTINGS, "permissions show", "ID", "Show granted and denied permissions for a chat or worker", "atelier permissions show self", "read"),
    agent(ACTIVITY, "events watch", "[--after CURSOR] [--type TYPE] [--timeout SECONDS] [--limit N]", "Wait for matching events after a cursor", "atelier events watch --type worker.completed --limit 1 --timeout 60", "read"),
    agent(ACTIVITY, "events cursor", "", "Read the latest event cursor before subscribing", "atelier events cursor", "read"),
    agent(SETTINGS, "preset save", "(--input FILE | --data JSON)", "Save a reusable role preset from JSON", "atelier preset save --input preset.json", "write"),
    agent(SETTINGS, "preset list", "", "List built-in and saved role presets", "atelier preset list", "read"),
    agent(SETTINGS, "preset show", "ID", "Show the settings in a role preset", "atelier preset show external-review", "read"),
    agent(SETTINGS, "preset delete", "ID", "Delete a saved preset from this project", "atelier preset delete ID", "delete"),
    agent(SETTINGS, "settings describe", "KEY [--scope global | --project ID | --account ID | --chat ID | --worker ID | --device ID] [--provider PROVIDER]", "Inspect a setting's value, source, allowed values and activation time", "atelier settings describe new-chat.model", "read"),
    agent(SETTINGS, "settings reset", "KEY [--scope global | --project ID | --account ID | --chat ID | --worker ID | --device ID] [--provider PROVIDER] [--dry-run] [--revision REV]", "Remove an override to restore the inherited value", "atelier settings reset tasks.enabled --project ID --dry-run", "write"),
    agent(SETTINGS, "settings search", "QUERY [--scope SCOPE]", "Find settings by key or description", "atelier settings search \"automatic approval\"", "read"),
    agent(SETTINGS, "settings history", "KEY [--chat ID] [--status STATUS]", "List changes to one setting", "atelier settings history new-chat.model", "read"),
    agent(SETTINGS, "settings undo", "CHANGE_ID", "Undo a recorded settings change", "atelier settings undo CHANGE_ID", "write"),
    agent(SETTINGS, "settings patch", "(--input FILE | --data JSON) [--scope global | --project ID | --account ID | --chat ID | --worker ID | --device ID] [--provider PROVIDER] [--dry-run] [--revision REV]", "Apply a JSON object of setting keys and values", "atelier settings patch --input settings.json --dry-run", "write"),
    agent(ACTIVITY, "dashboard projects", "[--all]", "List dashboard projects and optionally include archived projects", "atelier dashboard projects", "read"),
    agent(ACTIVITY, "dashboard recent", "[--project ID] [--limit N] [--all]", "Show recently active chats", "atelier dashboard recent --limit 10", "read"),
    agent(ACTIVITY, "dashboard activity", "[--project ID] [--limit N] [--all]", "List recent chat activity by project", "atelier dashboard activity --limit 20", "read"),
    agent(ACTIVITY, "dashboard counts", "[--project ID] [--all]", "Count chats by state", "atelier dashboard counts", "read"),
    agent(ACTIVITY, "dashboard show", "[--project ID] [--limit N] [--all]", "Show dashboard projects, activity and chat counts", "atelier dashboard show", "read"),
    agent(ACTIVITY, "inbox list", "[--project ID] [--limit N] [--all]", "List chats that need attention", "atelier inbox list", "read"),
    agent(ACTIVITY, "inbox waiting", "[--project ID] [--limit N] [--all]", "List chats waiting for agents or permission", "atelier inbox waiting", "read"),
    agent(ACTIVITY, "inbox errors", "[--project ID] [--limit N] [--all]", "Find chats with errors or stopped work", "atelier inbox errors", "read"),
    agent(ACTIVITY, "inbox decisions", "[--project ID] [--limit N] [--all]", "List pending questions and approval requests", "atelier inbox decisions", "read"),
    agent(DEVICES, "notification list", "", "List workbench notifications", "atelier notification list", "read"),
    agent(DEVICES, "notification read", "[--chat ID] [--input FILE | --data JSON]", "Mark notifications as read", "atelier notification read --chat self", "write"),
    agent(DEVICES, "notification test", "[--input FILE | --data JSON]", "Send a test push notification", "atelier notification test --input notification.json", "run"),
    agent(DEVICES, "notification subscribe", "(--input FILE | --data JSON)", "Register a device's push subscription", "atelier notification subscribe --input subscription.json", "write"),
    agent(DEVICES, "notification unsubscribe", "(--input FILE | --data JSON)", "Remove a device's push subscription", "atelier notification unsubscribe --input subscription.json", "delete"),
    agent(PROJECTS, "project probe", "PATH", "Inspect a folder and detect project settings", "atelier project probe .", "read"),
    agent(PROJECTS, "project init", "PATH [--name NAME] [--summary TEXT]", "Initialize settings and register a project folder", "atelier project init PATH --name \"Example project\"", "write"),
    agent(PROJECTS, "project register", "PATH [--name NAME] [--summary TEXT]", "Register an existing project with Atelier", "atelier project register PATH", "write"),
    agent(PROJECTS, "project archive", "ID", "Archive a project", "atelier project archive ID", "write"),
    agent(PROJECTS, "project restore", "ID", "Restore an archived project", "atelier project restore ID", "write"),
    agent(PROJECTS, "project remove", "ID", "Remove a project from Atelier", "atelier project remove ID", "delete"),
    agent(PROJECTS, "project tags", "[ID] [--add TAG] [--remove TAG]", "List or change the tags on a project", "atelier project tags ID --add research", "write"),
    agent(PROJECTS, "project name-preview", "[ID] [--title TITLE]", "Preview a chat title with the project's naming template", "atelier project name-preview --title \"Review changes\"", "read"),
    agent(PROJECTS, "worktree create", "--branch BRANCH [--name NAME] [--base REF] [--existing]", "Create a worktree on a new or existing branch", "atelier worktree create --branch review --base HEAD", "write"),
    agent(PROJECTS, "worktree show", "[PATH_OR_BRANCH]", "Show a worktree's location, branch and measured size", "atelier worktree show", "read"),
    agent(PROJECTS, "worktree measure", "[PATH_OR_BRANCH]", "Measure a worktree's disk usage", "atelier worktree measure", "read"),
    agent(PROJECTS, "worktree restore", "PATH --branch BRANCH", "Recreate a missing worktree from its branch", "atelier worktree restore worktrees/review --branch review", "write"),
    agent(ACTIVITY, "search chats", "QUERY [--limit N] [--all]", "Find matching chats and return one result per chat", "atelier search chats \"release review\"", "read"),
    agent(ACTIVITY, "search files", "QUERY [--limit N] [--page] [--cursor CURSOR] [--sort SORT]", "Find matching lines in project files", "atelier search files TODO --limit 20", "read"),
    agent(ACTIVITY, "search messages", "QUERY [--limit N] [--all]", "Find matching messages across chats", "atelier search messages \"build failed\"", "read"),
    agent(ACTIVITY, "search ask", "QUESTION [--filters TEXT]", "Ask a question about files in the project", "atelier search ask \"Where are settings loaded?\"", "run"),
    agent(WORKERS, "subagent list", "[--chat ID]", "List active and finished subagents", "atelier subagent list", "read"),
    agent(WORKERS, "subagent show", "ID [--chat ID]", "Inspect a subagent's state", "atelier subagent show ID", "read"),
    agent(WORKERS, "subagent send", "ID --text TEXT [--chat ID]", "Send instructions to a subagent", "atelier subagent send ID --text \"Report the results\"", "run"),
    agent(WORKERS, "subagent park", "ID [--chat ID]", "Move a supported subagent to the background", "atelier subagent park ID", "write"),
    agent(WORKERS, "subagent stop", "ID [--chat ID]", "Stop a running subagent", "atelier subagent stop ID", "run"),
    agent(TERMINAL, "process list", "[--chat ID]", "List processes and containers running for a chat", "atelier process list", "read"),
    agent(TERMINAL, "process show", "PID [--chat ID]", "Show details of a chat process", "atelier process show PID", "read"),
    agent(TERMINAL, "process stop", "PID --start-time TIME [--chat ID]", "Stop a chat process after checking its start time", "atelier process stop PID --start-time TIME", "run"),
    agent(CHATS, "tool-call show", "ID [--chat ID]", "Show a tool call's input, status and output", "atelier tool-call show ID", "read"),
    agent(CHATS, "tool-call result", "ID [--chat ID]", "Read the stored result of a tool call", "atelier tool-call result ID", "read"),
    agent(CHATS, "attachment list", "[--chat ID] [--before SEQ]", "List available attachments and assets in a chat", "atelier attachment list", "read"),
    agent(CHATS, "attachment upload", "FILE", "Import a workspace file as an attachment", "atelier attachment upload report.txt", "write"),
    agent(CHATS, "attachment show", "ID [--chat ID] [--before SEQ]", "Show an attachment's name, path and size", "atelier attachment show ID", "read"),
    agent(CHATS, "attachment download", "ID --output FILE [--chat ID] [--before SEQ]", "Save an attachment to a new workspace file", "atelier attachment download ID --output report.txt", "write"),
    agent(CHATS, "attachment reuse", "ID [--chat ID] [--before SEQ]", "Get a reference to an existing attachment", "atelier attachment reuse ID", "read"),
    agent(REFERENCE, "artifact list", "[--chat ID] [--before SEQ]", "List artifacts from a chat", "atelier artifact list", "read"),
    agent(REFERENCE, "artifact show", "ID [--chat ID] [--before SEQ]", "Read an artifact and its metadata", "atelier artifact show ID", "read"),
    agent(REFERENCE, "artifact download", "ID --output FILE [--chat ID] [--before SEQ]", "Save an artifact to a new workspace file", "atelier artifact download ID --output report.json", "write"),
    agent(REFERENCE, "presentation widgets", "[--chat ID] [--before SEQ]", "List presentation widgets in a chat", "atelier presentation widgets", "read"),
    agent(REFERENCE, "presentation images", "[--chat ID] [--before SEQ]", "List images presented in a chat", "atelier presentation images", "read"),
    agent(REFERENCE, "presentation comparisons", "[--chat ID] [--before SEQ]", "List image comparisons presented in a chat", "atelier presentation comparisons", "read"),
    agent(REFERENCE, "presentation videos", "[--chat ID] [--before SEQ]", "List videos presented in a chat", "atelier presentation videos", "read"),
    agent(REFERENCE, "presentation artifacts", "[--chat ID] [--before SEQ]", "List artifact presentations in a chat", "atelier presentation artifacts", "read"),
    agent(CHATS, "mention resolve", "NAME [--limit N]", "Resolve a mention to a project file or chat", "atelier mention resolve @README.md", "read"),
    agent(CONNECTORS, "mcp remove", "ID --source SOURCE [--provider PROVIDER] [--account ID] [--project ID]", "Remove an MCP server from an account's or a project's own configuration", "atelier mcp remove ID --source SOURCE", "delete"),
    agent(CONNECTORS, "mcp enable", "ID --source SOURCE [--provider PROVIDER] [--account ID] [--project ID]", "Enable an account's own MCP server", "atelier mcp enable ID --source SOURCE", "write"),
    agent(CONNECTORS, "mcp disable", "ID --source SOURCE [--provider PROVIDER] [--account ID] [--project ID]", "Disable an account's own MCP server", "atelier mcp disable ID --source SOURCE", "write"),
    agent(CONNECTORS, "mcp detail", "--data JSON [--provider PROVIDER] [--account ID] [--project ID]", "Read MCP server details from its repository metadata", "atelier mcp detail --data '{\"repository\":\"URL\"}'", "read"),
    agent(CONNECTORS, "mcp catalogue", "[--provider PROVIDER] [--account ID] [--project ID]", "Browse the catalogue of MCP servers", "atelier mcp catalogue", "read"),
    agent(CONNECTORS, "plugin install", "ID [--provider PROVIDER] [--account ID] [--project ID]", "Install a plugin for an account or project", "atelier plugin install ID", "write"),
    agent(CONNECTORS, "plugin uninstall", "ID [--provider PROVIDER] [--account ID] [--project ID]", "Uninstall a plugin", "atelier plugin uninstall ID", "delete"),
    agent(CONNECTORS, "plugin configure", "ID --layer LAYER (--input FILE | --data JSON) [--provider PROVIDER] [--account ID] [--project ID]", "Apply a JSON patch to a plugin's provider settings", "atelier plugin configure ID --layer LAYER --input patch.json", "write"),
    agent(CONNECTORS, "marketplace list", "[--provider PROVIDER] [--account ID] [--project ID]", "Show plugins available through configured marketplaces", "atelier marketplace list", "read"),
    agent(CONNECTORS, "marketplace add", "SOURCE [--provider PROVIDER] [--account ID] [--project ID]", "Register a plugin marketplace", "atelier marketplace add SOURCE", "write"),
    agent(CONNECTORS, "marketplace remove", "NAME [--provider PROVIDER] [--account ID] [--project ID]", "Remove a plugin marketplace", "atelier marketplace remove NAME", "delete"),
    agent(LIBRARY, "library effective", "[--scope global|project]", "Inspect resolved guidance and library items", "atelier library effective --scope project", "read"),
    agent(LIBRARY, "agent-file list", "[--provider PROVIDER] [--account ID]", "List available agent files and supported file locations", "atelier agent-file list", "read"),
    agent(LIBRARY, "agent-file read", "PATH [--provider PROVIDER] [--account ID]", "Read an agent file from a supported location", "atelier agent-file read PATH", "read"),
    agent(LIBRARY, "agent-file write", "PATH (--text TEXT | --input FILE | --data JSON) [--provider PROVIDER] [--account ID]", "Write an agent file at a supported location", "atelier agent-file write PATH --text \"Run the focused tests\"", "write"),
    agent(LIBRARY, "agent-file delete", "PATH [--provider PROVIDER] [--account ID]", "Delete a selected agent file", "atelier agent-file delete PATH", "delete"),
    agent(LEDGER, "tool ledger topic rename", "SLUG [--name NAME] [--slug NEW_SLUG] [--summary TEXT]", "Change a ledger topic's name, slug or summary", "atelier tool ledger topic rename SLUG --name \"Project review\"", "write"),
    agent(LEDGER, "tool ledger topic merge", "SLUG --into TARGET", "Merge a ledger topic into another topic", "atelier tool ledger topic merge SLUG --into TARGET", "write"),
    agent(LEDGER, "tool ledger topic delete", "SLUG", "Delete a ledger topic", "atelier tool ledger topic delete SLUG", "delete"),
    agent(TASK_TOOLS, "task proposals", "", "List this chat's pending task proposals", "atelier task proposals", "read"),
    agent(TASK_TOOLS, "task results", "N", "Show a task's status, result and check runs", "atelier task results N", "read"),
    agent(TASK_TOOLS, "task evidence", "N", "Read a task's checks, evidence and history", "atelier task evidence N", "read"),
    agent(TASK_TOOLS, "task review", "N", "Inspect the review state and recorded decisions for a task", "atelier task review N", "read"),
    agent(TASK_TOOLS, "task merge", "N", "Inspect a task's merge status and pending permission request", "atelier task merge N", "read"),
    agent(TASK_TOOLS, "task release", "N", "Unassign a task held by this chat", "atelier task release N", "write"),
    agent(GRIDS, "grid evidence", "SLUG [ROW COL]", "Show evidence for a coverage grid or one cell", "atelier grid evidence SLUG ROW COL", "read"),
    agent(GRIDS, "grid create-task", "SLUG [--rows IDS] [--cols IDS] [--only-gaps] [--propose] [--dry-run]", "Create, propose or preview a task for selected grid cells", "atelier grid create-task SLUG --only-gaps --dry-run", "write"),
    agent(WORKFLOWS, "workflow stages", "", "Show the current workflow stage for each active chat", "atelier workflow stages", "read"),
    agent(WORKFLOWS, "workflow items", "WORKFLOW", "Run a workflow's item query", "atelier workflow items WORKFLOW", "run"),
    agent(WORKFLOWS, "workflow history", "", "List workflow runs in this project", "atelier workflow history", "read"),
    agent(WORKFLOWS, "workflow pause", "RUN", "Stop a workflow run and save its current stage", "atelier workflow pause RUN", "write"),
    agent(WORKFLOWS, "workflow continue", "RUN", "Continue a workflow run waiting for input", "atelier workflow continue RUN", "run"),
    agent(WORKFLOWS, "workflow retry", "RUN", "Retry a blocked workflow stage", "atelier workflow retry RUN", "run"),
    agent(WORKFLOWS, "workflow triggers", "", "List workflow triggers in this project", "atelier workflow triggers", "read"),
    agent(FILES, "file list", "[DIRECTORY]", "List files and folders in the workspace", "atelier file list .", "read"),
    agent(FILES, "file read", "PATH", "Read a file's contents and revision", "atelier file read README.md", "read"),
    agent(FILES, "file write", "PATH (--text TEXT | --input FILE | --data JSON) [--if-sha SHA]", "Create or update a workspace file with an optional revision check", "atelier file write notes.txt --text \"Review complete\"", "write"),
    agent(FILES, "file rename", "PATH NEW_NAME", "Rename a file or folder", "atelier file rename notes.txt review.txt", "write"),
    agent(FILES, "file duplicate", "PATH DESTINATION", "Copy a file to a new path", "atelier file duplicate notes.txt backup.txt", "write"),
    agent(FILES, "file move", "PATH DESTINATION", "Move a file or folder within the workspace", "atelier file move notes.txt docs/notes.txt", "write"),
    agent(FILES, "file delete", "PATH", "Delete a workspace file or folder", "atelier file delete PATH", "delete"),
    agent(FILES, "file preview", "PATH", "Preview a workspace file", "atelier file preview README.md", "read"),
    agent(FILES, "file media", "PATH", "Read a media file as base64 with its size and path", "atelier file media image.png", "read"),
    agent(FILES, "editor state", "--device ID", "List files open on a device", "atelier editor state --device ID", "read"),
    agent(FILES, "editor open", "PATH --device ID [--window WINDOW]", "Queue a request to open a file in the editor", "atelier editor open README.md --device ID", "write"),
    agent(FILES, "editor close", "PATH --device ID [--window WINDOW]", "Queue a request to close a file in the editor", "atelier editor close README.md --device ID", "write"),
    agent(FILES, "editor diff", "[PATH] [--staged]", "Read an editor file's Git diff", "atelier editor diff README.md", "read"),
    agent(GIT, "git status", "", "Show the current branch and working tree status", "atelier git status", "read"),
    agent(GIT, "git branches", "", "List branches and identify the current branch", "atelier git branches", "read"),
    agent(GIT, "git branch", "BRANCH [--track]", "Create and check out a Git branch", "atelier git branch BRANCH", "write"),
    agent(GIT, "git switch", "BRANCH [--track]", "Check out an existing branch", "atelier git switch BRANCH", "write"),
    agent(GIT, "git diff", "[PATH] [--staged]", "Show unstaged or staged changes", "atelier git diff --staged", "read"),
    agent(GIT, "git stage", "PATH... | --all", "Add files to the Git index", "atelier git stage README.md", "write"),
    agent(GIT, "git unstage", "PATH... | --all", "Remove files from the index and keep local edits", "atelier git unstage README.md", "write"),
    agent(GIT, "git discard", "PATH... | --all", "Discard changes to the selected files", "atelier git discard PATH", "delete"),
    agent(GIT, "git commit", "--message TEXT [--amend]", "Commit staged changes or amend the latest commit", "atelier git commit --message \"Update the guide\"", "write"),
    agent(GIT, "git message", "", "Generate a commit message from the current changes", "atelier git message", "run"),
    agent(GIT, "git log", "[--ref REF] [--file PATH] [--author NAME] [--grep TEXT] [--since DATE] [--until DATE] [--skip N] [--limit N]", "List commits filtered by file, author, message or date", "atelier git log --limit 10", "read"),
    agent(GIT, "git show", "SHA", "Inspect a commit and its changes", "atelier git show HEAD", "read"),
    agent(GIT, "git remotes", "", "List Git remote names", "atelier git remotes", "read"),
    agent(GIT, "git stash", "push|pop", "Stash changes or apply and remove the latest stash", "atelier git stash push", "write"),
    agent(GIT, "git conflicts", "", "List files with unresolved merge conflicts", "atelier git conflicts", "read"),
    agent(GIT, "git resolve", "PATH... --side ours|theirs", "Resolve conflicts by selecting one side", "atelier git resolve PATH --side ours", "write"),
    agent(GIT, "git sync", "fetch|pull|push [--set-upstream]", "Fetch, pull or push Git changes", "atelier git sync fetch", "run"),
    agent(TERMINAL, "terminal list", "", "List terminal sessions in the current project", "atelier terminal list", "read"),
    agent(TERMINAL, "terminal open", "[--shell PATH] [--cwd DIRECTORY]", "Start a shell in the workspace", "atelier terminal open --cwd .", "run"),
    agent(TERMINAL, "terminal attach", "ID", "Read a terminal's current output and session details", "atelier terminal attach ID", "read"),
    agent(TERMINAL, "terminal send", "ID --text TEXT", "Send text to a running shell", "atelier terminal send ID --text \"pwd\"", "run"),
    agent(TERMINAL, "terminal read", "ID [--wait SECONDS]", "Read terminal output after an optional delay", "atelier terminal read ID --wait 1", "read"),
    agent(TERMINAL, "terminal history", "ID [--wait SECONDS]", "Read a terminal's buffered output", "atelier terminal history ID", "read"),
    agent(TERMINAL, "terminal close", "ID", "Close a terminal session", "atelier terminal close ID", "run"),
    agent(ACCOUNTS, "usage show", "[--provider PROVIDER] [--account ID]", "Show an account's current usage and limits", "atelier usage show", "read"),
    agent(ACCOUNTS, "usage windows", "[--provider PROVIDER] [--account ID]", "Read usage windows and reset times", "atelier usage windows --provider PROVIDER --account ID", "read"),
    agent(ACCOUNTS, "usage history", "", "Read recorded spending and usage", "atelier usage history", "read"),
    agent(ACCOUNTS, "usage reset", "RESET_ID --attempt ATTEMPT_ID [--provider PROVIDER] [--account ID]", "Request an account usage reset with a unique attempt ID", "atelier usage reset RESET_ID --attempt ATTEMPT_ID", "run"),
    agent(ACCOUNTS, "usage cost", "", "Show spending across chats", "atelier usage cost", "read"),
    agent(ACCOUNTS, "usage tokens", "[--chat ID]", "Read a chat's token usage", "atelier usage tokens --chat self", "read"),
    agent(ACCOUNTS, "usage context", "[--chat ID]", "Inspect context usage for a chat", "atelier usage context --chat self", "read"),
    agent(ACCOUNTS, "usage breakdown", "[--provider PROVIDER] [--account ID]", "Show a detailed usage breakdown when available", "atelier usage breakdown --provider PROVIDER", "read"),
    agent(SYSTEM, "storage usage", "", "Show disk usage by category", "atelier storage usage", "read"),
    agent(SYSTEM, "storage largest", "[--limit N]", "List the chats using the most disk space", "atelier storage largest --limit 10", "read"),
    agent(SYSTEM, "storage rules", "[--input FILE | --data JSON]", "Read storage cleanup rules or replace them with JSON", "atelier storage rules --input rules.json", "write"),
    agent(SYSTEM, "storage preview", "[--input FILE | --data JSON]", "Preview storage cleanup using saved or supplied rules", "atelier storage preview", "read"),
    agent(SYSTEM, "storage cleanup", "", "Run the saved storage cleanup rules", "atelier storage cleanup", "run"),
    agent(SYSTEM, "storage archives", "", "List archived chats and their storage usage", "atelier storage archives", "read"),
    agent(SYSTEM, "storage restore", "ID", "Restore an archived chat", "atelier storage restore ID", "write"),
    agent(SYSTEM, "storage delete", "ID", "Delete an archived chat permanently", "atelier storage delete ID", "delete"),
    agent(SYSTEM, "storage unused", "", "Delete unused storage files", "atelier storage unused", "delete"),
    agent(SYSTEM, "storage compact", "", "Compact the storage database", "atelier storage compact", "run"),
    agent(SYSTEM, "memory usage", "", "Show memory usage by process", "atelier memory usage", "read"),
    agent(SYSTEM, "memory processes", "", "List processes contributing to memory usage", "atelier memory processes", "read"),
    agent(SYSTEM, "memory terminate", "PID --start-time TIME [--chat ID]", "Stop a chat subprocess after verifying its start time", "atelier memory terminate PID --start-time TIME", "run"),
    agent(SYSTEM, "system health", "", "Check the workbench server's health", "atelier system health", "read"),
    agent(SYSTEM, "system logs", "", "Read recent Atelier events", "atelier system logs", "read"),
    agent(SYSTEM, "system version", "", "Show the running Atelier version", "atelier system version", "read"),
    agent(SYSTEM, "system dependencies", "", "Inspect installed dependencies and available executables", "atelier system dependencies", "read"),
    agent(SYSTEM, "system paths", "", "Show the executable, data directory and workspace paths", "atelier system paths", "read"),
    agent(SYSTEM, "system diagnose", "", "Check server health and dependency status", "atelier system diagnose", "read"),
    agent(SYSTEM, "update check", "", "Check for an Atelier update", "atelier update check", "read"),
    agent(SYSTEM, "update install", "", "Start installing the available Atelier update", "atelier update install", "run"),
    agent(SYSTEM, "update skip", "VERSION", "Skip notifications for one Atelier version", "atelier update skip VERSION", "write"),
    agent(SYSTEM, "update providers", "", "Check installed provider versions and available updates", "atelier update providers", "read"),
    agent(SYSTEM, "remote configure", "(--input FILE | --data JSON)", "Update remote access settings from JSON", "atelier remote configure --input remote.json", "write"),
    agent(SYSTEM, "remote diagnose", "", "Inspect the remote access configuration and connection status", "atelier remote diagnose", "read"),
    agent(SIFT, "sift enable", "", "Enable Sift", "atelier sift enable", "write"),
    agent(SIFT, "sift disable", "", "Disable Sift", "atelier sift disable", "write"),
    agent(SIFT, "sift delete", "", "Delete stored Sift data", "atelier sift delete", "delete"),
    agent(SIFT, "sift status", "", "Show Sift's current status", "atelier sift status", "read"),
    agent(SIFT, "sift retry", "", "Retry starting Sift after a failure", "atelier sift retry", "run"),
    agent(SIFT, "sift search", "[--input FILE | --data JSON]", "Run a Sift topic search", "atelier sift search --input search.json", "run"),
    agent(SIFT, "sift accounts", "", "List accounts connected to Sift", "atelier sift accounts", "read"),
    agent(SIFT, "sift creators", "", "List tracked video creators", "atelier sift creators", "read"),
    agent(SIFT, "sift criteria", "[--input FILE | --data JSON]", "Read scoring criteria or add a criterion from JSON", "atelier sift criteria --input criterion.json", "write"),
    agent(SIFT, "sift notifications", "", "List Sift notifications", "atelier sift notifications", "read"),
    agent(SIFT, "sift import", "(--input FILE | --data JSON)", "Import videos into Sift", "atelier sift import --input videos.json", "write"),
    agent(SIFT, "sift progress", "", "Inspect current Sift processing progress", "atelier sift progress", "read"),
    agent(SIFT, "sift queue", "", "Show the current Sift queue status", "atelier sift queue", "read"),
    agent(SIFT, "sift playback", "VIDEO [--input FILE | --data JSON]", "Read video details or update the saved playback position", "atelier sift playback VIDEO", "write"),
    agent(SIFT, "sift segments", "VIDEO", "List video segments", "atelier sift segments VIDEO", "read"),
    agent(SIFT, "sift translate", "VIDEO [--input FILE | --data JSON]", "Request a new translation for a video", "atelier sift translate VIDEO", "run"),
    agent(SIFT, "sift chat", "VIDEO [--input FILE | --data JSON]", "List video chats or start one from JSON", "atelier sift chat VIDEO", "run"),
    agent(DEVICES, "device list", "", "List devices that have synchronized with Atelier", "atelier device list", "read"),
    agent(DEVICES, "device show", "DEVICE", "Inspect a device's last reported state", "atelier device show DEVICE", "read"),
    agent(DEVICES, "device windows", "DEVICE", "List browser windows and connection status", "atelier device windows DEVICE", "read"),
    agent(DEVICES, "device open", "DEVICE [--window ID] (--chat ID | --file PATH | --message ID [--chat-id CHAT] | --settings KEY)", "Queue navigation on a device and return the request ID", "atelier device open DEVICE --settings appearance.theme", "write"),
    agent(DEVICES, "device preferences", "DEVICE", "Read synchronized device preferences", "atelier device preferences DEVICE", "read"),
    agent(DEVICES, "device sync", "DEVICE", "Inspect the latest synchronization state for a device", "atelier device sync DEVICE", "read"),
    agent(DEVICES, "device pending", "DEVICE", "List device actions awaiting acknowledgement", "atelier device pending DEVICE", "read"),
    agent(DEVICES, "device acknowledgements", "DEVICE", "Show which device actions were applied or failed", "atelier device acknowledgements DEVICE", "read"),
    agent(DEVICES, "device notifications", "DEVICE", "Read a device's notification status", "atelier device notifications DEVICE", "read"),
    agent(DEVICES, "device drafts", "DEVICE", "Check access to private drafts on a device", "atelier device drafts DEVICE", "read"),
    agent(DEVICES, "device controls", "DEVICE [--window ID]", "Inspect controls and their enabled state in a browser window", "atelier device controls DEVICE", "read"),
    agent(DEVICES, "device screen", "DEVICE [--window ID]", "Show the current screen, selection and open files", "atelier device screen DEVICE", "read"),
];

pub static COMMANDS:std::sync::LazyLock<Vec<Spec>>=std::sync::LazyLock::new(||ORIGINAL.iter().chain(EXTRA).copied().collect());

/// Areas reached as `atelier tool AREA …` as well as `atelier AREA …`.
const TOOL_ALIASES: &[&str] = &["task", "grid", "case", "workflow", "chat", "project", "worktree", "library", "settings", "app", "connector", "mcp", "plugin"];

/// The list as `atelier commands --json` prints it.
pub fn json() -> Value {
    Value::Array(
        COMMANDS
            .iter()
            .map(|c| {
                json!({
                    "path": c.path, "args": c.args, "summary": c.summary, "example": example(c),
                    "effect": c.effect, "audience": c.audience, "guide": c.guide,
                    "json": c.audience=="agent","inputs":c.args,"outputs":output(c),
                    "permissions":permissions(c.path), "exitCodes":{"0":"success","1":"operation failed","2":"invalid arguments"},
                    "recovery":format!("atelier {} --help",c.path),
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
        None => String::new(),
        Some(id) => format!("Details: the {id} skill.\n"),
    }
}

/// Every command under `prefix`, one usage line and summary each.
pub fn area_help(prefix: &str) -> String {
    let mut out = format!("usage: atelier {prefix} <command>\n");
    for spec in COMMANDS.iter().filter(|c| c.path.starts_with(&format!("{prefix} "))) {
        out.push_str(&format!("  {}\n      {}\n", usage_line(spec), spec.summary));
    }
    out.push_str(&providers(prefix));
    for guide in COMMANDS.iter().filter(|c| c.path.starts_with(&format!("{prefix} ")))
        .filter_map(|c| c.guide).collect::<std::collections::BTreeSet<_>>() {
        out.push_str(&more(Some(guide)));
    }
    out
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
pub(crate) fn matched(words: &[String]) -> Option<&'static Spec> {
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
            let options = &words[1..];
            let groups = options.iter().any(|s| s == "--groups");
            let as_json = options.iter().any(|s| s == "--json");
            match options.iter().find(|s| !matches!(s.as_str(), "--json" | "--groups")) {
                None if groups => {
                    if let Err(error) = guides::print_groups(as_json) {
                        if error.kind() != std::io::ErrorKind::BrokenPipe {
                            eprintln!("atelier: {error}");
                            return CommandCheck::Done(1);
                        }
                    }
                }
                None if as_json => println!("{}", serde_json::to_string_pretty(&json()).unwrap_or_default()),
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
        for spec in COMMANDS.iter() {
            assert!(seen.insert(spec.path), "{} is listed twice", spec.path);
            assert!(spec.example.starts_with(&format!("atelier {}", spec.path)), "{}", spec.path);
        }
    }
}

pub fn permission(path:&str)->&'static str {
    match path.split(' ').next().unwrap_or_default(){
        "tool" if path.starts_with("tool worker ")=>"worker.manage",
        "library"=>"settings.global",
        "worker" =>"worker.manage","account"|"provider"=>"account.manage","permissions"=>"permissions.manage",
        "file" if matches!(path,"file read"|"file list"|"file preview"|"file media")=>"file.read",
        "project"=>"project.manage","file"|"git"|"terminal"|"agent-file"|"editor"=>"file.write",
        "tool" if path.starts_with("tool ledger")=>"settings.project","settings"=>"settings.global","plugin"|"connector"|"mcp"=>"plugin.install",
        "worktree"=>"worktree.manage","system"|"update"|"remote"|"service"|"storage"|"sudo"=>"system.manage",
        "task"=>"task.decide","workflow"=>"workflow.decide","device" if path=="device drafts"=>"device.drafts",
        _=>"chat.manage"
    }
}
pub(crate) fn extra_permissions(path: &str) -> &'static [&'static str] {
    match path {
        "project set" => &["settings.project", "file.write"],
        _ => &[],
    }
}

pub(crate) fn permissions(path: &str) -> Vec<&'static str> {
    let mut permissions = vec![permission(path)];
    permissions.extend_from_slice(extra_permissions(path));
    permissions
}

/// Whether a command shows the user a control in the chat. The chat draws it
/// from the command's plain output, so `--json` changes nothing there.
pub(crate) fn shows_a_control(path: &str) -> bool {
    matches!(
        path,
        "app show" | "mcp add" | "mcp login" | "mcp logout" | "plugin show"
            | "connector show" | "connector add" | "connector import" | "connector login" | "connector reconnect" | "connector enable"
            | "connector logout" | "connector remove"
    )
}

pub fn example(c:&Spec)->String{
    if c.audience!="agent" || c.example.contains("--json") || shows_a_control(c.path){return c.example.to_string()}
    let (cmd,tail)=c.example.split_once(" <").unwrap_or((c.example,""));
    if tail.is_empty(){format!("{cmd} --json")}else{format!("{cmd} --json <{tail}")}
}
pub fn output(c:&Spec)->Value{
    json!({"resource":c.path.split_whitespace().next(),"effect":c.effect,"format":"json"})
}

/// Dispatch registered agent requests. Plain legacy invocations retain their
/// original text and widget output. JSON never interleaves progress messages.
pub async fn dispatch(args:&[String])->Option<i32>{
    use crate::workbench::app_cli::{send,flag,input};
    let spec=matched(args)?;
    let path=spec.path;
    let extended=EXTRA.iter().any(|s|s.path==path);
    let json_mode=args.iter().any(|s|s=="--json");
    let tail:Vec<String>=args.iter().skip(path.split(' ').count()).filter(|s|*s!="--json").cloned().collect();
    let actor=std::env::var(crate::workbench::memory::CHAT_ENV).unwrap_or_default();
    if actor.is_empty() && matches!(path, "project show" | "project list") {
        return None;
    }
    let structured=match path{
        "project set" | "project show" | "project list" => !actor.is_empty(),
        "settings set"|"settings get"=>tail.first().is_some_and(|s|s.contains('.')),
        "settings list"=>json_mode && std::env::var_os("ATELIER_CHAT_SESSION_ID").is_some(),
        "chat reload"=>!tail.is_empty() && std::env::var_os("ATELIER_CHAT_SESSION_ID").is_some(),
        "chat send"|"chat read"|"chat list"|"workflow save"|"workflow start"|"workflow wait"|"library save"=>json_mode,
        _=>false
    };
    if !extended && !structured{
        // A legacy writer still has to pass the calling chat's policy. Keep
        // its argument parsing, input stream and output format intact.
        if !actor.is_empty() && spec.audience=="agent" && spec.effect!="read" {
            let body=json!({"path":path,"args":tail,"actor":actor,"input":null,"cwd":std::env::current_dir().unwrap_or_default(),"authorizeOnly":true});
            let check=send(reqwest::Method::POST,"/api/workbench/agent",&[],&body).await
                .unwrap_or_else(|e|json!({"error":{"code":"unavailable","message":e}}));
            if check["result"]!=true {
                if json_mode {println!("{}",check["error"])}
                else {eprintln!("atelier: {}",check["error"]["message"].as_str().unwrap_or("Could not verify chat permissions"))}
                return Some(1)
            }
        }
        if !json_mode || spec.audience!="agent" || spec.args.contains("--json") || path.starts_with("app ") || shows_a_control(path){return None}
        let output=std::process::Command::new(std::env::current_exe().ok()?).args(args.iter().filter(|s|*s!="--json"))
            .stdin(std::process::Stdio::inherit()).output();
        return Some(match output{
            Ok(o) if o.status.success()=>{
                let result=serde_json::from_slice(&o.stdout).unwrap_or_else(|_|json!({"output":String::from_utf8_lossy(&o.stdout)}));
                println!("{result}");0
            }
            Ok(o)=>{println!("{}",json!({"code":"operation_failed","message":String::from_utf8_lossy(&o.stderr),"nextCommand":format!("atelier {path} --help")}));1}
            Err(e)=>{println!("{}",json!({"code":"launch_failed","message":e.to_string()}));1}
        })
    }
    let needs_input=matches!(path,"project set"|"chat import"|"provider configure"|"preset save"|"workflow save"|"settings patch"|"library save"|"worker answer"|"chat answer" ) || matches!(path,"file write"|"agent-file write") && flag(&tail,"--text").is_none();
    let data=if let Some(data)=flag(&tail,"--data"){match serde_json::from_str(data){Ok(v)=>v,Err(e)=>{println!("{}",json!({"code":"invalid_input","message":e.to_string()}));return Some(2)}}}else if needs_input || flag(&tail,"--input").is_some(){
        match input(&tail){Ok(v)=>v,Err(e)=>{println!("{}",json!({"code":"invalid_input","message":e}));return Some(2)}}
    }else{Value::Null};
    let body=json!({"path":path,"args":tail,"actor":actor,"input":data,"cwd":std::env::current_dir().unwrap_or_default()});
    let response=send(reqwest::Method::POST,"/api/workbench/agent",&[],&body).await.unwrap_or_else(|e|json!({"error":{"code":"unavailable","message":e}}));
    let ok=response.get("result").is_some();
    let out=if ok{&response["result"]}else{&response["error"]};
    if json_mode {println!("{out}")} else {println!("{}",serde_json::to_string_pretty(out).unwrap_or_default())}
    Some(if ok{0}else{1})
}
