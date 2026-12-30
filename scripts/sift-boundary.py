#!/usr/bin/env python3
"""Sift stays removable: outside its own folders the sources use it in six places.

    scripts/sift-boundary.py [ROOT]

Prints each other use as FILE:LINE and fails, or states the six.
"""
import pathlib
import re
import sys

ROOT = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else pathlib.Path(__file__).parent.parent).resolve()
OWN = ("server/src/sift/", "src/sift/", "src/app/sift/")
SOURCES = {"server/src": (".rs",), "src": (".ts", ".tsx", ".css"), "public": (".js", ".json", ".html")}
USE = re.compile(r"""\b(?:crate|atelier)::sift\b|/api/(?:settings/)?sift\b|@/sift\b|@/app/sift\b|["'`(]/sift\b""")
# What may use Sift: the file, and what the line does.
ALLOWED = {
    "the routes": ("server/src/app.rs", r"crate::sift::routes\("),
    "the start with Atelier": ("server/src/app.rs", r"crate::sift::Switch::new\("),
    "the command": ("server/src/rules.rs", r"crate::sift::cli::"),
    "the settings section": ("src/app/settings/page.tsx", r"@/sift/"),
    "the menu entry": ("src/components/shell.tsx", r"""@/sift/"""),
    "the window over every page": ("src/app/layout.tsx", r"@/sift/"),
}


def uses():
    for folder, endings in SOURCES.items():
        for file in sorted((ROOT / folder).rglob("*")):
            name = file.relative_to(ROOT).as_posix()
            if file.suffix not in endings or name.startswith(OWN) or "/__tests__/" in name or ".test." in name:
                continue
            for number, line in enumerate(file.read_text(encoding="utf8", errors="replace").splitlines(), 1):
                if USE.search(line):
                    yield name, number, line.strip()


def main():
    found, others = [], []
    for name, number, line in uses():
        place = next((place for place, (file, text) in ALLOWED.items() if file == name and re.search(text, line)), None)
        if place and place not in found:
            found.append(place)
        else:
            others.append(f"{name}:{number}: {line}")
    for other in others:
        print(other)
    missing = [place for place in ALLOWED if place not in found]
    if missing:
        print("not found:", ", ".join(missing))
    if others or missing:
        sys.exit(1)
    print(f"{len(found)} allowed uses: {', '.join(found)}")


main()
