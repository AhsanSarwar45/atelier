#!/usr/bin/env bash
# Runs one test of the speech program with the real models: scripts/speech-test.sh NAME
#
# The models (about 860 MB) and the official sample recordings are downloaded once
# into ATELIER_SPEECH_MODELS, with their checksums, by scripts/speech-models.py.
set -euo pipefail
cd "$(dirname "$0")/.."
[ -f speech/Cargo.toml ] || { echo "The speech program is not built yet"; exit 1; }
export ATELIER_SPEECH_MODELS="${ATELIER_SPEECH_MODELS:-$HOME/.cache/atelier-speech-models}"
python3 -I scripts/speech-models.py "$ATELIER_SPEECH_MODELS" --samples
exec cargo test --release --manifest-path speech/Cargo.toml --test samples -- --exact "$1" --nocapture --test-threads 1
