#!/bin/sh
# The docs and the CLI help match what a task payload takes: no reason for each
# type, every error in one refusal, and the grid rules in the atelier-grids
# skill. Prints each difference and exits 1, or prints ok.
cd "$(dirname "$0")/../.." || exit 2
fail=0
has() { tr -s ' \n' ' ' < "$1" | grep -qF -- "$2" || { echo "DOCS OUT OF DATE: $1 does not mention: $2"; fail=1; }; }
lacks() { ! tr -s ' \n' ' ' < "$1" | grep -qF -- "$2" || { echo "DOCS OUT OF DATE: $1 still says: $2"; fail=1; }; }
lacks docs/tasks.md 'gives `decisions`'
lacks docs/tasks.md 'why, decisions, plan'
lacks server/src/workbench/tasks/cli.rs 'why, decisions, plan'
lacks server/src/workbench/tasks/cli.rs 'gives `decisions`'
lacks server/src/workbench/tasks/cli.rs 'create["decisions"]'
lacks machinery/skills/tasks/SKILL.md 'decisions'
has docs/tasks.md 'every error in the payload'
has machinery/skills/tasks/SKILL.md 'every error in the payload'
has docs/grids.md 'machinery/skills/atelier-grids/SKILL.md'
lacks docs/grids.md 'gets a short **Grids** section'
[ "$fail" = 0 ] && echo ok
exit $fail
