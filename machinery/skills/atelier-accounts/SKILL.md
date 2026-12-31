---
name: atelier-accounts
description: Providers, models, usage and account selection.
---

# Accounts

- List: `atelier account available --json`. Choose:
  `atelier account recommend --model MODEL --tool TOOL --json`, for a review
  `atelier account recommend --for external-review --json`.
- Use the returned provider and account IDs. Check the reason. A saved profile
  may still be signed out.
- `--selection`: `auto` any eligible account; `preferred` allows an alternative,
  so check the actual one; `strict` only this one, so report why it is
  unavailable.
- No usage or sign-in expired: `atelier account refresh`, then an eligible
  alternative. Reset times: `atelier account usage ID --provider PROVIDER`.
  Unknown usage is not unlimited.
- Stay within the authorized budget. No credentials in commands or reports.
