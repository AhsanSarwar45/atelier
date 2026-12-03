#!/usr/bin/env bash
# The watcher and topic docs describe the finished design
# (docs/designs/watchers-and-topics.md §12 step 9): the topic picker,
# one-shot runs with no side chat, "needs review", the daily budget, and
# dismissing a note with a reason. Prints the first missing or stale phrase.
set -u
cd "$(dirname "$0")/../.."
status=0
need() { # FILE PHRASE
  grep -qiF -- "$2" "$1" || { echo "MISSING in $1: $2"; status=1; }
}
gone() { # FILE PHRASE
  ! grep -qiF -- "$2" "$1" || { echo "STALE in $1: $2"; status=1; }
}
for file in docs/designs/ledgers-and-watchers.md machinery/skills/atelier-ledger/SKILL.md; do
  need "$file" "topic picker"
  need "$file" "needs review"
  need "$file" "budget"
  need "$file" "watcher dismiss"
  need "$file" "scribe"
  need "$file" "guard"
  gone "$file" "side chat"
  gone "$file" "--events"
done
need machinery/skills/atelier/SKILL.md "topic"
[ "$status" = 0 ] && echo "docs describe the watcher and topic design"
exit "$status"
