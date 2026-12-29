# Copy audit: coined phrasing (2026-12-02)

How this was made: every string literal in `src/` (6,349 strings) and `server/src/` (4,225 strings) was extracted mechanically. Each string was then read and checked against the wording a well-known app would use (GitHub, Linear, VS Code, Slack, macOS Settings, git/gh). Tests, CSS, regexes and ids were skipped. Each table below covers one sixth of the strings.

## Coined vocabulary and its standard term

The same paraphrases repeat across the UI, errors, CLI help, agent prompts, logs, comments, file names and commit messages. The count is the number of lines in `src/` + `server/src/` (excluding tests) matching the term, comments included.

| Coined | Standard | Lines |
|---|---|---|
| brand | provider | 1,871 |
| held / holding / kept / in line / waiting message | queued / queue (messages); assigned to (tasks); using (memory) | 1,710 |
| helper / sent off / sent away / worker (Claude subagent) | subagent | 937 + 73 |
| picture | image | 797 |
| the reader / the owner / the person / he / his | the user | 641 + 507 + 165 + ~400 |
| gate | hook | 508 |
| the app answered N / did not answer | request failed (N) / timed out | 508 |
| Made … | Created … | 336 |
| the kit | the SDK | 242 |
| upkeep | maintenance / background jobs | 93 |
| turn on / turn off / is on | enable / disable / enabled | 91 |
| is gone | not found / deleted / dropped | 89 |
| let go | release / close | 81 |
| by hand | manually | 72 |
| writing box | message input (composer) | 69 |
| allowance | usage limit | 68 |
| could not be read / Reading… | Couldn't load / Loading… | 63 + many |
| fold up / folds itself up / Summarising | compact / compaction / Compacting | |
| Shrink (database) | Compact | |
| Took the stash back / Threw away every change | Popped stash / Discarded all changes | |
| Picked … out of … | Extracted … from … | |
| Asked GitHub / Asked Docker to … | Ran gh / Ran docker … | |
| Not done / Not saved / Not copied | Couldn't save / Couldn't copy … | |
| tick (an item) | mark complete / check off | |
| take back (a queued message) | cancel | |
| cut short / earlier output dropped | truncated | |
| ceiling (tokens) | limit | |
| Tool servers / add-on | MCP servers / plugin | |
| Refills | Resets | |
| retired | archived / legacy / deprecated | |
| leftover(s) | orphaned processes | |
| Ask first / Edit freely / Do not ask / Skip all checks | Default / Accept edits / Don't ask / Bypass permissions | |
| X is Y, not Z / give … / say why … (validation) | X must be Y / X is required | |

Coined file names: `src/workbench/said-what-it-ran.ts`, `sent-away.tsx`, `what-it-runs.tsx`, `where-to-work.tsx`, `held-messages.tsx`, `machine-words.ts`, `machine-lines.ts`, `machine-look.ts`, `picture-viewer.tsx`, `picture-shape.ts`, `token-picture.ts`, `window-now.ts`, `terminal-habits.ts`, `fold.ts`, `src/hooks/held-at-the-end.ts`, `server/src/doing.rs`, `handover.rs`, `join.rs`, `laid_down.rs`, `needs.rs`, `routes/workbench/tell.rs`, `upkeep/`, `workbench/leftovers.rs`, `leftover_tree.rs`, `transcript_pictures.rs`, `kit_words.rs`.

Commit messages also use the same register: "Tests seed old logs the old way and use output the picture scrub keeps", "Search finds the words of a reply still arriving, which wait aside until they are folded into the item".

Two possibly deliberate domain terms need a decision rather than a fix: grid "prove / proved" (standard: verify / verified), and the task "owner" in agent-facing text (standard: user).

## Front end, part 1 (settings, app pages)

