# Release Process

How to cut a release of **Atelier** and where the built binaries are
published. Most of the pipeline is automated by GitHub Actions; the manual parts
are called out explicitly.

## Overview

Atelier ships as a single self-contained binary per platform — the frontend is
embedded into the Rust binary via `rust-embed`. One tag push fans out to every
distribution channel.

| Channel | Where copies live | Updated by | One-time setup |
|---------|-------------------|-----------|----------------|
| GitHub Releases | `AhsanSarwar45/atelier` → Releases | `release.yml` (automatic) | — |
| Nix (macOS/Linux/WSL) | `flake.nix` (this repo) | `ci.yml` refreshes deps hash; version is manual | — |
| Homebrew (macOS/Linux) | `Formula/atelier.rb` in `AhsanSarwar45/homebrew-atelier` | `release.yml` (automatic) | tap repo + `HOMEBREW_TAP_TOKEN` |

## Publishing the source

```bash
git push
```

The trunk of this checkout **is** the line online: it is called `main` here and
`main` on `origin`, and `git push` with no arguments sends one to the other.
Nothing is copied, nothing is rewritten, no push is ever forced.

It was not always so. This checkout's branch was called `ours` and was sent to
`main` by a `remote.origin.push` refspec, which meant the branch it followed
(`origin/ours`) was never the branch it was pushed to. Every tool that counts
against the upstream — the Git panel, `git status` itself — then reported work
as unpushed for as long as the branch existed (bw-xp12). The branch is `main`
now, both names agree, and the refspec has been removed.

Every saved change here carries the address it was written under, and GitHub
shows that address to anybody who opens the page. This used to go through a
script that copied the history aside and swapped that address before every
upload. The user has since said their work address is fine to show and set this
project to save new changes under their personal one, so the copy bought nothing
and cost a full rewrite of nine hundred saved changes on every release
(bw-8um.3.29).

Old release tags are deliberately left behind: twenty-five came in with the fork,
and each one arriving would start a release build. A tag goes online only when it
is named, which is what step 2 below does.

## Cutting a release

### 1. Bump the version

The version lives in five files that are **not** auto-synced. Update all of
them to the new version (e.g. `0.12.0`):

- `package.json` → `"version"`
- `package-lock.json` → both `"version"` lines (the top one and the `""` package)
- `server/Cargo.toml` → `version`
- `server/Cargo.lock` → `version` in the `[[package]] name = "atelier"` block
- `flake.nix` → **both** `version = "…"` lines (the frontend package and the default package)

> `Cargo.lock` is easy to miss and easy to get wrong. The Nix build reads it
> (`cargoLock.lockFile = ./server/Cargo.lock`), so a stale version there breaks
> `nix build` even though `cargo` itself would silently repair it. Do **not**
> blind-replace the old version string in that file — unrelated dependencies can
> sit at the same version number (at 0.11.2 the crate `zerovec-derive` did).
> Anchor on the `name = "atelier"` line.

The Homebrew formula is rendered automatically from the git tag — do **not**
hand-edit it.

Commit the bump to the trunk, then put it online (`git push`).

> Pushing triggers `ci.yml`. If the Nix dependency hash has drifted, that run
> **fails and prints the value it should be** — it does not commit anything. Put
> the printed value in `flake.nix`, push again, then tag. It has to work that way
> round: a commit made by the run would exist only on the remote, in no local checkout,
> and the next push could not go forward without overwriting it.

### 2. Tag and push

```bash
git tag v0.12.0
git push
git push origin v0.12.0
```

The commit has to be online before the tag names it, or the release run has
nothing to build.

Or run the **Release** workflow manually: *Actions → Release → Run workflow*,
entering the version (e.g. `v0.12.0`) — the commit still has to be online first.

### 3. What runs automatically

`.github/workflows/release.yml`:

1. **screens** job: the signed Android app (`public/atelier.apk`), then
   `npm ci` → `npm run build` (static export → `out/`) → packed for the server.
2. **build** job, at the same time: the speech program → the server's library →
   waits for the screens → the program that carries them → the ACP adapters →
   `atelier-linux-x64.tar.gz`.
3. **release** job:
   - generates `SHA256SUMS.txt`,
   - creates the GitHub Release (speech program, checksums, then the archive,
     with auto-generated notes),
   - renders the Homebrew formula from `packaging/homebrew/atelier.rb.tmpl` and
     pushes it to the tap repo (skipped if `HOMEBREW_TAP_TOKEN` is unset).

