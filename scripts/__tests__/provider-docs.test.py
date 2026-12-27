#!/usr/bin/env python3
"""The documentation describes every provider, and how to add one.

What it must cover is read from the code: a folder in
`server/src/provider_cli/` is a provider, and `trait CliAdapter` is what a new
one has to answer. A provider or a method added later fails this until it is
documented.
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ADAPTERS = ROOT / "server/src/provider_cli"
ADAPTER_FILES = ["mod.rs", "terms.txt", "icon.svg"]
GUARD = "scripts/check-provider-names.py"

missing = []


def section(text, title):
    """The text under one `## title`, up to the next heading of its level."""
    found = re.search(rf"^## {re.escape(title)}\n(.*?)(?=^## |\Z)", text, re.M | re.S)
    return found.group(1) if found else None


def paragraph(text, start):
    """The list item or paragraph that begins with `start`."""
    found = re.search(rf"^{re.escape(start)}.*?(?=\n\n|\n- |\Z)", text, re.M | re.S)
    return found.group(0) if found else ""


guide_file = ROOT / "docs/providers.md"
guide = guide_file.read_text() if guide_file.exists() else ""
if not guide:
    missing.append("docs/providers.md does not exist")

providers = {}
for folder in sorted(ADAPTERS.iterdir()):
    if not folder.is_dir() or folder.name == "publishers":
        continue
    heading = re.search(rf"^## (.+) \(`{re.escape(folder.name)}`\)$", guide, re.M)
    if heading:
        providers[folder.name] = heading.group(1)
    else:
        missing.append(f"docs/providers.md has no section headed '## NAME (`{folder.name}`)'")

adding = section(guide, "Adding a provider")
if adding is None:
    missing.append("docs/providers.md has no section 'Adding a provider'")
else:
    trait = re.search(r"^pub trait CliAdapter\b.*?^}", (ADAPTERS / "mod.rs").read_text(), re.M | re.S)
    if not trait:
        sys.exit("trait CliAdapter was not found in server/src/provider_cli/mod.rs")
    for method in re.findall(r"^    fn (\w+)", trait.group(0), re.M):
        if f"`{method}`" not in adding:
            missing.append(f"'Adding a provider' does not explain `{method}`")
    for name in [*ADAPTER_FILES, GUARD]:
        if f"`{name}`" not in adding:
            missing.append(f"'Adding a provider' does not mention `{name}`")

readme = (ROOT / "README.md").read_text()
if "docs/providers.md" not in readme:
    missing.append("README.md does not link docs/providers.md")
for start in ["- **Chat with agents**", "- **Agents**"]:
    line = paragraph(readme, start)
    for name in providers.values():
        if name not in line:
            missing.append(f"README.md: '{start}' does not name {name}")

if missing:
    print("\n".join(missing))
    print(f"PROVIDER DOCS INCOMPLETE: {len(missing)} missing")
    sys.exit(1)
print(f"The documentation covers all {len(providers)} providers.")
