# Control Atelier from an agent chat

Run these commands inside the chat that owns the work. Use the identifiers returned by Atelier. A display name can refer to more than one account.

## Find the right command

- Browse areas and their skills with `atelier commands --groups`.
- Search by intent with `atelier app find "change worker account"`.
- Run `atelier worker --help` for one group and `atelier worker switch --help` for flags.
- Read the named skill for workflows. Pass the listed resource name, such as
  `references/account.md`, to `atelier_skill_read` for syntax and examples.
  Atelier generates these pages from the command registry when it pins the library.

Use `atelier status --json` for the current chat. Request `atelier context --json`
for the broader project state or `atelier permissions show self --json` for access.
Reserve `atelier commands --json` and `atelier capabilities --json` for full inventories.

Use `atelier app controls --json` for portable provider templates and add `--resolved`
for the registered providers and their choices. Read the selected action's inputs, permissions, availability and verification command. Use the companion read command after each change. JSON commands return a nonzero exit code on failure. Inspect the error code, recovery command and any eligible alternatives before retrying. Keep credentials out of prompts, command arguments, logs and saved presets.

## Choose a provider and account

```sh
atelier provider list --json
atelier account list --json
atelier account refresh --json
atelier account available --json
atelier account recommend --for external-review --json
```

Choose a signed-in account with enough usage left for the job. Check that it offers the model, tools and role you need. Use automatic selection for routine work. Use preferred selection when a different compatible account is acceptable. Strict selection preserves the requested identity and reports the problem and reset time. Do not infer availability from a saved profile or treat missing usage as unlimited. Use a personal sign-in only when no eligible account can do the job.

## Start a chat or delegate work

```sh
atelier chat create --title "Investigate the build" --text "Reproduce the failure" --selection auto --json
atelier chat show CHAT --json
atelier chat set CHAT --effort high --json
atelier worker enable --json
atelier worker defaults set --model MODEL --json
atelier worker start --title "Verify" --text "Run the focused checks" --json
atelier worker switch WORKER --provider PROVIDER --account ACCOUNT --apply after-turn --json
atelier worker settings WORKER --json
atelier worker wait WORKER --timeout 60 --json
atelier worker close WORKER --json
```

Use the returned ID in place of CHAT or WORKER. During a turn, use `--apply after-turn` to queue a switch. An explicit interrupt can end work in progress. Stop cancels current work. Close releases the session process. Resume reopens a closed conversation. Before changing a shared session, inspect its active work and revision. On a conflict, re-read the latest value and retry only the intended fields.

## Get a review

```sh
atelier review available --json
atelier review start --base HEAD^ --head HEAD --json
atelier review status ID --json
atelier review result ID --json
```

Use a reviewer independent of the author. Verify both revisions, the selected identity and the final verdict. A timeout, invalid response or provider failure leaves the review incomplete. Resolve findings before reporting a clean review.

## Change settings and permissions

```sh
atelier settings search 'automatic approval' --json
atelier settings describe new-chat.model --json
atelier settings get tasks.enabled --project PROJECT --json
atelier settings set tasks.enabled true --project PROJECT --dry-run --json
atelier settings reset tasks.enabled --project PROJECT --json
atelier history --json
atelier undo CHANGE_ID --json
atelier preset save --json < preset.json
atelier permissions set --chat WORKER --deny file.write,permissions.manage --json
```

Read the scope, source and activation time before editing. A reset removes the override. An undo can fail if a newer edit would be lost. A preset is a JSON object with an ID and the desired role settings. New chats, forks and workers inherit the caller’s restrictions. The parent can restrict workers further. An agent cannot approve its own escalation or complete personal authentication on behalf of the user.

## Change project settings

```sh
atelier project show --json
atelier project set --json <<'JSON'
{"manifest":{"project":{"summary":"Orchard inventory"},"tasks":{"test_command":"npm test"}}}
JSON
atelier project show --json
```

Use the `settings` object from `project show --json` as the input shape. Omitted fields stay unchanged. Lists replace the whole list. Use `null` to clear an optional value. To edit another project, use `atelier project set ID --input FILE` and verify with `atelier project show ID --json`. Workers are limited to their own project.

All worktrees share one settings folder in Atelier’s data directory. Atelier imports existing settings from the main checkout’s `.atelier` folder once. Use the CLI for later changes.

## Observe and recover

```sh
atelier events cursor --json
atelier events watch --after CURSOR --type worker.completed --timeout 60 --json
atelier doctor --chat CHAT --json
atelier doctor --chat CHAT --fix --json
atelier chat messages CHAT --include-queued --json
atelier device list --json
atelier device pending DEVICE --json
atelier device acknowledgements DEVICE --json
```

Use `atelier doctor --workflow RUN --json` to inspect a blocked workflow. Add `--fix` to retry in its original worktree. When the failed command and its error identify a missing file in the project root, recovery can copy the newly supplied input into the worktree without overwriting an existing file.

Keep the last event cursor when reconnecting. Check for a queued prompt before retrying a send. An offline device can accept a queued operation. Confirm delivery by its acknowledgement. A pending request does not prove that the browser applied it.

## Maintain command coverage

Run `node scripts/atelier-commands.mjs` and `node scripts/app-controls.mjs` after building the server. Then run `python3 scripts/check-cli-coverage.py` to compare the generated inventory and live command registry. New operations also need a behavior test that checks the result against the project, session or device.
