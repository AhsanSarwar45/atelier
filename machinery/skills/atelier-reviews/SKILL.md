---
name: atelier-reviews
description: Independent code reviews and verdicts.
---

# Independent review

1. Identify the base and head commits, acceptance criteria and test evidence.
2. Run `atelier account recommend --for external-review --json`.
   Pick a signed-in account with remaining usage and a review agent independent
   of the author. Check `atelier review available` if none qualify.
3. Run `atelier review start --base BASE --head HEAD --provider PROVIDER --account ID --json`.
   Save the run ID. Use `atelier review status ID` and `atelier review result ID --wait SECONDS`.
4. Check the reviewed revisions, identity and verdict. Evaluate findings against
   the diff. Timeouts, errors and malformed results never count as a pass.
