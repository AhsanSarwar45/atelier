#!/usr/bin/env bash
# The ACP adapter programs that ship with Atelier, one name on each line.
set -euo pipefail

sed -n 's/^ *"program": "\(.*\)",$/\1/p' "$(dirname "${BASH_SOURCE[0]}")"/*/adapter/pin.json
