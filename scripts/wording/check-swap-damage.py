#!/usr/bin/env python3
"""Find sentences broken by mechanical word swaps.

The coined-phrase pass in commit 170402a6 replaced ordinary English ("is
gone", "let go", "ceiling", "turns on", "take back", "refills") by search and
replace. Where the phrase meant something else, the result was ungrammatical
or wrong: "in soon", "the pane has release", "took enables one thread",
"`ours` or `their`". Each pattern below is one of those broken forms. It must
never come back.

Prints `SWAP DAMAGE n hits` and exits 1 when n > 0.
"""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
SCOPES = ["src", "server/src", "server/tests", "docs", "scripts", "machinery", "tests/e2e", "RELEASE.md"]
SUFFIXES = {".ts", ".tsx", ".rs", ".md", ".py", ".sh", ".mjs", ".json", ".txt"}
SKIP = {pathlib.Path(__file__).resolve(), ROOT / "docs/copy-audit.md"}

BROKEN = [
    # "let go" swapped for "release" without the tense or the object.
    r"\b(has|have|had|be|being|was|were|not|nothing|needs|until|ones|pane|viewer|chat|conversation) release\b",
    r"\bRelease of it\b",
    # "turns on" (depends on) and "turn ... off" (noun turn) swapped for enable/disable.
    r"took enables|cut a disable|next enable\b|answer enables|case enables|eight enables|enable purpose|enable screen",
    r"message input enables|go on enabling|offered enables",
    # git's own word is "theirs".
    r"`ours` or `their`|chips at the far end set their$",
    # "a floor, never a ceiling".
    r"floor, never a limit",
    r"usage usage limit",
    # "is gone" swapped for "has been removed" where nothing was removed.
    r"while it had been removed|reading had been removed|answer had been removed",
    r"how much of (it|the five-hour window) has been removed|usage limit has been removed",
    r"process(es)? (has|have) been removed",
    # "answered" swapped for "responded" without the "to".
    r"\bresponded (it|Close|Stop)\b|did not respond (the|/api)|did not respond Close|card the app responded\b(?! to)",
    # "any moment" swapped for "soon": the screen read "in soon".
    r"return 'soon'|toBe\('soon'\)",
    r"Available when needed",
    # "pick ... out of" swapped for "extract ... from" where nothing is extracted.
    r"way to extract one from|would extract an entry from",
    # "There is no extra usage behind it" swapped for a different claim.
    r"Extra usage isn't enabled",
    # "take back" swapped for "undo" where it meant reclaim or cancel.
    r"router can undo|undo it out|To undo it: atelier tool worker|orchestrator's to undo",
    # "allowance" meant an allowlist, a budget or a tolerance, not a usage limit.
    r"usage limit is the machine's own name|whole-suffix usage limit|spend the whole usage limit|rounding is the whole usage limit",
    # "refills" is the token-bucket term.
    r"budget resets at its rate|budget resets by",
    r"comes back when they release",
]
PATTERN = re.compile("|".join(f"(?:{p})" for p in BROKEN))

hits = 0
for scope in SCOPES:
    base = ROOT / scope
    files = [base] if base.is_file() else base.rglob("*")
    for path in files:
        if path.suffix not in SUFFIXES or path.resolve() in SKIP or "node_modules" in path.parts:
            continue
        try:
            lines = path.read_text(encoding="utf-8").splitlines()
        except (UnicodeDecodeError, OSError):
            continue
        for number, line in enumerate(lines, 1):
            if PATTERN.search(line):
                hits += 1
                print(f"{path.relative_to(ROOT)}:{number}: {line.strip()[:160]}")

print(f"SWAP DAMAGE {hits} hits")
sys.exit(1 if hits else 0)
