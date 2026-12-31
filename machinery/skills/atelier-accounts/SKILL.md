---
name: atelier-accounts
description: Providers, models, usage and account selection.
---

# Choose an account

1. Check `atelier account available --json`. For a specific model or tool use
   `atelier account recommend --model MODEL --tool TOOL --json`.
2. For an independent review, use
   `atelier account recommend --for external-review --json`.
3. Use the returned provider and account IDs. Check the reason and rejected
   alternatives. A saved profile alone does not establish that it is signed in.

## Selection

- `auto` selects an eligible account.
- `preferred` permits a compatible alternative. Check the actual model and account.
- `strict` requires the requested identity. Report why it is unavailable.

When usage runs out or sign-in expires, refresh with `atelier account refresh`.
Use an eligible alternative within the requested scope. Check reset times with
`atelier account usage ID --provider PROVIDER`. Unknown usage is not unlimited.
Keep paid usage within the authorized budget. Never put credentials in commands
or reports. For a personal sign-in use the account control.
