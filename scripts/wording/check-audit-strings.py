#!/usr/bin/env python3
"""Fail while any exact phrase listed in scripts/wording/audit-strings.txt
(taken from docs/copy-audit.md) still appears in the app's source.

Usage: scripts/wording/check-audit-strings.py [PATH...]  (default: src server/src)
The last line printed is "AUDIT <n> phrases remain"; exit 1 when n > 0.
"""
import pathlib, subprocess, sys
ROOT = pathlib.Path(__file__).resolve().parents[2]
paths = sys.argv[1:] or ["src", "server/src"]
phrases = [l for l in (ROOT / "scripts/wording/audit-strings.txt").read_text().splitlines()
           if l and not l.startswith("#")]
files = subprocess.run(["git", "ls-files", "--", *paths], cwd=ROOT, text=True,
                       capture_output=True, check=True).stdout.split()
remaining = 0
for phrase in phrases:
    where = [f for f in files if phrase in (ROOT / f).read_text(errors="ignore")]
    if where:
        remaining += 1
        print(f"{phrase!r} in {', '.join(where[:3])}")
print(f"AUDIT {remaining} phrases remain")
sys.exit(1 if remaining else 0)
