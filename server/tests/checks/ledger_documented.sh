#!/bin/sh
# Ledgers and watchers are documented where agents and owners read them:
# a design note, a skill that teaches every command, and the skill carried
# in the program.
fail=0
need() { [ -f "$1" ] && grep -q -- "$2" "$1" || { echo "docs FAILED: $1 does not mention: $2"; fail=1; }; }
for word in 'atelier tool ledger topic' 'atelier tool ledger attach' 'atelier tool ledger add' \
            'atelier tool ledger search' 'atelier tool ledger contest' 'atelier tool ledger finish' \
            'atelier tool ledger charter' 'atelier tool watcher add' 'atelier tool watcher list' \
            'unexplained' 'stale' 'despite'; do
  need machinery/skills/atelier-ledger/SKILL.md "$word"
done
for word in 'charter' 'scribe' 'redundancy' 'drift' 'intervalSeconds' 'toolCalls' 'preset'; do
  need docs/designs/ledgers-and-watchers.md "$word"
done
need server/src/workbench/library.rs 'atelier-ledger'
need machinery/skills/atelier-workers/SKILL.md 'ledger'
[ $fail = 0 ] && echo ok
exit $fail
