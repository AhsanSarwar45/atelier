#!/bin/sh
# The atelier command list is kept once: the chat labels and the label audit
# read the generated list instead of keeping their own copy.
fail=0
uses() { grep -q "atelier-commands.generated" "$1" || { echo "one-list FAILED: $1 does not read atelier-commands.generated"; fail=1; }; }
never() { ! grep -nE -- "$2" "$1" >/dev/null || { echo "one-list FAILED: $1 still has $3"; fail=1; }; }
uses src/workbench/tool-call-summary.ts
uses src/workbench/command-label-audit.ts
never src/workbench/tool-call-summary.ts "tool === 'checks'" "a label for the missing tool checks"
never src/workbench/command-label-audit.ts "project/mode|'mode'" "the missing project mode"
never src/workbench/command-label-audit.ts "tool/checks|=== 'checks'\) return family" "the missing tool checks"
[ $fail = 0 ] && echo ok
exit $fail
