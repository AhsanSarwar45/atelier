#!/usr/bin/env bash
# Provider CLI updates are provider-agnostic: the core, the routes and the
# screens name no provider, and everything one provider needs (its CLI, how it
# prints its version, where its releases are listed, how it updates) lives in
# that provider's adapter. The same holds for reading a CLI's build, its model
# lists and the saved defaults: where a default is kept, and how a provider
# spells one, is the adapter's to know.
set -uo pipefail
cd "$(dirname "$0")/.."

core=(
  server/src/provider_cli/mod.rs
  server/src/provider_cli/releases.rs
  server/src/routes/provider_updates.rs
  src/lib/provider-updates.ts
  src/components/provider-update-banner.tsx
  src/workbench/provider-updates.tsx
)
adapters=(server/src/provider_cli/*/mod.rs)

for f in "${core[@]}" "${adapters[@]}"; do
  [ -f "$f" ] || { echo "MISSING $f"; exit 1; }
done
if grep -nEi 'claude|codex|anthropic|openai' "${core[@]}"; then
  echo "PROVIDER NAMED IN CORE"; exit 1
fi
for f in server/src/workbench/provider_build.rs server/src/workbench/provider_models.rs server/src/workbench/provider_defaults.rs; do
  [ -f "$f" ] || continue
  # The tests at the end of a file may name the provider they test.
  if sed '/^#\[cfg(test)\]/,$d' "$f" | grep -nEi 'claude|codex|anthropic|openai'; then
    echo "PROVIDER NAMED IN $f"; exit 1
  fi
done
for f in "${adapters[@]}"; do
  grep -q 'impl CliAdapter for' "$f" || { echo "NO ADAPTER IMPL in $f"; exit 1; }
done
# The banner and the settings rows are built from the app's own pieces.
grep -q "from '@/components/ui/notice'\|from \"@/components/ui/notice\"" src/components/provider-update-banner.tsx || { echo "BANNER NOT A Notice"; exit 1; }
grep -q "ui/panel" src/components/provider-update-banner.tsx || { echo "BANNER NOT A Panel"; exit 1; }
for f in src/components/provider-update-banner.tsx src/workbench/provider-updates.tsx; do
  grep -q "ui/button" "$f" || { echo "NO Button in $f"; exit 1; }
  grep -q "ui/progress" "$f" || { echo "NO Progress in $f"; exit 1; }
done
echo "provider updates are provider-agnostic"
