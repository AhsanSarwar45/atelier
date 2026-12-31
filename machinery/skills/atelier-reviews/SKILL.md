---
name: atelier-reviews
description: Independent code reviews and verdicts.
---

# Independent review

1. Fix the base and head commits, acceptance criteria and test evidence.
2. `atelier account recommend --for external-review --json`. Pick a signed-in
   account with usage left, independent of the author. None:
   `atelier review available`.
3. `atelier review start --base BASE --head HEAD --provider PROVIDER --account ID --json`,
   then `atelier review result ID --wait SECONDS`.
4. Check the reviewed revisions, identity and verdict. Judge findings against the
   diff. A timeout, error or malformed result is never a pass.
