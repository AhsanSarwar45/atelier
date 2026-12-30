#!/usr/bin/env python3
"""Flag coined paraphrases of standard terms in file contents and file paths.

The terms and their standard replacements are in scripts/wording/coined.tsv
(regex, standard term, optional regex of standard uses to skip).
scripts/wording/allowed.tsv lists the few legacy names that must stay, such as
old database table names read once to migrate them.

Usage: scripts/check-wording.py [PATH...]   (default: the whole repository)
The last line printed is "WORDING <n> hits"; the exit code is 1 when n > 0.
"""
import pathlib, re, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
DEFAULT = ["src", "server/src", "server/tests", "server/assets", "tests", "machinery",
           "scripts", "android", "docs", "examples", "packaging", "reporting", "README.md",
           "RELEASE.md", ".atelier"]
SKIP = re.compile(r"^(docs/copy-audit\.md|scripts/wording/.*|scripts/check-wording\.py|README-ru\.md)$"
                  r"|\.(png|jpe?g|gif|webp|ico|lock|svg|woff2?|db|gz|zip|wasm)$")
NEVER = re.compile(r"picture-in-picture", re.I)


def table(name):
    rows = []
    for line in (ROOT / "scripts/wording" / name).read_text().splitlines():
        if line.strip() and not line.startswith("#"):
            rows.append((line.split("\t") + ["", ""])[:3])
    return rows


def main(paths):
    terms = [(re.compile(r, re.I), std, re.compile(ok, re.I) if ok else None)
             for r, std, ok in table("coined.tsv")]
    allowed = [(re.compile(p), re.compile(l, re.I)) for p, l, _ in table("allowed.tsv")]
    files = subprocess.run(["git", "ls-files", "--", *paths], cwd=ROOT, text=True,
                           capture_output=True, check=True).stdout.split()
    total = 0
    for path in (f for f in files if not SKIP.search(f)):
        try:
            lines = (ROOT / path).read_text(encoding="utf-8").splitlines()
        except (UnicodeDecodeError, FileNotFoundError, IsADirectoryError):
            continue
        for number, text in [(0, path)] + list(enumerate(lines, 1)):
            for term, std, ok in terms:
                if not term.search(text) or NEVER.search(text):
                    continue
                if ok and ok.search(text):
                    continue
                if any(p.search(path) and l.search(text) for p, l in allowed):
                    continue
                total += 1
                where = "(file name)" if number == 0 else text.strip()[:200]
                print(f"{path}:{number}: {where}   [use: {std}]")
    print(f"WORDING {total} hits")
    return 1 if total else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:] or DEFAULT))