| Location | Audience (UI / agent / CLI / log) | Current text | Standard replacement |
|---|---|---|---|
| src/components/settings/extensions-panel.tsx:198, mcp-catalogue.tsx:348, plugin-catalogue.tsx:242, mcp-servers-panel.tsx:331, provider-settings-panel.tsx:380, provider-section.tsx:133, item-page.tsx:209 | UI | "Reading…", "Reading accounts…", "Reading README…" | "Loading…", "Loading accounts…", "Loading README…" |
| src/components/settings/extensions-panel.tsx:183,186; mcp-servers-panel.tsx:319 | UI (error toast) | "Not done" | "Couldn't complete action" / "Action failed" |
| src/components/settings/copy-to-accounts.tsx:143; mcp-catalogue.tsx:273; plugin-catalogue.tsx:151,157; project-settings-screen.tsx:227 | UI (error toast) | "Not copied", "Not added", "Not installed", "Not saved" | "Couldn't copy settings", "Couldn't add server", "Couldn't install plugin", "Couldn't save changes" |
| src/components/settings/topics-settings.tsx:61; watcher-presets-settings.tsx:87 | UI (error) | "The app answered ${status}" | "Request failed (${status})" |
| src/components/settings/mcp-servers-panel.tsx:327 | UI | "The MCP servers could not be read." | "Couldn't load MCP servers." |
| src/components/settings/task-types-settings.tsx:86 | UI | "The task types could not be read." | "Couldn't load task types." |
| src/components/settings/about-settings.tsx:124 | UI | "You will not be told about this one" | "You won't be notified about this version" |
| src/components/settings/about-settings.tsx:217 | UI | "Not now" / "Stop being told about this version" | "Skip this version" / "You won't be notified about this version" |
| src/components/settings/about-settings.tsx:136 | UI | "Un-skip" | "Unskip" / "Undo skip" |
| src/components/settings/about-settings.tsx:95 | UI | "An update is ready" | "Update available" |
| src/components/settings/about-settings.tsx:102 | UI | "Could not check" | "Couldn't check for updates" |
| src/components/settings/about-settings.tsx:150 | UI | "Downloads, checks, then restarts" | "Downloads, verifies, and restarts" |
| src/components/settings/about-settings.tsx:176 | UI | "Get it from GitHub" | "Download from GitHub" |
| src/components/settings/chat-name-editor.tsx:231 | UI | "Named by hand" | "Renamed manually" / "Custom name" |
| src/components/settings/watcher-presets-settings.tsx:67 | UI | "Only when run by hand" | "Manual only" |
| src/app/settings/page.tsx:49 (hint "Theme, type"), src/components/settings/appearance-settings.tsx:45 (title "Type") | UI | "Type" | "Typography" / "Font" |
| src/components/project-settings-screen.tsx:372 | UI | "Settings kept" | "Settings location" / "Store settings" |
| src/components/project-settings-screen.tsx:386 | UI | "Hidden from the list, kept" | "Hide from the project list" |
| src/components/project-settings-screen.tsx:397,403,412 | UI | Label "Delete" with description "From the list only; files stay" (dialog then says "Remove this project from the list?") | "Remove project" / "Removes it from Atelier. Files on disk aren't deleted." |
| src/components/project-settings-screen.tsx:318 | UI (aria) | "Which file" | "Settings file" |
| src/components/agent-files-browser.tsx:242 | UI | "Available to create" | "Not created" / "New file" |
| src/components/settings/copy-to-accounts.tsx:161,185 | UI (headings) | "What" / "Where" | "Settings to copy" / "Destination accounts" |
| src/components/settings/copy-to-accounts.tsx:51 | UI | "Settings unset here are cleared there" | "Overwrites settings in the destination account" |
| src/components/settings/mcp-servers-panel.tsx:204,215 | UI (aria) | "Kind" / "Where" | "Type" / "Scope" |
| src/components/settings/mcp-servers-panel.tsx:550 | UI | "Add here" | "Add to this account" |
| src/components/settings/provider-schema.ts:101 | UI | "Edits pass, commands ask" | "Auto-approve file edits; ask before commands" |
| src/components/settings/provider-schema.ts:104 | UI | "Refuses instead" | "Deny anything not pre-approved" |
| src/components/settings/provider-schema.ts:105 | UI | "Nothing asks" | "Skip all permission prompts" |
| src/components/settings/provider-schema.ts:135,136 | UI | "Empty hides it" | "Leave empty to omit" |
| src/components/settings/provider-schema.ts:136 | UI | "Pull request line" | "Pull request attribution" |
| src/components/settings/provider-schema.ts:262 | UI | "Nowhere" (option for "Open files in") | "None" / "Don't open" |
| src/components/settings/provider-schema.ts:314 | UI | "While writing" (hint for Network access) | "In workspace-write mode" |
| src/components/settings/provider-schema.ts:301 | UI | "When the model asks" | "On request" (Codex's own term) |
| src/components/settings/provider-settings-panel.tsx:104 | UI | "Yours" | "Custom" |
| src/components/settings/provider-settings-panel.tsx:143,168 | UI | "another value" / "Another value…" | "Custom value" / "Custom…" |
| src/components/settings/provider-settings-panel.tsx:268 | UI (validation) | "This line is / These lines are not NAME=value: …" | "Invalid format. Use NAME=value: …" |
| src/components/settings/remote-access-settings.tsx:446,538 | UI | "Home network address" | "Local network address" / "LAN address" |
| src/components/settings/remote-access-settings.tsx:145,146,152 | UI | "Home network and Tailscale" / "Anyone on your Wi-Fi can open it" / "No access from your Wi-Fi" | "Local network and Tailscale" / "Accessible to devices on your local network" / "Not accessible from your local network" |
| src/components/settings/remote-access-settings.tsx:336 | UI | "Turning it off…" / "Turning it on…" | "Disabling…" / "Enabling…" |
| src/components/settings/remote-access-settings.tsx:463 | UI | "Currently {host}" | "Bound to {host}" |
| src/components/settings/remote-access-settings.tsx:507 | UI | "Quit Atelier and start it again to use …" | "Restart Atelier to apply changes" |
| src/components/settings/shared-library.tsx:425 | UI (narrating hint) | "What a new chat starts with. Skills load when used." | "System prompt for new chats. Skills are loaded on demand." |
| src/components/settings/tags-settings.tsx:156 | UI | "The tag is taken off every project that carries it. This cannot be undone." | "This tag will be removed from all projects. This can't be undone." |
| src/components/settings/task-types-settings.tsx:97,98 | UI (hint) | "The types this project's tasks may use. A project gets the types set for all projects, and can add its own and turn any off." | "Task types available in this project. Inherits global types; you can add or disable types." |
| src/components/settings/tasks-switch.tsx:29 | UI | "…Open chats pick this up when they reconnect." | "Open chats apply this after they reconnect." |
| src/components/settings/tasks-switch.tsx:86 | UI | "Same as app (On/Off)" | "Default (On/Off)" / "Use global setting" |
| src/components/settings/watcher-presets-settings.tsx:306 | UI | "Reset to the app version" | "Reset to default" |
| src/components/settings/watcher-presets-settings.tsx:76 | UI | "Edited" (other screens use "Customized") | "Customized" / "Modified" |
| src/components/settings/watcher-presets-settings.tsx:377 | UI | "The watcher runs only when the chat did something since its last run." | "Runs only if the chat has new activity since the last run." |
| src/components/settings/topics-settings.tsx:252 | UI | "What agents use to attach to this topic" | "Name agents use to reference this topic" |
| src/components/settings/workflow-runs.tsx:46 | UI (status) | "Needs you" | "Needs input" / "Awaiting approval" |
| src/components/settings/workflows-editor.tsx:268 | UI | "Runs at once" / "More runs wait in a queue" | "Max concurrent runs" / "Additional runs are queued" |
| src/components/settings/agent-memories.tsx:87 | UI | "Nothing matches." | "No results" |
| src/components/reference-badge.tsx:176 | UI (tooltip) | "Asks the agent to make a task of this message" | "Ask the agent to create a task from this message" |

**Recurring coined terms**
- "Reading…" / "could not be read" → "Loading…" / "Couldn't load"
- "Not done" / "Not copied" / "Not added" / "Not installed" / "Not saved" → "Couldn't <verb> …" / "… failed"
- "The app answered" → "Request failed"
- "told" ("You will not be told", "Stop being told") → "notified"
- "by hand" ("Named by hand", "run by hand") → "manually" / "manual"
- "Home network" / "your Wi-Fi" → "local network" / "LAN"
- "Turning it on/off" → "Enabling/Disabling"
- "Yours" / "Another value" → "Custom"
- "the app version" / "Same as app" → "default" / "global setting"
- "What" / "Where" / "Which file" / "Kind" (labels and headings) → "Settings to copy" / "Destination" / "Scope" / "Type"
- "Empty hides it" → "Leave empty to omit"

## Front end, part 2 (chat, search, CLI labels)

## Copy scan: ts-01 (front-end strings)

I read all 1565 lines of `/tmp/copyscan/ts-01` and opened the source for the strings where it wasn't clear who sees them. Nothing was edited.

| Location | Audience | Current text | Standard replacement |
|---|---|---|---|
| src/workbench/chat-state.ts:1078 | UI | "…It draws here as it goes; the writing box comes back when they let go of it." | "Output appears here live. The message input returns when the other session closes the chat." |
| src/workbench/chat-state.ts:1058, 1059 | UI | "Somebody has this chat open in a terminal" / "Another program has this chat open" | "This chat is open in a terminal" / "This chat is open in another app" |
| src/workbench/chat-sidebar.tsx:88 | UI (sidebar heading) | "Open elsewhere" | "Open in another app" / "In use" |
| src/workbench/chat-tab.tsx:3087, 3092 | UI | "Attach a picture or a file" | "Attach image or file" |
| src/workbench/chat-tab.tsx:729 | UI | "${n} more since you scrolled up — back to now" / "Back to the newest message" | "${n} new messages" / "Jump to latest" |
| src/workbench/chat-tab.tsx:1136 | UI tooltip | "Send now, into the turn that is running (Ctrl/Cmd + Enter)" | "Send now (Ctrl/Cmd + Enter)" or "Interrupt and send" |
| src/workbench/chat-tab.tsx:1138 | UI tooltip | "Hold it until this turn is over (Enter)" | "Queue message (Enter)" |
| src/workbench/chat-tab.tsx:1103 | UI | "Atelier approves each tool request for you, in any permission mode. Plans still wait for you." | "Automatically approves all tool requests. Plans still need your approval." |
| src/workbench/chat-tab.tsx:1105 | UI | "Tool requests wait for you, as the permission mode says." | "Tool requests follow the permission mode." |
| src/workbench/chat-tab.tsx:1233 | UI menu | "Message kinds" | "Message types" / "Filter messages" |
| src/workbench/chat-tab.tsx:2479 | UI error | "That message is still waiting. …" | "Message is still queued. …" |
| src/workbench/chat-tab.tsx:2580 | UI error | "That could not be attached. …" | "Couldn't attach file. …" |
| src/workbench/chat-state.ts:323 | UI status | "Summarising" (a code comment says it deliberately avoids "Compacting") | "Compacting" |
| src/workbench/chat-state.ts:313 | UI status | "Coming back" | "Resuming" / "Reconnecting" |
| src/workbench/chat-state.ts:326 | UI status | "Asleep" | "Inactive" / "Suspended" |
| src/workbench/chat-state.ts:165, 316 | UI status | "Answering" | "Responding" |
| src/workbench/chat-state.ts:170, 318 | UI status | "Background working" | "Running in background" |
| src/workbench/chat-state.ts:167, 319 | UI status | "Waiting for you" | "Needs input" / "Waiting for input" |
| src/workbench/chat-state.ts:1038 | UI | "1 helper" / "${n} helpers" | "1 subagent" / "${n} subagents" |
| src/workbench/chat-sidebar.tsx:1093 | UI | "Hide/Show the agents' own chats" | "Hide/Show agent-created chats" |
| src/workbench/chat-sidebar.tsx:1129 | UI menu label | "Start with" | "New chat with" / "Provider" |
| src/workbench/chat-right-rail.tsx:193 | UI (aria) | "What this chat has touched" | "Chat details" |
| src/workbench/agent-view.tsx:125 | UI hint | "Sent through the main chat" | "Sent via the parent chat" (or remove) |
| src/workbench/close-chat-dialog.tsx:155-156 | UI tooltip | "${mem} itself, ${mem} in N processes under it" | "${mem} (process), ${mem} in N child processes" |
| src/workbench/close-chat-dialog.tsx:365 | UI | "· frees ${mem}" | "· ${mem} freed" / "Frees ${mem}" (borderline) |
| src/workbench/accounts-settings.tsx:327 | UI | "Name the account. Signing in to it follows." | "Enter a name for this account. You'll sign in next." |
| src/workbench/accounts-settings.tsx:363 | UI status | "Not asked yet." | "Status unknown" / "Not checked" |
| src/workbench/accounts-settings.tsx:237 | UI (aria) | "Open new chats on ${name}" | "Use ${name} for new chats" / "Set as default" |
| src/workbench/active-guidance.tsx:25-37 | UI | "Guidance" / "Active guidance" / "Included in this connection" / "Available on demand" | "Context" / "Loaded context" / "Loaded in this session" / "Available when needed" |
| src/workbench/active-guidance.tsx:37 | UI hint | "This lists shared guidance, not every native provider instruction." | "Shows shared instructions only. Provider instructions aren't listed." |
| src/search/search.tsx:37 | UI | "Leave out" (for `-word`) | "Exclude" |
| src/search/search.tsx:312 | UI (aria) | "Look in" | "Search in" / "Scope" |
| src/search/search.tsx:347 | UI | "Order" | "Sort by" |
| src/workbench/attachment-store.ts:78 | UI error | "${name} could not be kept" | "Couldn't upload ${name}" / "Couldn't save ${name}" |
| src/workbench/attachment-viewer.tsx:159 | UI | "Reading" | "Loading…" |
| src/lib/update-run.ts:61 | UI status | "Checking the download" | "Verifying" |
| src/lib/api.ts:1263, 1279, 1309, 1324, 1399, 1454, 1468, 1480, 1491, 1507, 1518, 1525, 1536, 1595; src/search/ask.tsx:126 | UI error | "the app answered ${status}" | "Request failed (${status})" / "Server returned ${status}" |
| src/lib/api.ts:244 | UI error | "no answer from the app in ${n}s — it may be stopped, or busy" | "Request timed out after ${n}s. The server may be down or busy." |
| src/lib/identity.ts:15-16 | dev error | "the build did not say what the product is called: NEXT_PUBLIC_PRODUCT_NAME is unset, which…" | "NEXT_PUBLIC_PRODUCT_NAME is not set. It is defined in next.config.js and vitest.config.ts from server/src/identity.rs." |
| src/workbench/atelier-commands.generated.ts:82; atelier-labels.ts:74 | CLI / agent | "Run a session gate a project's settings name" (garbled); "Ran the ${} gate" | "Run a session hook defined in project settings"; "Ran the ${} hook" |
| atelier-commands.generated.ts:28; atelier-labels.ts:68, 106 | CLI / UI | "Show app addresses" / "Read the Atelier addresses" / "Read the Chrome address" | "Show app URLs" / "Read Atelier URLs" / "Read the Chrome CDP URL" |
| atelier-labels.ts:69 | UI | "Checked what Atelier needs installed" | "Checked dependencies" |
| atelier-commands.generated.ts:109; atelier-labels.ts:77 | CLI / UI | "Stop starting Atelier at login" / "Stopped Atelier from starting at login" | "Disable start at login" / "Disabled start at login" |
| atelier-commands.generated.ts:199, 208, 820, 1135; atelier-labels.ts:191 | CLI / agent | "Ask the owner for root access…", "Wait for the owner to answer a grant", "Propose a task to the owner", "Stop the run for the owner", "Stopped the run for the owner" | "user": "Request root access from the user", "Wait for a grant to be approved or denied", "Propose a task to the user", "Pause the run for user input" |
| atelier-commands.generated.ts:235; atelier-labels.ts:91 | CLI / UI | "Ask for more items on a grant…" / "Asked for more on root access ${id}" | "Request additional permissions for a grant" / "Requested more permissions for grant ${id}" |
| atelier-commands.generated.ts:280 | CLI | "Print every action tried under a grant" | "Show a grant's audit log" |
| atelier-labels.ts:82; atelier-commands.generated.ts:154 | UI / CLI | "Served root access" / "Serve root access (run by the system as root)" | "Ran the root helper" / "Run the root helper service (runs as root)" |
| atelier-labels.ts:86 | UI | "Undid root access ${id}" | "Reverted changes from grant ${id}" |
| atelier-commands.generated.ts:325 | CLI | "Capture a settled screen, or store an image, as an asset" | "Capture a screenshot once the page is idle, or save an image, as an asset" |
| atelier-commands.generated.ts:379 | CLI | "Show whether this worktree's Chrome runs" | "Show whether this worktree's Chrome is running" |
| atelier-commands.generated.ts:406, 415; atelier-labels.ts:110, 111, 113 | CLI / UI | "Print where library files are kept", "Print the library as this folder sees it", "Read where the library is kept", "Listed the library", "Served the library skills" | "Print skill library paths", "List skills available in this directory", "Read skill library paths", "Listed skills", "Started the skills MCP server" |
| atelier-commands.generated.ts:442; atelier-labels.ts:114 | CLI / UI | "Print where memories are kept" / "Read where memories are kept" | "Print memory storage paths" |
| atelier-commands.generated.ts:514 | CLI | "Take back messages queued for a worker chat" | "Cancel queued messages for a worker chat" |
| atelier-commands.generated.ts:550; atelier-labels.ts:126; atelier-labels.ts:81 | CLI / UI | "Make a ledger topic" / "Made ledger topic ${}" / "Made a passkey setup code" | "Create…" / "Created…" / "Generated a passkey setup code" |
| atelier-commands.generated.ts:631 | CLI | "Turn work in progress into the attempt it became" | "Mark an in-progress entry as finished and record its outcome" |
| atelier-commands.generated.ts:622 | CLI | "Explain why an attempt turned out as it did" | "Record why an attempt succeeded or failed" |
| atelier-commands.generated.ts:640 | CLI | "Print what this chat's ledger holds" | "Print this chat's ledger entries" |
| atelier-commands.generated.ts:784, 793, 1378, 1387, 1396; atelier-labels.ts:152, 153, 219, 220 | CLI / UI | "Turn a task type… off / back on", "Turn a plugin on/off", "whether each is on", "Turned on/off …" | "Disable/Enable…", "whether each is enabled", "Enabled/Disabled…" |
| atelier-commands.generated.ts:838 | CLI | "Run an item's checks and tick it when they pass" | "…and mark it complete when they pass" |
| atelier-commands.generated.ts:919, 1234, 1270, 460; atelier-labels.ts:167, 202, 206, 116, 188 | CLI / UI | "Read a task", "Read the current project", "Read one library item", "Read one memory" (all for `show` subcommands) | "Show a task / Show the current project / Show a library item / Show a memory" |
| atelier-commands.generated.ts:1018 | CLI | "Ask a fresh agent which cases a cell misses" | "Ask a new agent to find missing test cases for a cell" |
| atelier-commands.generated.ts:1036, 1045, 1090; atelier-labels.ts:180 | CLI / UI | "Run a cell's checks and prove it", "Rerun proved cells' checks", "List proved cells to audit", "Proved ${}" | "verify / verified": "Run a cell's checks and mark it verified", "Rerun checks on verified cells", "Verified ${}" |
| atelier-commands.generated.ts:1108 | CLI | "Read a workflow (as the JSON save takes with --json), or with no ID the one this run's chat runs" | "Show a workflow (--json prints the format `workflow save` accepts). Without an ID, shows the current run's workflow." |
| atelier-commands.generated.ts:1126 | CLI | "Wait inside the run's stage" | "Pause the current stage" |
| atelier-commands.generated.ts:1324, 1333, 1342; atelier-labels.ts:212-214 | CLI / UI | "List the app's controls: what each changes, where it is and who may change it", "Find the control that does what the text asks", "Show one of the app's controls to the person in the chat", "Looked up an app control" | "List app settings with their location and permissions", "Search settings by description", "Show a setting to the user in the chat", "Searched app settings" |
| atelier-commands.generated.ts:1360, 1369 | CLI | "Show the person the sign-in/sign-out for an MCP server" | "Prompt the user to sign in to / sign out of an MCP server" |
| command-label-audit.ts:266, 387, 389 (expected verbs); the visible strings are in src/workbench/said-what-it-ran.ts:534, 535, 670, 673, 706, 1193, 1194, 1222 | UI (command labels) | "Made a branch/worktree/folder/file", "Took the stash back", "Threw away every change / untracked files" | "Created…", "Applied stash" / "Popped stash", "Discarded all changes / Removed untracked files" |

### Recurring coined terms
- **writing box**: message input / composer
- **let go (of)**: release / close
- **picture**: image
- **held / holder** (chat "held" by a terminal): open in another session / locked
- **elsewhere** ("Open elsewhere"): in another app/session
- **the app answered**: server returned / request failed
- **owner / the person**: user
- **helper(s)**: subagent(s)
- **Summarising**: Compacting
- **Asleep / dormant**: Inactive / Suspended
- **Coming back**: Resuming / Reconnecting
- **Answering**: Responding
- **turn on / turn off / is on**: enable / disable / enabled
- **Made**: Created
- **Threw (away)**: Discarded
- **Took (the stash back)**: Applied / Popped
- **Read** (used for `show` commands): Show
- **prove / proved**: verify / verified
- **gate**: hook
- **addresses**: URLs
- **where … is kept**: path / location
- **control(s)** (app settings): setting(s)
- **guidance**: context / instructions
- **Leave out**: Exclude
- **kinds**: types
- **settled** (screen): idle / stable
- **take back**: cancel
- **tick**: mark complete

## Front end, part 3 (queue, message filter, files, grids)

The table below covers all 1,571 lines of `/tmp/copyscan/ts-02`. I opened the source wherever I needed it to tell what users see from what is internal. I skipped internal strings: CSS, regexes, key names, test samples, and the `from`/`ours`/`means` notes inside `machine-words.ts`. Those notes still use the same coined words, so they're in the grep list at the end.

| Location | Audience | Current text | Standard replacement |
|---|---|---|---|
| src/workbench/queued-messages.tsx:33-35 | UI | "Kept while the chat is stopped" / "Kept, N in line" / "Waiting, N in line" / "Next, when this turn ends" / "Sending now" | "Queued (chat stopped)" / "Queued · #N" / "Up next" / "Sending…" |
| src/workbench/queued-messages.tsx:99 | UI | "Send this now, into the turn that is running" | "Send now" |
| src/workbench/queued-messages.tsx:113 | UI | "Put it back in the writing box" | "Edit message" (move back to composer) |
| src/workbench/queued-messages.tsx:118,127,132 | UI | "Edit waiting message" / "Drop it" / "Drop waiting message" | "Edit queued message" / "Delete" / "Delete queued message" |
| src/workbench/file-preview.tsx:301; picture-viewer.tsx:238,239,251; imported-history.ts:260; message-filter.ts:141; machine-words.ts:1080 | UI | "Fit picture to view", "Picture", "Close the picture", "Picture N", "Pictures you pasted", "You pasted a picture." | "Fit image to view", "Image", "Close image", "Image N", "Pasted images", "You pasted an image." |
| src/workbench/message-filter.ts:118 | UI | "The machine’s own" (vs "For you") | "System" (vs "Important" / "User-facing") |
| src/workbench/message-filter.ts:125-128 | UI | "Waiting on a service" / "News" / "Routine" | "Rate limits & retries" / "Background" / "Status" (or "Verbose") |
| src/workbench/message-filter.ts:142-169 | UI | "What a command printed", "Chats handed to a worker", "The chat’s own notes", "An agent shutting down", "A chat started over", "How a turn ended", "Commands you refused", "The model refusing", "Mirror trouble", "Hooks answering", "Your allowance", "Status pings", "Agents sent off", "Agents reporting back", "Hooks working", "The app’s own notes" | "Command output", "Forks", "System notes", "Worker shutdown", "Conversation reset", "Turn results", "Denied permissions", "Model refusals", "Mirror errors", "Hook responses", "Rate limits", "Status updates", "Subagents started", "Subagent results", "Hook progress", "App notices" |
| src/workbench/filter-tree.tsx:64,181 | UI | "Kinds of message" / "Which kinds of message show" | "Message types" / "Filter messages" |
| src/workbench/filter-tree.tsx:123 | UI | "Show what is under X" / "Fold X" | "Expand X" / "Collapse X" |
| src/workbench/filter-tree.tsx:202,223 | UI | "Show every kind" | "Show all" |
| src/workbench/filter-tree.tsx:220 | UI | "The one row here is switched off." / "All N rows here are switched off." | "All message types are hidden." |
| src/workbench/machine-words.ts:235-242 | UI | Permission modes "Ask first" / "Edit freely" / "Plan only" / "Do not ask" / "Automatic" / "Skip all checks", with hints "ask before anything risky", "change files without asking", "plan only, and change nothing", "stop asking about tools", "decide for itself", "skip every permission check" | Claude Code's names: "Default" / "Accept edits" / "Plan mode" / "Don't ask" / "Auto" / "Bypass permissions" |
| src/workbench/machine-words.ts:166-196 (hook timing labels) | UI | "when a notice goes up", "when a turn ends badly", "when a sent-off agent starts/ends", "before the chat folds itself up", "after the chat folded itself up", "when something is refused", "when a piece of work is created/finishes", "when an add-on asks you something", "when you answer an add-on", "when a working copy is cut", "when the working folder changes", "when a message is drawn" | Use the hook event names or plain phrasing: "on notification", "on turn failure", "on subagent start/stop", "before/after compaction", "on permission denied", "on task created/completed", "on MCP elicitation", "on elicitation result", "on worktree created", "on working directory change", "on message display" |
| src/workbench/machine-words.ts:794,799 | UI | "Your X rule is running" / "Your X rule …" | "Hook X is running" / "Hook X …" |
| src/workbench/machine-words.ts:378-380 | UI | "Asking the model" / "Folding this chat up to make room" / "Sitting idle" | "Requesting…" / "Compacting conversation…" / "Idle" |
| src/workbench/machine-words.ts:397-398 | UI | "You asked this chat to fold itself up" / "This chat filled up and folded itself up" | "Conversation compacted (manual)" / "Conversation auto-compacted" |
| src/workbench/machine-words.ts:687-688 | UI | "This chat folds its own history up as the window fills." / "This chat does not fold its own history up." | "Auto-compact is on." / "Auto-compact is off." |
| src/workbench/machine-words.ts:209-211 | UI | "Hit the turn limit" / "Hit the spending limit" / "Could not answer in the shape asked for" | "Max turns reached" / "Budget limit reached" / "Structured output failed" |
| src/workbench/machine-words.ts:111-120 | UI | "your seat is allowed none", "you are allowed none", "it is turned off for you", "the kit could not find out why", "the kit does not say why" | "your plan doesn't include it", "your limit is set to $0", "disabled for your account", "reason unavailable", "reason unknown" |
| src/workbench/machine-words.ts:133-136 | UI | "There is no extra usage behind it" / "The extra usage behind it is running low." / "You are running on extra usage now." | "Extra usage isn't enabled" / "Extra usage is running low." / "You're now using extra usage." |
| src/workbench/machine-words.ts:347 | UI | "has run out, and buying credits is the way on" | "has run out. Buy credits to continue." |
| src/workbench/machine-words.ts:814,888 | UI | "— nothing more runs until X" / "nothing more runs on this chat until the window comes back, or until it is paid for" | "Resets at X" / "Paused until the limit resets or you add credits" |
| src/workbench/machine-words.ts:150-151 | UI | "the app it was running under closed" / "driving it from elsewhere was turned off" | "the host app exited" / "remote control was disabled" |
| src/workbench/machine-words.ts:424 | UI | "was called off" | "was cancelled" |
| src/workbench/machine-words.ts:1061,1066; machine-lines.ts:378 | UI | "A sent-off agent came home." / "Something changed about an agent you sent off." | "Subagent completed." / "Subagent updated." |
| src/workbench/machine-words.ts:1141 | UI | "This chat was handed to a worker to carry on." | "Chat forked to a subagent." |
| src/workbench/machine-words.ts:1164 | UI | "You stopped this run while a tool was going." | "Interrupted while a tool was running." |
| src/workbench/machine-words.ts:1124 | UI | "That command said: X" / "That command printed nothing." | "Command output: X" / "No output." |
| src/workbench/machine-words.ts:1168 | UI | "The chat wrote a note of its own here: X." | "System note: X" |
| src/workbench/machine-words.ts:721,747 | UI | "This turn is done and there is something to look at" / "This chat has nothing on the go." | "Turn complete, ready for review" / "No active tasks" |
| src/workbench/machine-words.ts:572 | UI | "The app asked the agent to do something." | "Atelier sent a request to the agent." |
| src/workbench/machine-lines.ts:376-377,410; machine-words.ts:85-88 | UI | "Your usage allowance changed." / "Your weekly allowance …" ("allowance" throughout) | "Rate limit status updated" / "Your weekly usage limit …" |
| src/workbench/fold.ts:396 | UI | "The chat it was running in went to sleep, so nothing reported how it ended." | "The chat was suspended before this finished. Result unknown." |
| src/workbench/fold.ts:907,1457 | UI | "helper <id>" | "Subagent <id>" |
| src/workbench/composer-attachments.ts:159 | UI | "X is empty, so there is nothing to attach." | "Can't attach X: file is empty." |
| src/workbench/composer-attachments.ts:161 | UI | "X is larger than N MB, which is more than a message can carry." | "X exceeds the N MB attachment limit." |
| src/workbench/composer-files.ts:288 | UI (aria) | "What to look for" | "Search scope" |
| src/workbench/composer-files.ts:434 | UI | "Ask the agent to make a task of this message" | "Create a task from this message" |
| src/workbench/file-actions.tsx:204,220,240,262 | UI | "That could not be deleted/duplicated/created/renamed" | "Couldn't delete/duplicate/create/rename X. Try again." |
| src/workbench/file-actions.tsx:340 | UI | "Keep" (button in the Move to Trash dialog) | "Cancel" |
| src/workbench/file-actions.tsx:365 | UI | "X stays in the folder it is in; only its name changes." | Remove (it explains what the user can already see) |
| src/workbench/file-preview.tsx:178 | UI (aria) | "Show the file as" | "View as" |
| src/workbench/file-search.tsx:129 | UI | "Best" (sort option) | "Relevance" |
| src/workbench/file-tree.tsx:515 | UI | "Nothing to show" | "No files" |
| src/workbench/file-viewer.tsx:333; path-quick-view.tsx:114 | UI | "Reading…" | "Loading…" |
| src/workbench/file-viewer.tsx:339 | UI | "Too large to colour — showing it plain." | "File too large for syntax highlighting." |
| src/workbench/file-viewer.tsx:377 | UI | "Keep mine" | "Keep my changes" / "Overwrite" |
| src/workbench/files-tab.tsx:440 | UI | "This file could not be read." | "Couldn't open file." |
| src/workbench/files-tab.tsx:530 | UI | "Files root" | "Worktree" |
| src/workbench/files-tab.tsx:590 | UI | "Pick a file" | "Select a file to view" |
| src/workbench/git-diff-view.tsx:142 | UI | "long, click to read" | "Large diff, click to load" |
| src/workbench/ran-terminal.tsx:179 | UI | "… earlier output dropped" | "… earlier output truncated" |
| src/workbench/controls/mcp-server-control.tsx:51 | UI | "Not done: X" | "Failed: X" |
| src/workbench/controls.generated.ts:203,228,252,454,475,497,517,682,411,708,606 | UI / agent | "Settings for theme and type", "Settings for alerts and devices", "Settings for sign-ins for each provider", "Settings for how much memory the app may use", "Settings for the shell terminals run", "Settings for reaching the app from another device", "Settings for the template new chats are named by", "Settings for whether tasks are used, and their types", "Settings for the version and updates" | "Theme and text size", "Notifications and devices", "Provider accounts", "Memory limit", "Terminal shell", "Access from other devices", "Chat naming template", "Enable tasks and task types", "Version and updates" |
| src/workbench/dependencies-settings.tsx:58 | UI | "Checking this computer…" | "Checking dependencies…" |
| src/workbench/new-chat-settings.tsx:44 | UI | "The agent a new chat opens on" | "Default agent for new chats" |
| src/workbench/new-chat-settings.tsx:54 | UI | "Not chosen" | "Not set" |
| src/workbench/memory-settings.tsx:86 | UI | "A chat over this is stopped and restarted. Empty is no limit." | "Chats that exceed this limit are restarted. Leave empty for no limit." |
| src/workbench/memory-settings.tsx:51 | UI | "A memory limit has to be a number of gigabytes." | "Enter a number in GB." |
| src/workbench/notifications.ts:80 | UI / log | "the tray could not be cleared: N" | "Couldn't mark notifications as read (N)" |
| src/workbench/new-chat-defaults.ts:58 | UI / log | "the app answered N" | "Request failed (N)" |
| src/workbench/plan-usage.ts:402 | UI | "any moment" | "soon" |
| src/workbench/root-access/passkey.ts:30,55 | UI | "No passkey was used" / "No passkey was made" | "Passkey verification cancelled" / "Couldn't create passkey" |
| src/workbench/root-access/root-grant-card.tsx:89,230,267 | UI | "Undone" (status) / "Undo all" | "Rolled back" / "Roll back" |
| src/workbench/root-access/root-grant-card.tsx:223 | UI | "Wants" | "Requests" |
| src/workbench/grids/cell-detail.tsx:149; grids/grid-card.tsx:242; grids/grids-view.tsx:158 | UI | "Row back" / "N back" | "Row restored" / "N restored" |
| src/workbench/grids/cell-detail.tsx:148 | UI | "N/A asked" | "N/A requested" |
| src/workbench/grids/cell-detail.tsx:147 | UI | "Left open" | "Kept open" / "Unresolved" |
| src/workbench/grids/cell-detail.tsx:150; grids/selection.ts:93; grids/grids-view.tsx:305 | UI | "Column retired" / "Show retired (N)" | "Column archived" / "Show archived (N)" |
| src/workbench/grids/grids-view.tsx:223 | UI | "Left out" | "Excluded" |
| src/workbench/grids/grid-heatmap.tsx:103,232 | UI | "No checks: its cells need one" / "Missing: the row search no longer lists it" | "No checks defined" / "Missing: not found in the latest row search" |
| src/workbench/grids/grid-card.tsx:157 | UI | "Kept as the grid's own column: X" | "Kept as a custom column: X" |
| src/workbench/grids/* ("Proved", "No proof yet", "Proof rule", "N/M proved") | UI | "Proved" / "Proof" | Borderline: it may be the feature's chosen term. The standard word would be "Verified" / "Evidence". |

**Recurring coined terms** (for grepping comments and identifiers):
- "writing box" means the message input / composer
- "picture" means image
- "held" / "kept" / "waiting message" / "in line" mean a queued message / the queue
- "drop" (a message) means delete / remove
- "sent-off agent" / "agent you sent off" / "helper" / "worker" (carrying a chat on) mean a subagent / fork
- "came home" / "reporting back" mean completed / subagent result
- "fold up" / "folds itself up" / "fold-up" mean compact / compaction (note that "Fold X" in filter-tree also means collapse)
- "allowance" means usage limit / rate limit
- "window comes back" / "keeping its books" mean the limit resets / usage tracking
- "the kit" means the SDK (Claude Agent SDK)
- "rule" (for a hook) means hook
- "add-on" means plugin / MCP server
- "working copy … cut" means worktree created
- "working folder" means working directory
- "drawn" (a message is drawn) means rendered / displayed
- "notice goes up" means notification
- "piece of work" means task
- "ends badly" means fails
- "went to sleep" / "fell asleep" mean suspended / stopped
- "machine line" / "the machine’s own" mean system message
- "his" / "him" / "the reader" (in comments and `means` notes) mean the user
- "kinds of message" / "every kind" mean message types / all
- "switched off" (filter) means hidden
- "That could not be X" means "Couldn't X. Try again."
- "Reading…" means Loading…
- "retired" means archived / removed
- "back" (row back) means restored
- "Undone" means rolled back

## Front end, part 4 (command labels, tasks, terminal, storage)

Every line of ts-03 was read (1,722 entries in 50 files). Where wording alone left it unclear whether a string is shown to users, I checked the source.

| Location | Audience | Current text | Standard replacement |
|---|---|---|---|
| src/workbench/said-what-it-ran.ts:534 | UI | Threw away untracked files | Removed untracked files (git clean) |
| said-what-it-ran.ts:535 | UI | Threw away every change | Discarded all changes |
| said-what-it-ran.ts:567 | UI | Deleted what it found | Deleted matching files |
| said-what-it-ran.ts:670, 706, 1193, 1194, 1222 | UI | Made a branch / Made a worktree / Made ${…} (folder, file) / Made a temporary folder, file | Created a branch / Created a worktree / Created ${…} / Created a temporary folder, file |
| said-what-it-ran.ts:673 | UI | Took the stash back | Popped the stash / Applied the stash |
| said-what-it-ran.ts:693 | UI | Started a repository | Initialized a repository |
| said-what-it-ran.ts:698 | UI | Named the current commit | Described the current commit (git describe) |
| said-what-it-ran.ts:741–747, 1084, 1086 | UI | Built / Checked / Linted / Formatted / Benchmarked the Rust side; Built / Vetted the Go side | Built the Rust project (cargo build), Linted with Clippy, etc.; Built the Go project, Ran go vet |
| said-what-it-ran.ts:751 | UI | Read the Rust dependency tree | Showed the dependency tree (cargo tree) |
| said-what-it-ran.ts:869, 912 | UI | Read the dependencies | Listed dependencies |
| said-what-it-ran.ts:872, 1212, 1213, 1216 | UI | Packed the package / Packed an archive | Created a package (npm pack) / Created an archive |
| said-what-it-ran.ts:1058, 1059, 1281, 1308, 1320; service-action.ts:119 | UI | Asked the GitHub API / Asked GitHub for ${…} / Asked systemd for ${…} / Asked Docker to ${…} / Asked the cluster to ${…} / Asked ${…} to do something | Called the GitHub API / Ran gh ${…} / Ran systemctl ${…} / Ran docker ${…} / Ran kubectl ${…} / Used ${service} |
| said-what-it-ran.ts:1107, 1112 | UI | Read the top of ${…} / Read the end of ${…} | Read the first lines of ${…} (head) / Read the last lines of ${…} (tail) |
| said-what-it-ran.ts:1119 | UI | Measured what is on disk | Checked disk usage |
| said-what-it-ran.ts:1121 | UI | Read the text out of ${…} | Extracted text from ${…} |
| said-what-it-ran.ts:1173 | UI | Looked through the tree | Searched the directory tree |
| said-what-it-ran.ts:1189, 1192, 1348, 1351 | UI | Picked lines out of ${…} / Picked fields out of a file, input, some JSON / Picked columns out of text | Extracted lines from ${…} / Extracted fields from a file, input, JSON (jq) / Extracted columns (cut) |
| said-what-it-ran.ts:1360, 1362 | UI | Picked a folder out of a path / Picked a file name out of a path | Got the directory name (dirname) / Got the file name (basename) |
| said-what-it-ran.ts:1260 | UI | Copied files across | Synced files (rsync) |
| said-what-it-ran.ts:1264 | UI | Listed what is running | Listed processes |
| said-what-it-ran.ts:1266–1268 | UI | Checked what is listening | Checked listening ports |
| said-what-it-ran.ts:1335, 1336 | UI | Worked on a picture | Edited an image |
| said-what-it-ran.ts:1375 | UI | Checked how long the system has run | Checked uptime |
| said-what-it-ran.ts:1990 | UI | Looked at the screen | Took a screenshot |
| said-what-it-ran.ts:1997, 2001 | UI | Clicked something on the page / Hovered over something | Clicked an element / Hovered over an element |
| said-what-it-ran.ts:2009 | UI | Read the network traffic | Listed network requests |
| said-what-it-ran.ts:2011, 2012 | UI | Started measuring the page / Stopped measuring the page | Started a performance trace / Stopped a performance trace |
| said-what-it-ran.ts:2014 | UI | Pretended to be another device | Emulated a device |
| said-what-it-ran.ts:2083, 2086 | UI | Checked on a command left running / Stopped a command left running | Checked a background command / Stopped a background command |
| said-what-it-ran.ts:2091, 2094–2104, 2114, 2115, 2117, 2118 | UI | Sent off a helper to ${…} / Messaged a helper / Gave a helper more work / Listed the helpers / Started a helper again / Read what a helper came back with / Started a helper team / Removed a helper team | Started a subagent / Messaged a subagent / Sent a follow-up to a subagent / Listed subagents / Resumed a subagent / Read subagent output / Created a team / Deleted a team |
| said-what-it-ran.ts:2110, 2112, 2113, 2116 | UI | Started a piece of work / Moved a piece of work on / Read a piece of work / Listed the work in flight | Created a task / Updated a task / Read a task / Listed tasks |
| said-what-it-ran.ts:2123 | UI | Looked for a tool it could use | Searched for tools |
| said-what-it-ran.ts:2140 | UI | Put a plan up for you | Proposed a plan |
| said-what-it-ran.ts:2144, 2145 | UI | Watched for something to happen / Set when to look again | Started a monitor / Scheduled a wake-up |
| said-what-it-ran.ts:2146 | UI | Reported what the review found | Reported review findings |
| sent-away.tsx:72 | UI | waiting on you | needs input |
| sent-away.tsx:219 | UI | Not stopped. … / Not sent to the background. … | Couldn't stop subagent. … / Couldn't move subagent to background. … |
| transcript-rows.tsx:106 | UI | an agent this chat sent off | a subagent |
| search-panel.tsx:166 | UI | Best (sort option) | Relevance |
| search-panel.tsx:87 | UI | Started in (App / Terminal) | Source |
| search-panel.tsx:77 | UI | When | Date |
| storage-settings.tsx:476 | UI | Images and files no chat shows are deleted too. | Unused images and files are also deleted. |
| storage-settings.tsx:765, 785 | UI | …${…} that no chat or archive shows… / ${…} no chat shows · ${…} | …${…} not used by any chat or archive… / ${…} unused · ${…} |
| storage-settings.tsx:786 | UI | Every stored image and file is shown in a chat. | No unused images or files. |
| storage-settings.tsx:790 | UI | Files can be deleted once the installed app is updated and running. | Update Atelier to delete unused files. |
| storage-settings.tsx:878, 1042 | UI | "${…}" and the images and files only it shows are deleted. | "${…}" and its images and files will be deleted. |
| storage-settings.tsx:871 | UI | "${…}" moves to a compressed archive and leaves the chat list. | "${…}" will be archived and removed from the chat list. |
| storage-settings.tsx:772, 774, 811, 812, 819, 940, 941, 943 | UI | Shrink chat database? / Shrink / Shrinking… / Shrink the database… | Compact database? / Compact / Compacting… / Compact the database… |
| storage-settings.tsx:215 | UI | Space from deleted chats. New chats reuse it. | Reclaimable space |
| storage-settings.tsx:680 | UI | Couldn't clear | Cleanup failed |
| storage-settings.tsx:968 | UI | Couldn't clear the chat. | Couldn't delete the chat. Try again. |
| storage-rules.ts:123 | UI | No effect. ${Rule n} already ${…}. | Overridden by ${rule n}. |
| tasks/checks.ts:217 | UI | Proves nothing | Trivial assertion |
| tasks/checks.ts:298 | UI | red pattern | expected failure pattern |
| tasks/progress.ts:105; task-card.tsx:930 | UI | Passes without the change | Passes without the fix (should fail first) |
| tasks/progress.ts:193 | UI | Its checks pass | All checks passed |
| tasks/task-card.tsx:411 | UI | Default items | Requirements |
| tasks/task-card.tsx:542, 570, 581 | UI | · reference image asked for | · reference image requested |
| tasks/task-card.tsx:1516, 1659 | UI | Just doing it, without a task / Just do it | Continued without a task / Skip task |
| tasks/task-card.tsx:1049; task-event-row.tsx:113 | UI | Taken / Taken by this chat | Claimed / Assigned to this chat |
| task-card.tsx:1050; task-event-row.tsx:114 (plus Release buttons at task-card.tsx:1036, tasks-tab.tsx:263) | UI | Released / Release | Unassigned / Unassign |
| tasks/task-card.tsx:1203; task-event-row.tsx:144; tasks-tab.tsx:631 | UI | Finished with shortfalls / with shortfalls | Done with unmet criteria |
| tasks/task-card.tsx:1457; task-event-row.tsx:195 | UI | Needed to continue | Required to unblock |
| tasks/task-card.tsx:1228 | UI | Show the whole result | Show full result |
| terminal-history.tsx:109, 252, 253, 1341–1342 | UI | Search the commands you have run (before) | Search command history |
| terminal-history.tsx:142 | UI | the server answered ${…} | Server returned ${status} |
| terminal-history.tsx:146 | UI | the history could not be read | Couldn't load command history |
| terminal-history.tsx:219 | UI | Reading what you have run before… | Loading history… |
| terminal-history.tsx:221 | UI | ${…} keeps its history in a form this app cannot read, so there is nothing to search. | ${shell} history format isn't supported. |
| terminal-history.tsx:224 | UI | Nothing you have run matches that. | No matching commands |
| terminal-history.tsx:288 | UI | The one you pick goes to the prompt to run or change — nothing is run for you. | Selected command is inserted at the prompt without running. |
| terminal-settings.tsx:94 | UI | The terminal's shell setting could not be read. | Couldn't load shell setting. |
| terminal-settings.tsx:115 | UI | The program a terminal tab runs. Leave it empty to open whatever this computer opens on its own. | Shell used for new terminal tabs. Leave empty to use the system default. |
| terminal-settings.tsx:155 | UI | Tabs already open keep the shell they started with. The next tab you open uses this one. | Applies to new terminal tabs. |
| terminal-shells.tsx:326, 360, 425 | UI | The shell would not start / The shell would not close / The shells already running could not be listed | Couldn't start shell / Couldn't close shell / Couldn't list running shells |
| terminal-tabs.tsx:76, 90, 99 | UI | Shells / Close the shell in ${…} / Open another shell | Terminal tabs / Close terminal / New terminal |
| terminal-tabs.tsx:133 | UI | Stop what is running (Ctrl-C) | Interrupt (Ctrl+C) |
| token-view.tsx:294; usage-view.tsx:210 | UI | Tool servers | MCP servers |
| token-view.tsx:399 | UI | Reading… | Loading… |
| usage-view.tsx:265, 329 | UI | Refills your … | Resets your … |
| usage-view.tsx:335 | UI | Keep it (dialog button) | Cancel |
| usage-view.tsx:399 | UI | Could not reset your limits. Nothing was used. | Couldn't reset your limits. Your reset wasn't used. |
| use-session.ts:47 | UI | could not read the picture | Couldn't read image |
| use-session.ts:118 | UI | That was too large to send. Try it with fewer pictures attached. | Message too large. Try attaching fewer images. |
| use-session.ts:119 | UI | This app no longer recognises you. Reload the page. | Session expired. Reload the page. |
| use-session.ts:120 | UI | This chat is not yours to write to at the moment. | You don't have permission to send messages in this chat. |
| use-session.ts:121 | UI | That chat is no longer there. | Chat not found. |
| use-session.ts:122, 123 | UI | The server is not answering. It may still be starting up. | Can't reach the server. It may still be starting. |
| use-session.ts:124 | UI | The server took too long to answer. | Request timed out. |
| waiting.ts:47 | UI | what is waiting could not be read: ${…} | Couldn't load pending items: ${…} |
| watchers-section.tsx:92 | UI | Warned (status) | Warning |
| watchers-section.tsx:306 | UI | It stops watching this chat, and its chat is deleted. | The watcher and its chat will be deleted. |
| watchers-section.tsx:461 | UI | No more watchers | All presets added |
| workers-section.tsx:224 | UI | Worker of ${…} | Subagent of ${…} |
| what-it-runs.tsx:296 | UI | Model — the brand's own default | Model — provider default |
| sign-in-dialog.tsx:176 | UI | ${…} does the signing in. This app never sees your password. | You'll sign in with ${provider}. Atelier never sees your password. |
| sign-in-dialog.tsx:346 | UI | …Sign in again to keep going. | …Sign in again to continue. |
| where-to-work.tsx:368 | UI | Could not read worktrees, so this chat will run in the main checkout: | Couldn't load worktrees. This chat will run in the project root: |
| worktree-badge.tsx:44, 88; worktree-missing.tsx:30, 69 | UI | The request failed | Something went wrong. Try again. |

**Recurring coined terms**
- "helper", "an agent this chat sent off", "worker" → subagent
- "sent off" / "sent away" (also the file name `sent-away.tsx`) → spawned / launched / backgrounded
- "piece of work", "work in flight" → task, tasks
- "Made …" → Created …
- "Asked X (to …)" → Ran / Called / Queried X
- "Picked … out of …" → Extracted … from …
- "Threw away" → Discarded / Removed
- "the Rust side" / "the Go side" → the Rust / Go project
- "picture" → image
- "what you have run (before)" → command history
- "could not be read" / "would not start" / "would not close" → Couldn't load / Couldn't start / Couldn't close
- "not answering" / "took too long to answer" → can't reach / timed out
- "Shrink" (database) → Compact
- "no chat shows" / "only it shows" → unused / unreferenced
- "Taken" / "Released" → Claimed / Unassigned
- "shortfalls" → unmet criteria
- "Needed to continue" → Required / Blocked on
- "Tool servers" → MCP servers
- "Refills" → Resets
- "Reading…" → Loading…
- "Waiting for you" / "waiting on you" → Needs input
- Coined file names to grep: `said-what-it-ran.ts`, `sent-away.tsx`, `what-it-runs.tsx`, `where-to-work.tsx`, `terminal-habits.ts`, `window-now.ts`; and the comment term "writing box" appears at `use-session.ts:114`.

## Server, part 1 (CLI, git, push, root access)

| Location | Audience (UI / agent / CLI / log) | Current text | Standard replacement |
|---|---|---|---|
| server/src/commands.rs:61 | CLI | Run a session gate a project's settings name | Run a hook named in the project's settings |
| server/src/rules.rs:339 | CLI | `{name}` is not the name of a gate | `{name}` is not a known hook |
| server/src/join.rs:203; server/src/workbench/acp/adapter.rs:125 | CLI / log | could not take the retired Goose gate plugin out / could not tidy the retired Goose gate plugin | Could not remove the legacy Goose hook plugin |
| server/src/join.rs:198; server/src/routes/projects.rs:122 | CLI / log | could not take retired board hooks out | Could not remove legacy board hooks |
| server/src/rules.rs:225 | CLI | Took {taken} old chat-status hook{} out of {}. | Removed {taken} legacy chat-status hook(s) from {}. |
| server/src/commands.rs:64 | CLI | Stop starting Atelier at login | Don't start Atelier at login (or: Remove the login item) |
| server/src/commands.rs:98 | CLI | Print the library as this folder sees it | List the skills available in this folder |
| server/src/commands.rs:109; server/src/routes/workbench/workers.rs:166 | CLI / agent | Take back messages queued for a worker chat / The message waits until the worker's turn ends. To take it back: … | Cancel queued messages for a worker chat / Message queued until the worker's turn ends. To cancel it: … |
| server/src/commands.rs:121; server/src/routes/workbench/ledger.rs:425; server/src/routes/workbench/watchers.rs:897 | CLI / agent | Explain why an attempt turned out as it did / nobody found out why it turned out as it did | Record the cause of an attempt's result / the cause of the result was never recorded |
| server/src/commands.rs:122; server/src/routes/workbench/ledger.rs:311 | CLI / agent | Turn work in progress into the attempt it became / outcome is required: the tried entry the work became | Record the outcome of an in-progress entry / outcome is required: the resulting "tried" entry |
| server/src/commands.rs:175 | CLI | Read a workflow (as the JSON save takes with --json), or with no ID the one this run's chat runs | Show a workflow (`--json` prints the format `save` accepts). With no ID, shows the current run's workflow |
| server/src/commands.rs:178 | CLI | Stop the run for the owner | Block the run until the owner responds |
| server/src/commands.rs:200 | CLI | Find the control that does what the text asks | Search app controls |
| server/src/commands.rs:201, 203, 204; server/src/workbench/app_cli.rs:620, 621, 626, 666, 668 | CLI / agent | Show the person the sign-in for an MCP server / the person confirms / the person does / Hand the person a control / Signing in to {id} needs the person | Prompt the user to sign in to an MCP server / requires user confirmation / user only / Show the user a control / Signing in to {id} requires the user |
| server/src/commands.rs:205-207, 139-140; server/src/workbench/controls.rs:98, 99, 105, 106 | CLI / agent | whether each is on / Turn a plugin on / Turn off / Turn a task type … off | whether each is enabled / Enable plugin / Disable / Disable a task type |
| server/src/doing.rs:257; server/src/personal.rs:56 | CLI | this computer names no home folder (to tidy personal skills out of) | Home directory not found |
| server/src/doing.rs:276; server/src/workbench/extensions.rs:487; server/src/workbench/codex_plugins.rs:333 | CLI / log | {} is not something this can read, so it was left alone / … so it was left alone | {} is not valid JSON; skipped |
| server/src/handover.rs:199, 209 | log | could not remember the look at {} / job name "program looks" | could not save the binary fingerprint for {} / "binary fingerprint" |
| server/src/handover.rs:367 | log | restarting at the reader's request | restarting at the user's request |
| server/src/handover.rs:445, 451 | log | …standing down so this computer can start whatever replaced it / standing down so it takes over | …shutting down so the replacement can start / shutting down for the new version |
| server/src/handover.rs:521 | CLI | That copy is {} ({}), {}. | The running instance is {} ({}), {}. |
| server/src/local_host.rs:311, 315, 331, 335 | log / UI | refused a terminal request naming a host this machine does not answer to / The terminal answers only to this machine's own names and addresses. / The terminal answers only to pages this machine served itself. | Rejected terminal request with an unrecognized Host header / Terminal access is only allowed from this machine. / Terminal requests must come from this app's origin. |
| server/src/main.rs:140 | log | carried screen {path} could not be unpacked | embedded asset {path} could not be decompressed |
| server/src/main.rs:893 | CLI | the server stopped without saying why | The server exited unexpectedly |
| server/src/main.rs:936 | log | this program cannot be told to stop by signal | could not install the signal handler |
| server/src/needs.rs:35; server/src/routes/environment.rs:33 | CLI / UI | reading and writing your project / projects and history | Version control |
| server/src/push.rs:217 | log | a push could not be sealed for {} | Could not encrypt the push notification for {} |
| server/src/push.rs:293, 312, 370, 384 | log | a chat could not be read to push about it / what was announced about a chat could not be written down / what waits on the owner could not be read to push about it / what was announced about a waiting item could not be written down | failed to load chat for push notification / failed to record notification state / failed to load pending items for push / failed to record notification state for pending item |
| server/src/push.rs:264; server/src/routes/workbench/watchers.rs:494; server/src/routes/workbench/workers.rs:265; server/src/routes/workbench/workflow_runs.rs:1258 | log | push watching fell {missed} events behind (and the same for watchers, worker reports, workflow runs) | {subscriber} lagged; skipped {missed} events |
| server/src/remote.rs:783, 785, 805 | log | reachable from away: serving port… / reaching this from away is switched on but did not start | remote access: serving port… / Remote access is enabled but failed to start |
| server/src/reachable.rs:405 | CLI | Local access only. Settings > Remote access changes what it answers on. | Local access only. Change this in Settings > Access > Remote access. |
| server/src/remote.rs:717, 743 | CLI | It said: {spoke} | Output: {spoke} |
| server/src/root_grant/helper.rs:156 | agent / CLI | {} is a link; only real files are written | {} is a symlink; only regular files can be written |
| server/src/root_grant/helper.rs:298 | CLI | {other} is not something the helper does | Unknown helper command: {other} |
| server/src/root_grant/helper.rs:311 | agent / CLI | scope is listed or anything | scope must be "listed" or "anything" |
| server/src/root_grant/helper.rs:321 | agent / CLI | a listed grant lists at least one package, service or file | A listed grant must include at least one package, service or file |
| server/src/root_grant/helper.rs:356 | agent / UI | the grant changed after it was shown: look at it again | This grant changed since you viewed it. Review it again. |
| server/src/root_grant/helper.rs:711 | CLI | some changes could not be put back | Some changes could not be rolled back |
| server/src/root_grant/passkey.rs:87 | UI | the passkey did not check it was you | User verification was not performed |
| server/src/routes/fs.rs:672, 701, 874 | UI | That path names nothing / That is not a name / A new thing is a file or a folder | Path is empty / Invalid name / Type must be "file" or "folder" |
| server/src/routes/fs.rs:762, 878 | UI | {name} is already there | {name} already exists |
| server/src/routes/fs/search.rs:412, 417 | agent (tool schema) | Hands back at most 400 lines at a time / The first line wanted | Returns at most 400 lines at a time / Line number to start from |
| server/src/routes/fs/search.rs:515; server/src/routes/workbench/ai_search.rs:218; server/src/search/agent.rs:137 | UI | Say what the file was about. / Say what the chat was about. / Say what you are looking for. | Enter a search query. |
| server/src/routes/workbench/ai_search.rs:80 | agent | …then what was said in order, a page at a time | …then its messages in order, one page at a time |
| server/src/search/agent.rs:200 | UI | The agent finished without naming any {}. | The search returned no {}. |
| server/src/routes/git.rs:563 | UI | Could not make somewhere for ssh to ask for the passphrase | Could not create the SSH askpass helper |
| server/src/routes/git.rs:2771 | UI | git described that commit in a shape this server does not know | Unexpected git output for that commit |
| server/src/routes/git.rs:2175, 2748, 2754, 2764 | UI | A commit name / No commit named {named} in this repository | A commit ref / Commit {named} not found |
| server/src/routes/git.rs:3122, 3135, 3198 | UI | A worktree needs a name; {name:?} is not one / A worktree's name is one plain folder name: {name:?} is not / A worktree is checked out on a branch; none was named | Invalid worktree name: {name} / Worktree name can't contain path separators / Branch is required |
| server/src/routes/memory_settings.rs:90; server/src/routes/search_settings.rs:101 | UI | A chat can be given between X and Y GB, not {gb}. / A search can be given between X and Y seconds | Memory limit must be between X and Y GB. / Timeout must be between X and Y seconds. |
| server/src/routes/update_settings.rs:78 | UI | A version to skip looks like 0.22.12, not {version:?}. | Enter a version like 0.22.12. |
| server/src/routes/new_chat.rs:160 | UI | {brand} does not sign in, so there is no account to start it on. | {brand} doesn't use accounts. |
| server/src/routes/projects.rs:336 | log | a deleted project's chats could not be retired | could not archive chats of the deleted project |
| server/src/routes/push.rs:57, 65, 80 | UI | A device has to give an endpoint and both of its keys to be pushed to. / This device could not be remembered / could not be forgotten | Push subscription requires an endpoint and keys. / Couldn't enable notifications on this device / Couldn't disable notifications on this device |
| server/src/routes/remote_access.rs:157 | UI | This copy was started by hand, so stopping it would leave nothing running. Quit it and run `{} run` again. | Atelier was started manually and can't be restarted from here. Quit it and run `{} run` again. (The literal also has a run of embedded spaces from a broken line continuation.) |
| server/src/routes/remote_access.rs:193 | UI | {wanted} is below 1024, which this app is not allowed to take. | Ports below 1024 require root. Choose 1024 or higher. |
| server/src/routes/version.rs:957, 962 | UI | the update archive carried no atelier program / carried an incomplete ACP adapter bundle | The update archive doesn't contain the atelier binary / contains an incomplete ACP adapter |
| server/src/routes/workbench/watcher_presets.rs:163 | agent / CLI | no copy of {id} is saved for {place} | No saved preset {id} in {scope} |
| server/src/routes/workbench/watchers.rs:757, 846 | log / agent | {} is gone | {} not found (or: was deleted) |
| server/src/routes/workbench/watchers.rs:948 | agent / UI label | off course | Drift |
| server/src/routes/workbench/workflow_runs.rs:558 | UI | {} ran {limit} times without getting through | {} failed after {limit} attempts |
| server/src/routes/workbench/workflow_runs.rs:632 | UI | {} reported "{outcome}", which no route takes | {} reported "{outcome}", but no transition matches it |
| server/src/routes/workbench/workflow_runs.rs:419, 722, 1491 | log | a waiting workflow run could not wake / could not move on / workflow runs could not tick | could not resume / could not advance / scheduler tick failed |
| server/src/routes/workbench/tell.rs:63, 73, 77 | log | a chat's turn could not be interrupted for a line / a line could not be sent to its chat / a line could not be held for its chat either | …for a message / a message could not be sent / a message could not be queued either |
| server/src/workbench/acp/client.rs:226 | UI / log | this agent speaks ACP {agreed}; this app speaks {SPEAKS} | ACP version mismatch: agent uses {agreed}, Atelier supports {SPEAKS} |
| server/src/workbench/acp/client.rs:686 | UI | {} refused this app a moment ago | {} rejected the connection. Try again in a moment. |
| server/src/workbench/acp/client.rs:749 | UI / log | {} named no commands in time | {} didn't list its commands before the timeout |
| server/src/workbench/acp/client.rs:1847, 1849, 1851 | agent / UI | {name} (this agent says it cannot be sent pictures, and the file was not kept) / (nothing was left of it to send) | {name} (this agent doesn't support image input; attachment dropped) / (empty attachment) |
| server/src/workbench/acp/client.rs:1961 | agent | [Left off: {}.] | [Omitted: {}.] |
| server/src/workbench/acp/client.rs:3885 | UI | the kit has no background task for this agent | No background task found for this agent |
| server/src/workbench/acp/client.rs:3900 | agent | A message for the agent you sent off (id {agent_id}), from the person watching this chat… | A message for your subagent (id {agent_id}) from the user… |
| server/src/workbench/acp/normalize.rs:746, 750 | UI | The turn stopped at the model's token ceiling… / …the provider's ceiling on requests in one turn. | The turn hit the model's max token limit… / …hit the per-turn request limit. |
| server/src/workbench/claude/history.rs:1136 | UI (alt) | Picture {} | Image {} |
| server/src/workbench/external.rs:398, 424, 545, 547 | UI | 1 helper / {} helpers | 1 subagent / {} subagents |
| server/src/workbench/external.rs:783 | log | taskkill refused provider holder {pid} | taskkill failed for provider process {pid} |
| server/src/workbench/claude/history.rs:820; server/src/workbench/codex/history.rs:156, 500; server/src/workbench/claude/record_scan.rs:103, 109 | log | could not keep Claude chat summaries / could not keep Codex rollout answers / could not keep the Codex thread listing / could not keep what the record passes found / job "record passes" | could not cache / save … / "transcript scan" |
| server/src/workbench/cleanup.rs:890, 1130, 1115 | log | chat record space not handed back / storage index not caught up | database space not reclaimed / storage index out of date |
| server/src/workbench/cleanup.rs:915 | UI | Not enough free space. Shrinking needs about {} free. | Not enough disk space. Compacting needs about {} free. |
| server/src/upkeep/mod.rs:67, 109, 117 | log | upkeep thread did not start / upkeep job failed / a long upkeep turn | background job / maintenance task … |
| server/src/workbench/codex/history.rs:935 | UI | Show Codex account allowance and reset times | Show Codex usage limits and reset times |
| server/src/workbench/controls.rs:35, 36, 50 | agent / CLI | alerts and devices / sign-ins for each provider / the tools the app needs | Notifications / Accounts / Dependencies |
| root_grant/helper.rs:80, 84, 307; watcher_presets.rs:101, 105, 121, 126; app_cli.rs:426, 568; controls.rs:225, 227 | CLI / agent | --minute-seconds is a whole number / minutes is from 1 to 1440 / output is notice, not {output} / {key} is a whole number of 0 or more / --brand is claude or codex, not {other} / params.{name} is one of {} | "… must be …" (e.g. "--brand must be claude or codex") |
| server/src/push.rs:224; server/src/workbench/docker.rs:393, 408; server/src/remote.rs:370, 715; server/src/workbench/extensions.rs:575; server/src/routes/workbench/watchers.rs:813 | log / CLI | a push service answered {status} / Docker answered {status} / did not answer in {}s / did not answer in JSON / did not answer in time | returned {status} / timed out after {}s / did not return valid JSON / timed out |

**Recurring coined terms** (to grep for in comments and identifiers):
- "gate" → hook
- "the person" / "the reader" → the user
- "helper(s)" (Claude subagents) → subagent(s); "sent off" → launched or spawned
- "line" (a chat message) → message
- "hold" / "held" → queue / queued
- "take back" → cancel
- "take … out" / "tidy" / "retired" → remove / clean up / legacy
- "left alone" / "kept" (meaning skipped) → skipped / unchanged
- "turn on" / "turn off" / "is on" → enable / disable / enabled
- "keep" (cache or persist) → save / cache
- "is gone" → not found / deleted
- "answer" / "answered" / "did not answer in" → respond / returned / timed out
- "said" / "spoke" (command output) → output / stderr
- "fell N events behind" → lagged
- "reachable from away" → remote access
- "standing down" → shutting down
- "picture(s)" → image(s)
- "ceiling" → limit
- "upkeep" → background or maintenance jobs
- "look" / "program looks" → fingerprint / checksum
- "turned out as it did" / "the attempt it became" → result / outcome
- "carried" → embedded / bundled / contains
- "names" as a verb ("names no home folder", "path names nothing", "named no commands") → has / is empty / listed
- "X is Y, not Z" in validation errors → "X must be Y"
- "handed back" → reclaimed
- "allowance" → usage limit

I read all 2,283 lines in full and opened the source wherever I needed to know who sees a string. I edited no files. Other issue: in `server/src/routes/remote_access.rs:157` a broken line continuation leaves a run of spaces inside the user-facing message.

## Server, part 2 (library, sign-in, tasks, grids, ledger)

| Location | Audience | Current text | Standard replacement |
|---|---|---|---|
| server/src/workbench/library.rs:1095 | agent | `{} applies here but is unavailable: missing {}.` | `{} is active but unavailable: missing requirement {}.` |
| server/src/workbench/library.rs:699 | UI | `Application guidance; maintained by Atelier` | `Built-in instructions (managed by Atelier)` |
| server/src/workbench/library.rs:282 | UI | `This condition was retired` | `This condition is no longer supported` |
| server/src/workbench/library.rs:216 | UI | `{} exceeds the reading limit` | `{} exceeds the maximum file size` |
| server/src/workbench/library.rs:234 | UI | `Condition path leaves the project` | `Condition path is outside the project` |
| server/src/workbench/library.rs:435 | UI | `{path} is absent` | `{path} does not exist` |
| server/src/workbench/library.rs:516 | UI | `Keep general instructions below 128 KiB` | `General instructions must be under 128 KiB` |
| server/src/workbench/library.rs:651 | UI | `A skill folder already owns this ID.` | `A skill folder already uses this ID.` |
| server/src/workbench/registry.rs:57 | UI | `This chat's brand cannot say what is in its window.` | `This provider doesn't report context window usage.` |
| server/src/workbench/signin.rs:143, :361 | UI | `{brand} does not sign in.` | `{provider} doesn't support sign-in.` |
| server/src/workbench/signin.rs:262, :265 | UI | `Claude did not answer in the form it says it does.` | `Unexpected response from claude auth status.` |
| server/src/workbench/signin.rs:166, :244 | UI | `{brand} did not answer in time.` | `{provider} timed out.` |
| server/src/workbench/signin.rs:203 | UI | `A terminal could not be opened to ask on: {why}` | `Couldn't open a terminal: {why}` |
| server/src/workbench/signin.rs:228, :248 | UI | `The answer could not be read: {why}` | `Couldn't read the response: {why}` |
| server/src/workbench/signin.rs:371 | UI | `The account's folder could not be made at {}` | `Couldn't create the account directory at {}` |
| server/src/workbench/signin.rs:411, :452 | UI | `The sign-in could not be typed into` / `The sign-in cannot be typed into.` | `Couldn't send input to the sign-in process.` |
| server/src/workbench/signin.rs:456 | UI | `The code could not be handed over: {why}` | `Couldn't submit the code: {why}` |
| server/src/workbench/signin.rs:466, :477 | UI | `The sign-ins cannot be reached.` | `Sign-in is unavailable. Try again.` |
| server/src/workbench/signin.rs:481 | UI | `That sign-in is not running.` | `No sign-in is in progress.` |
| server/src/workbench/provider.rs:128 | UI | `{} refused this app a moment ago` | `{provider} rejected the request. Try again shortly.` |
| server/src/workbench/plugin_catalogue.rs:243 | UI | `{name} has no copy on this computer yet` | `{name} hasn't been downloaded yet` |
| server/src/workbench/notice.rs:41 | UI (notification) | `Ready to read` | `New reply` / `Response ready` |
| server/src/workbench/provider_messages.rs:99, :101, :103 | UI status | `Context full` / `Stopped short` / `Provider problem` | `Context limit reached` / `Turn limit reached` / `Provider error` |
| server/src/workbench/provider_messages.rs:48 | UI | `The provider could not find something this chat pointed it at.` | `The provider couldn't find a referenced resource.` |
| server/src/workbench/memory_limit.rs:294, :275 | UI (chat notice) | `it was holding {}, over its {} memory limit` / `{} (PID {}) holding {}` | `it was using {}, over its {} memory limit` / `… using {}` |
| server/src/workbench/memory_limit.rs:231, :242, :373, :391 | log | `the app is stalled for memory; stopping the chat holding the most` / `stopped what the over-limit chat left running` / `a stopped chat could not be told why` | `memory pressure: stopping chat with highest usage` / `killed orphaned processes of over-limit chat` / `failed to notify stopped chat` |
| server/src/workbench/registry.rs:396 | UI | `The waiting message could not be sent, and is still waiting` | `The queued message couldn't be sent and is still queued` |
| server/src/workbench/provider_settings.rs:295, :299, :307 | UI | `… so it was left alone` | `… so it was not modified` |
| server/src/workbench/provider_settings.rs:159 | UI | `{} is managed by this machine and cannot be edited here` | `{} is set by system policy and can't be edited here` |
| server/src/workbench/item_detail.rs:690 | UI | `No repository is known for this server` | `No repository URL for this server` |
| server/src/workbench/ledger_cli.rs:170, :171, :175 | CLI | `saved for this project` / `saved for every project` / `replaces the one saved for every project` | `project` / `global` / `overrides global` |
| server/src/workbench/ledger_cli.rs:295 | CLI | `Running {}. Its warnings come to this chat.` | `Running {}. Warnings will be posted to this chat.` |
| server/src/workbench/ledger_cli.rs:134; server/src/workbench/worktrees.rs:91 | CLI | `Made topic {}` / `Cannot make {}` | `Created topic {}` / `Cannot create {}` |
| server/src/workbench/ledger_cli.rs:70 | CLI | `this command runs inside an Atelier chat (ATELIER_CHAT_SESSION_ID is not set)` | `this command must be run inside an Atelier chat (ATELIER_CHAT_SESSION_ID is not set)` |
| server/src/workbench/ledger.rs:713 | agent prompt | `What this work's ledger already holds. Do not repeat a settled entry without a reason…` | `Existing ledger entries for this work. Don't repeat a settled entry without a reason…` |
| server/src/workbench/ledger.rs:242 | CLI | `attach to the topic of your area from: atelier tool ledger topic list` | `attach to a topic listed by: atelier tool ledger topic list` |
| server/src/workbench/ledger.rs:227, :265, :564, :583, :606, :621 | CLI | `give the topic a name` / `say why the entry is wrong` / `give the technical cause…` / `say why #{n} is worth repeating` / `give the outcome as a tried entry` | `topic name is required` / `reason is required: why the entry is wrong` / `cause is required…` / `reason is required…` / `outcome must be a tried entry` |
| server/src/workbench/grids/cli.rs:109, :167, :172; server/src/workbench/tasks/cli.rs:489 | CLI | `Atelier named no project for this session` | `No project is associated with this session` |
| server/src/workbench/grids/cli.rs:493, :496, :498, :144; server/src/workbench/grids/step_tests.rs:247 | CLI | `{count} cells wait for other cells to be proved…` / `waits for` | `{count} cells are blocked by other cells…` / `is blocked by` / `depends on` |
| server/src/workbench/grids/cli.rs:157; server/src/workbench/tasks/types.rs:245 | CLI | `one that lists the cell ticks it with…` / `the server runs the item's checks and ticks it when all pass` | `marks it done with…` / `marks it done when all pass` |
| server/src/workbench/grids/cases.rs:404 | CLI / agent | `Atelier runs the coverage review: run … and it records what a fresh reviewer finds` | `Coverage review is run by Atelier: run … to run an independent review and record its findings` |
| server/src/workbench/grids/search.rs:138 | CLI | `…names "{other}" in of, which is not another row this run prints` | `…references "{other}" in of, which is not a row in this output` |
| server/src/workbench/grids/cli.rs:80; server/src/workbench/tasks/cli.rs:74; server/src/workbench/grids/cases.rs:180; server/src/workbench/grids/search.rs:99; server/src/workbench/tasks/catalog.rs:237, :255; server/src/workbench/tasks/types.rs:690 | CLI | `is given twice` / `is printed twice` / `is used twice` / `is named twice` | `duplicate option {name}` / `duplicate id "{id}"` |
| server/src/workbench/grids/cases.rs:159; server/src/workbench/grids/cli.rs:134, :700; server/src/workbench/tasks/cli.rs:120; server/src/workbench/tasks/catalog.rs:364; server/src/workbench/tasks/checks.rs:306; server/src/workbench/tasks/types.rs:697 | CLI | `give cases, dismiss or both` / `give --row or --col, not both` / `give {shape} as JSON…` / `give items, skills, …` / `give one or more checks` / `give checks or declined, not both` | `provide…` / `specify either --row or --col, not both` |
| server/src/workbench/grids/proof.rs:296; server/src/workbench/grids/search.rs:46; server/src/workbench/media.rs:149, :164, :193, :260, :262, :287, :332, :441, :613, :616, :644, :648, :679, :741, :763, :774, :839, :850, :874, :877, :895, :898, :932, :941, :944, :950, :953, :998, :1027, :1030, :1039, :1046 | agent (CLI validation) | `{key} is required and is a number` / `is required and is an object` / `{key} is true or false` / `composition is an object` / `evidence[].line is a whole number from 1 upwards` | `{key} is required and must be a number` / `must be an object` / `must be a boolean` / `must be an integer ≥ 1` |
| server/src/workbench/media.rs:196, :335, :445, :744, :766, :776, :801, :862 | agent | `a screen carries {}, and takes at most 60` / `{key} carries {}, and takes at most {most}` / `a row carries {}, but there are {}` | `a screen has {} components; maximum is 60` / `{key} has {} items; maximum is {most}` / `a row has {} cells but there are {} columns` |
| server/src/workbench/media.rs:1000, :1004 | agent | `{whose} is blank, and displayed text must say something` / `{whose} is {} characters, and stops at {max}` | `{whose} must not be empty` / `{whose} exceeds {max} characters` |
| server/src/workbench/media.rs:436, :512, :515 | agent | `states[].duration runs from 0 to 30 seconds` | `states[].duration must be between 0 and 30 seconds` |
| server/src/workbench/media.rs:211, :323, :398, :527, :804 | agent | `two components are called {id}: component ids are unique` | `duplicate component id "{id}"` |
| server/src/workbench/media.rs:827, :829 | agent | `names at least one node to light` / `a step lights {named}` | `must list at least one node to highlight` / `a step highlights {named}` |
| server/src/workbench/references.rs:419, :497 | agent | `(cut short)` / `(cut short; read the rest with git diff)` | `(truncated)` / `(truncated; see git diff for the rest)` |
| server/src/workbench/references.rs:437 | agent | `@chat:{id} is not a chat Atelier knows.` | `@chat:{id}: chat not found.` |
| server/src/workbench/references.rs:545, :546; server/src/workbench/tasks/cli.rs:481 | agent / CLI | `held by chat "{title}"` / `This session holds no tasks.` | `assigned to chat "{title}"` / `No tasks are assigned to this session.` |
| server/src/workbench/references.rs:521, :534, :606; server/src/workbench/tasks/git.rs:277–331; server/src/workbench/tasks/cli.rs:378, :231; server/src/workbench/tasks/types.rs:203, :1117 | agent prompt | `The owner asks…` / `Tell the owner so.` | `The user asks…` / `Tell the user.` (references.rs:624 already says "the user") |
| server/src/workbench/tasks/git.rs:301 | agent | `Atelier worked out:` | `Atelier detected:` |
| server/src/workbench/tasks/gate.rs:114, :229; server/src/workbench/grids/cli.rs:164, :190; server/src/workbench/tasks/cli.rs:171, :193, :374; server/src/workbench/ledger_cli.rs:83; server/src/workbench/workflow_cli.rs:36 | CLI | `start is refused: …` / `done is refused while a check fails` / `Atelier refused the request` | `Cannot start: …` / `Cannot mark done: a check is failing` / `Atelier rejected the request` |
| server/src/workbench/tasks/gate.rs:284 | CLI | `the amend cannot be filed: {}` | `the amendment cannot be submitted: {}` |
| server/src/workbench/tasks/catalog.rs:392 | CLI | `{summary} Nothing was different.` | `{summary} No changes.` |
| server/src/workbench/tasks/catalog.rs:353 | CLI | `"{name}" was made by the other scope; change its {key} there` | `"{name}" is defined in the other scope; change its {key} there` |
| server/src/workbench/tasks/types.rs:152 | agent | `Upkeep with no change in behaviour…` | `Maintenance with no change in behaviour…` |
| server/src/workbench/tasks/types.rs:63 | agent | `Something works wrong: …` | `Something is broken: …` |
| server/src/workbench/workflow_cli.rs:65 | CLI | `This stage checks on its own. To move the run now: …` | `This stage completes automatically. To advance the run now: …` |
| server/src/workbench/workflows.rs:159, :162 | UI | `{}: runs at once must be at least 1` / `{}: a schedule needs a number of minutes` | `{}: max concurrent runs must be at least 1` / `{}: schedule interval (minutes) is required` |
| server/src/workbench/grids/search.rs:149; server/src/workbench/provider.rs:315, :317 | CLI / UI | `{} is not a folder` / `there is no folder at {asked}` | `{} is not a directory` / `directory not found: {asked}` |
| server/src/workbench/store/convert.rs:50, :68, :71, :80, :143 | log | `moving chats off the event log` / `chats not moved off the event log; keeping it` / `every chat checked as moved, dropping the event log` / `the event log is gone` | `migrating chats from event log` / `migration incomplete; keeping event table` / `all chats migrated; dropping event table` / `event table dropped` |
| server/src/workbench/transcript_pictures.rs:72, :80, :130, :192 | log | `agent records' pictures` / `pictures stripped from agent records` / `pictures not stripped from record` | `transcript images` / `images stripped from provider transcripts` / `failed to strip images from transcript` |
| server/src/workbench/limit_resume.rs:97 | log | `a planned resume could not be recorded` | `failed to save scheduled resume` |

**Recurring coined terms**
- "brand" → provider (Claude/Codex)
- "window" (as in what is in its window) → context window
- "owner" → user
- "hold" / "holding" / "held by" / "holds" → using (memory), or assigned to / claimed by (tasks)
- "wait" / "waits" / "waiting" (cells, messages) → blocked by / depends on; queued (message)
- "tick" / "ticks" → mark done / check off
- "give" / "say" (in errors) → provide / specify / "X is required"
- "is given twice" / "is used twice" / "is printed twice" / "is named twice" → duplicate
- "carries … takes at most" → has … maximum
- "is required and is X" / "is X" (in validation) → must be X
- "refused" → rejected / cannot
- "make" / "made" → create / created
- "cut short" → truncated
- "light" / "lights" (nodes) → highlight
- "picture(s)" → image(s)
- "records" (provider/agent records) → transcripts / session files
- "moved off the event log" / "the event log is gone" → migrated / dropped
- "leftover(s)" / "what the chat left running" (leftovers.rs, leftover_tree.rs) → orphaned processes
- "upkeep" (store/upkeep.rs, task type text) → maintenance / cleanup
- "saved for every project" / "every project" → global
- "applies here" → active / enabled
- "retired" → deprecated / no longer supported
- "left alone" → not modified
- "folder" (in agent/CLI text) → directory
- "prove" / "proved" (grid cells) → verify / verified. This is a domain term used throughout the grid CLI; worth a decision, not necessarily a fix.
- "worked out" → detected / determined

I read all 1,942 lines. I skipped internal strings (SQL, matcher patterns in kit_words.rs and metadata.rs, test-only assertion messages) and standard wording. I opened the source where the audience wasn't clear (signin.rs, provider_messages.rs, notice.rs, registry.rs, provider.rs, memory_limit.rs, library.rs). I edited no files.
