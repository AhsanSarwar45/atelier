#!/usr/bin/env bash
# Prove the installed Rust runtime and its provider transports on a machine
# with Node, npm, Python and python3 absent. Provider programs are deterministic
# Rust test fixtures; the production Atelier binary, routes, database actor and
# process supervisors are the same ones shipped to users. Which fixture stands in
# for a provider is in scripts/providers/<id>/fresh-machine.json: the variable
# that names its program, the test that plays it, and what that test says.
set -uo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.." || exit 1
REPO="$PWD"
BASE="${IMAGE:-fedora:43}"
TARGET="${CARGO_TARGET_DIR:-$REPO/server/target}"
failures=0
pass() { printf '  \033[32m✓\033[0m %s\n' "$*"; }
fail() { printf '  \033[31m✗\033[0m %s\n' "$*"; failures=$((failures + 1)); }
say() { printf '\n%s\n' "$*"; }

PROVIDERS=() # each provider with a fixture
field() { # provider, name of the field
  python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))[sys.argv[2]])' "$REPO/scripts/providers/$1/fresh-machine.json" "$2"
}
for file in "$REPO"/scripts/providers/*/fresh-machine.json; do
  PROVIDERS+=("$(basename "$(dirname "$file")")")
done

say "Fresh machine prerequisites"
command -v docker >/dev/null 2>&1 || { fail "docker is not installed"; exit 1; }
docker info >/dev/null 2>&1 || { fail "docker daemon does not answer"; exit 1; }
pass "docker answers"

BINARY="${ATELIER_BINARY:-$TARGET/release/atelier}"
if [ ! -x "$BINARY" ]; then
  fail "no release binary at $BINARY"
  exit 1
fi
pass "release binary: $BINARY"

# The transport fixtures live in the Rust test executable. Find the executable
# by behavior rather than its Cargo hash, which changes on every dependency set.
FIXTURE="${ATELIER_PROVIDER_FIXTURE:-}"
if [ -z "$FIXTURE" ]; then
  for candidate in $(ls -t "$TARGET"/debug/deps/atelier-* 2>/dev/null); do
    [ -x "$candidate" ] || continue
    tests="$("$candidate" --list 2>/dev/null)" || continue
    holds=1
    for provider in "${PROVIDERS[@]}"; do
      grep -qF "$(field "$provider" test): test" <<<"$tests" || { holds=0; break; }
    done
    if [ "$holds" = 1 ]; then
      FIXTURE="$candidate"
      break
    fi
  done
fi
if [ -z "$FIXTURE" ] || [ ! -x "$FIXTURE" ]; then
  fail "no Rust provider fixture; run cargo test --manifest-path server/Cargo.toml --no-run"
  exit 1
fi
pass "Rust provider fixture: $(basename "$FIXTURE")"


say "Fresh images with no language runtime"
EMPTY_IMAGE="atelier-fresh-empty"
IMAGE_NAME="atelier-fresh-native"
if ! docker image inspect "$EMPTY_IMAGE" >/dev/null 2>&1; then
  if printf 'FROM %s\nRUN rpm -e --nodeps python3 python-unversioned-command 2>/dev/null || true\nRUN dnf clean all\n' "$BASE" |
      docker build -q -t "$EMPTY_IMAGE" - >/dev/null 2>&1; then
    pass "built $EMPTY_IMAGE"
  else
    fail "could not build $EMPTY_IMAGE"; exit 1
  fi
fi
if ! docker image inspect "$IMAGE_NAME" >/dev/null 2>&1; then
  if printf 'FROM %s\nRUN dnf -y install git-core && dnf clean all\n' "$EMPTY_IMAGE" |
      docker build -q -t "$IMAGE_NAME" - >/dev/null 2>&1; then
    pass "built $IMAGE_NAME"
  else
    fail "could not build $IMAGE_NAME"; exit 1
  fi
fi

RUN="$(mktemp -d "${TMPDIR:-/tmp}/atelier-fresh.XXXXXX")" || exit 1
mkdir -p "$RUN/home" "$RUN/data" "$RUN/project" "$RUN/providers"
HOMES=()    # -e NAME=/fresh/<id>: an account folder of the run's own for each provider
PROGRAMS=() # -e NAME=/fixtures/<id>: the fixture that plays the provider's program
homes="$("$REPO/scripts/providers/homes.py" json "$RUN")" || exit 1
while read -r name folder; do
  HOMES+=(-e "$name=/fresh/$folder")
done < <(python3 -I -c 'import json, os, sys
for name, path in json.loads(sys.argv[1]).items():
    if path.startswith(sys.argv[2] + "/"): print(name, os.path.relpath(path, sys.argv[2]))' "$homes" "$RUN")
for provider in "${PROVIDERS[@]}"; do
  printf '#!/bin/sh\nexport %s=1\nexec /opt/atelier-tests --exact %s --nocapture\n' \
    "$(field "$provider" fake)" "$(field "$provider" test)" > "$RUN/providers/$provider"
  chmod +x "$RUN/providers/$provider"
  PROGRAMS+=(-e "$(field "$provider" program)=/fixtures/$provider")
done
chmod -R a+rwX "$RUN"

CONTAINER=""
cleanup() {
  [ -n "$CONTAINER" ] && docker rm -f "$CONTAINER" >/dev/null 2>&1 || true
  rm -rf "$RUN"
}
trap cleanup EXIT

matrix_case() { # label, image, providers-present, expected-found words
  local label="$1" image="$2" with_providers="$3" expected="$4"
  local case_dir="$RUN/matrix-${label//+/-}" args=() url port answer found tool
  mkdir -p "$case_dir/home" "$case_dir/data"
  chmod 777 "$case_dir/home" "$case_dir/data"
  args=(-d --user "$(id -u):$(id -g)" -p 127.0.0.1::3008 -e ATELIER_HOST=0.0.0.0 -e ATELIER_PORT=3008
    -e HOME=/case/home -e ATELIER_DATA_DIR=/case/data -e PATH=/usr/local/bin:/usr/bin:/bin
    -v "$BINARY":/opt/atelier:ro -v "$case_dir":/case)
  if [ "$with_providers" = yes ]; then
    args+=("${PROGRAMS[@]}"
      -v "$FIXTURE":/opt/atelier-tests:ro -v "$RUN/providers":/fixtures:ro)
  fi
  CONTAINER="$(docker run "${args[@]}" "$image" /opt/atelier)" || { fail "$label did not start"; return; }
  port="$(docker port "$CONTAINER" 3008/tcp | sed 's/.*://')"; url="http://127.0.0.1:$port"
  for _ in $(seq 1 80); do curl -sf "$url/api/health" >/dev/null && break; sleep 0.25; done
  if ! answer="$(curl -fsS "$url/api/environment")"; then
    fail "$label environment did not respond"
  else
    found=""
    for tool in git "${PROVIDERS[@]}" browser; do
      if printf '%s' "$answer" | grep -q "\"tool\":\"$tool\"[^}]*\"found\":true"; then found="$found $tool"; fi
    done
    found="${found# }"
    [ "$found" = "$expected" ] && pass "$label reports exactly: ${expected:-no tools}" || fail "$label reported '$found', expected '$expected'"
    curl -sf "$url/" >/dev/null && pass "$label serves the app shell" || fail "$label app shell did not serve"
  fi
  docker rm -f "$CONTAINER" >/dev/null 2>&1 || true; CONTAINER=""
}

say "Environment matrix"
matrix_case nothing "$EMPTY_IMAGE" no ""
matrix_case git-only "$IMAGE_NAME" no "git"
matrix_case everything "$IMAGE_NAME" yes "git ${PROVIDERS[*]}"

CONTAINER="$(docker run -d --user "$(id -u):$(id -g)" -p 127.0.0.1::3008 \
  -e ATELIER_HOST=0.0.0.0 -e ATELIER_PORT=3008 \
  -e HOME=/fresh/home -e ATELIER_DATA_DIR=/fresh/data \
  "${HOMES[@]}" "${PROGRAMS[@]}" \
  -e PATH=/usr/local/bin:/usr/bin:/bin \
  -v "$BINARY":/opt/atelier:ro -v "$FIXTURE":/opt/atelier-tests:ro \
  -v "$RUN/providers":/fixtures:ro \
  -v "$RUN":/fresh "$IMAGE_NAME" /opt/atelier)" || {
    fail "container did not start"; exit 1;
  }
PORT="$(docker port "$CONTAINER" 3008/tcp | sed 's/.*://')"
URL="http://127.0.0.1:$PORT"
ready=0
for _ in $(seq 1 80); do
  if curl -sf "$URL/api/health" >/dev/null; then ready=1; break; fi
  docker inspect -f '{{.State.Running}}' "$CONTAINER" 2>/dev/null | grep -q true || break
  sleep 0.25
done
if [ "$ready" != 1 ]; then
  fail "Atelier did not serve: $(docker logs "$CONTAINER" 2>&1 | tail -8 | tr '\n' ' ')"
  exit 1
fi
pass "one Rust binary serves on isolated port $PORT"

missing="$(docker exec "$CONTAINER" /bin/sh -c 'for t in node npm python python3; do command -v "$t" >/dev/null 2>&1 && printf "%s " "$t"; done')"
if [ -z "$missing" ]; then
  pass "node, npm, python and python3 are absent"
else
  fail "unexpected language runtimes are present: $missing"
fi

post() {
  curl -sS --fail-with-body -H 'content-type: application/json' --data "$1" "$URL/api/workbench/command"
}
events() {
  curl -sN --max-time 2 "$URL/api/workbench/events?session=$1&since=0" 2>/dev/null || true
}

exercise() { # provider, session, external, stream marker, approval id
  local provider="$1" id="$2" external="$3" marker="$4" ask="$5" response seen
  say "Native $provider lifecycle"
  response="$(post "{\"type\":\"session.start\",\"sessionId\":\"$id\",\"externalId\":\"$external\",\"provider\":\"$provider\",\"projectId\":\"fresh-project\",\"projectPath\":\"/fresh/project\",\"permissionMode\":\"default\"}" 2>&1)" || {
    fail "$provider start failed: $response"; return;
  }
  pass "$provider starts"
  post "{\"type\":\"prompt.send\",\"sessionId\":\"$id\",\"text\":\"prove the native stream\"}" >/dev/null 2>&1 || fail "$provider prompt failed"
  seen="$(events "$id")"
  if printf '%s' "$seen" | grep -q "$marker"; then
    pass "$provider streams"
  else
    fail "$provider stream marker was absent (events: $(printf '%s' "$seen" | head -c 800 | tr '\n' ' '))"
  fi
  if printf '%s' "$seen" | grep -q "$ask"; then
    post "{\"type\":\"ask.answer\",\"sessionId\":\"$id\",\"askId\":\"$ask\",\"optionId\":\"once\"}" >/dev/null 2>&1 && pass "$provider approval resolves" || fail "$provider approval failed"
  else
    fail "$provider approval was absent"
  fi
  post "{\"type\":\"session.stop\",\"sessionId\":\"$id\"}" >/dev/null 2>&1 && pass "$provider stops" || fail "$provider stop failed"
  post "{\"type\":\"session.close\",\"sessionId\":\"$id\"}" >/dev/null 2>&1 || fail "$provider close failed"
  post "{\"type\":\"session.resume\",\"sessionId\":\"$id\",\"externalId\":\"$external\",\"provider\":\"$provider\",\"projectId\":\"fresh-project\",\"projectPath\":\"/fresh/project\"}" >/dev/null 2>&1 && pass "$provider resumes" || fail "$provider resume failed"
  post "{\"type\":\"session.close\",\"sessionId\":\"$id\"}" >/dev/null 2>&1 || true
}

for provider in "${PROVIDERS[@]}"; do
  exercise "$provider" "$provider-fresh" "$provider-thread" "$(field "$provider" stream)" "$(field "$provider" approval)"
done

say "$failures failure(s)"
[ "$failures" = 0 ]
