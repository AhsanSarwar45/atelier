#!/usr/bin/env bash
# Gzips a built frontend the way server/build.rs does, for a server that is
# compiled with ATELIER_SCREENS set to the packed folder.
#
#   scripts/pack-screens.sh out packed
set -euo pipefail
source=${1:?the built frontend}
target=${2:?where the packed screens go}
formats="$(dirname "$0")/../server/compressed-formats.txt"
[ -f "$source/index.html" ] || { echo "There is no built frontend at $source." >&2; exit 1; }
[ ! -e "$target" ] || { echo "$target already exists." >&2; exit 1; }
cp -R "$source" "$target"
find "$target" -type f -print0 | while IFS= read -r -d '' file; do
  if grep -qxF -- "${file##*.}" "$formats"; then continue; fi
  gzip -9nc "$file" > "$file.gz"
  if [ "$(stat -c %s "$file.gz")" -lt "$(stat -c %s "$file")" ]; then
    rm "$file"
  else
    rm "$file.gz"
  fi
done