To time or test a release without publishing it, run the workflow manually and
turn **Publish it** off:

```bash
gh workflow run release.yml --ref BRANCH -f version=v0.0.0-test -f publish=false
```

A tag's run can restore only the caches saved on `main`.
`.github/workflows/release-cache.yml` saves them there: the server's compiled
dependencies, and the Android app, speech program and adapters, which are built
again only when their sources change. It runs when one of those changes and once
a day. A release without them still works, but takes longer.

Homebrew is the only package manager this project publishes to. Only
Linux x64 is built.

Separately, `.github/workflows/ci.yml` runs on every push to `main` and checks
that the Nix package builds and starts. A release needs no Nix hash update: the
flake uses the hashes in `package-lock.json`. The run holds read-only rights and
cannot write to the published line.

### 4. After the release

- Confirm the GitHub Release has `atelier-linux-x64.tar.gz`, the speech program
  and `SHA256SUMS.txt`.
- Homebrew: `brew update && brew upgrade atelier`.

A copy the computer starts at login takes the new build over by itself, within
about fifteen seconds of the upgrade and with nothing to type: it watches the
program it was registered against, stands down when a different one is
installed there, and the computer starts the replacement. Coming from anything
before 0.13.1 that happens once the registration has been rewritten — the older
one only brings the program back when it *fails*, so a copy that stood down on
purpose under it would never return. The new build knows that and refuses to
stand down until `atelier service install` has been run once from the copy the
computer should be starting.

## Required repository secrets

Set under *AhsanSarwar45/atelier → Settings → Secrets and variables → Actions*:

| Secret | Purpose | How to create |
|--------|---------|---------------|
| `GITHUB_TOKEN` | built-in; release + Nix commits | automatic |
| `HOMEBREW_TAP_TOKEN` | push the formula to `AhsanSarwar45/homebrew-atelier` | fine-grained PAT, that repo only, **Contents: read/write** |
| `ANDROID_KEYSTORE_BASE64` | signs the Android app | `base64 --wrap=0 ~/.config/atelier-android/release.p12` |
| `ANDROID_KEYSTORE_PASSWORD` | opens that key | `~/.config/atelier-android/password` |

The Homebrew step no-ops cleanly when its token is absent. The Android step
fails: Android refuses an update signed with another key, so a release never
makes one up. Keep a copy of `~/.config/atelier-android`; GitHub does not give
a secret back.

## One-time setup (done)

This is a fork, so everything it publishes to had to be made fresh. It all
lives under the personal account `AhsanSarwar45`, never a work one — the
addresses below are the only ones this project publishes to, and
`scripts/one-name.py` fails the build if a different account appears anywhere.
All of it was done before 0.13.0:

- Create `AhsanSarwar45/atelier` on GitHub and add it as the `origin` remote.
- Create the tap repo `AhsanSarwar45/homebrew-atelier`. It can be empty; the release
  run writes `Formula/atelier.rb` into it.
- Add the `HOMEBREW_TAP_TOKEN` secret to `AhsanSarwar45/atelier`.
- The login that pushes needs the `workflow` right, or GitHub refuses any push
  that carries `.github/workflows/release.yml` — which every push of this
  history does: `gh auth refresh -s workflow`.

Until the tap token is set the Homebrew step no-ops, so a tag still publishes
binaries and checksums — just no formula.

## Known gaps

- **No test/lint CI on push or PR.** Nothing runs `vitest`, `cargo test`,
  `clippy`, `tsc`, or `eslint` automatically, so a regression can merge — or ship
  in a release — undetected. Until that is added, run `npm run lint`,
  `npm run typecheck`, `npm run test`, and (in `server/`) `cargo test --lib`
  locally before tagging.
- **Version duplication.** The version is repeated in `package.json`,
  `package-lock.json`, `server/Cargo.toml`, `server/Cargo.lock`, and `flake.nix`
  (twice). All but `Cargo.lock` are kept in sync by a check
  (`server/tests/it/one_version_for_the_whole_product.rs`), which goes red if any
  of them drifts. `Cargo.lock` is left out on purpose: cargo rewrites that
  number to match `Cargo.toml` before any test can read the file, so an
  assertion on it could never go red.
