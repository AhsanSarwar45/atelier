#!/usr/bin/env bash
#
# The computer starts it, and stops starting it, leaving nothing behind.
#
# What this catches is a registration that half works: a definition written but
# never picked up, a service the machine starts from a shell that only exists
# while somebody is logged in, a port or a data folder that quietly reverts at
# the next reboot because a service inherits no environment, or an uninstall
# that stops the copy but leaves the definition sitting there to come back
# (bw-8um.3.13).
#
# So the check registers a copy for real, has the platform's own service
# manager start it — not this script, which is the whole point — asks it for a
# page, then takes it back off and proves both the definition and the running
# copy have been removed.
#
#   bash scripts/service-round-trip.sh
#
# ATELIER_BINARY  a release binary to check instead of building one
# KEEP            leave the fresh folder behind, to look at what was written
#
# Two deliberate deviations from a plain install, both so this cannot touch the
# reader's own copy:
#
#   · the registration is named for this run, not `atelier`, so it is a
#     separate entry in the machine's list and taking it off cannot take the
#     reader's with it;
#   · it is given a port picked free and a data folder made a second ago, so it
#     serves nobody's projects and collides with nothing.
#
# Both travel through the same code the real install uses, which is what makes
# them a deviation in the arguments rather than in the thing being checked.

set -uo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.." || exit 1
REPO="$PWD"

failures=0
pass() { printf '  \033[32m✓\033[0m %s\n' "$*"; }
fail() { printf '  \033[31m✗\033[0m %s\n' "$*"; failures=$((failures + 1)); }
say()  { printf '\n%s\n' "$*"; }

# --------------------------------------------------- is there one to talk to

if [ "$(uname -s)" != "Linux" ] || ! command -v systemctl >/dev/null 2>&1; then
  echo "SKIP: systemd user services are unavailable."
  echo "Launchd and Task Scheduler definitions are covered by server tests."
  exit 0
fi

if ! systemctl --user show-environment >/dev/null 2>&1; then
  echo "skipped: there is no systemd user manager running for $USER."
  exit 0
fi

# ---------------------------------------------------------------- the binary

say "A release binary"

BINARY="${ATELIER_BINARY:-}"
if [ -z "$BINARY" ]; then
  if [ ! -d "$REPO/out" ]; then
    fail "there is no built frontend at out/ — run 'npm run build' first"
    echo; echo "$failures failure(s)"; exit 1
  fi
  echo "  building (this takes a few minutes the first time)…"
  if ! (cd "$REPO/server" && cargo build --release >/dev/null 2>&1); then
    fail "the release build did not finish; run 'cd server && cargo build --release' to see why"
    echo; echo "$failures failure(s)"; exit 1
  fi
  BINARY="$REPO/server/target/release/atelier"
fi
if [ ! -x "$BINARY" ]; then
  fail "no release binary at $BINARY"
  echo; echo "$failures failure(s)"; exit 1
fi
pass "built: $(basename "$BINARY")"

# --------------------------------------------------------- a copy of its own

WORK="$(mktemp -d "${TMPDIR:-/tmp}/atelier-service.XXXXXX")" || exit 1
mkdir -p "$WORK/data"
cp "$BINARY" "$WORK/atelier"
chmod +x "$WORK/atelier"

# A folder of our own on the user's list of places, put in front of it.
#
# The chat server is started with `node` and its packages fetched once with `npm`,
# and both are bare names looked up on that list. The login manager has a list
# of its own, and on this machine it happens to hold node too — so a check that
# only asked whether the chat came up would pass whether or not the user's
# list travelled. These stand-ins are reachable ONLY through the folder below,
# and each writes down that it was reached before handing on to the real one.
# Their marks are therefore proof that the copy the machine started looked on
# the list it was registered with (bw-w5zs).
mkdir -p "$WORK/bin" "$WORK/reached"
for tool in node npm; do
  real="$(command -v "$tool" 2>/dev/null)"
  if [ -z "$real" ]; then
    continue
  fi
  cat > "$WORK/bin/$tool" <<SHIM
#!/usr/bin/env bash
: > "$WORK/reached/$tool"
exec "$real" "\$@"
SHIM
  chmod +x "$WORK/bin/$tool"
done
PLACES="$WORK/bin:$PATH"

NAME="atelier-check-$$"
UNIT="$NAME.service"
UNIT_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
UNIT_FILE="$UNIT_DIR/$UNIT"

read -r PORT WORKBENCH_PORT <<<"$(python3 - <<'PY'
import socket
socks = [socket.socket() for _ in range(2)]
for sock in socks:
    sock.bind(("127.0.0.1", 0))
print(*(sock.getsockname()[1] for sock in socks))
for sock in socks:
    sock.close()
PY
)"
if [ -z "${WORKBENCH_PORT:-}" ]; then
  fail "could not find free ports to serve on"
  echo; echo "$failures failure(s)"; exit 1
fi

# Whatever happens below, no systemd unit may be left registered
# that nobody meant to create.
cleanup() {
  systemctl --user disable --now "$UNIT" >/dev/null 2>&1
  rm -f "$UNIT_FILE"
  systemctl --user daemon-reload >/dev/null 2>&1
  if [ -n "${KEEP:-}" ]; then
    echo "left behind: $WORK"
  else
    rm -rf "$WORK"
  fi
}
trap cleanup EXIT

# A home folder of its own, so that registering tidies nothing in the user's;
# the service manager still reads the unit where it always does.
registered() {
  mkdir -p "$WORK/home"
  env HOME="$WORK/home" \
      XDG_CONFIG_HOME="${UNIT_DIR%/systemd/user}" \
      ATELIER_SERVICE_NAME="$NAME" \
      ATELIER_PORT="$PORT" \
      ATELIER_HOST=127.0.0.1 \
      ATELIER_DATA_DIR="$WORK/data" \
      BEADS_WORKBENCH_PORT="$WORKBENCH_PORT" \
      PATH="$PLACES" \
      "$WORK/atelier" service "$@" 2>&1
}

# ------------------------------------------------------------ registering it

say "Registering it"
echo "  atelier service install"

INSTALL="$(registered install)"
if [ $? = 0 ]; then
  pass "the install ran"
else
  fail "the install failed:"
  printf '%s\n' "$INSTALL" | sed 's/^/      /'
fi

if [ -f "$UNIT_FILE" ]; then
  pass "it wrote a definition the service manager reads ($UNIT)"
else
  fail "no definition at $UNIT_FILE"
  printf '%s\n' "$INSTALL" | sed 's/^/      /'
  echo; echo "$failures failure(s)"; exit 1
fi

if grep -q 'ExecStart=.*run --no-browser' "$UNIT_FILE"; then
  pass "it starts the one command, and opens no window over a login"
else
  fail "the definition does not start 'run --no-browser':"
  sed 's/^/      /' "$UNIT_FILE"
fi

# A service inherits no shell. Anything the user had set when they registered
# it has to be written down here or it silently reverts at the next reboot.
# The assignment is quoted, so a folder with a space in its name arrives as one
# setting rather than two.
for setting in "ATELIER_PORT=$PORT" "ATELIER_DATA_DIR=$WORK/data" "BEADS_WORKBENCH_PORT=$WORKBENCH_PORT"; do
  if grep -qF "Environment=\"$setting\"" "$UNIT_FILE"; then
    pass "it carried $setting into the definition"
  else
    fail "$setting was not carried into the definition"
  fi
done

# The list of places the user's own tools were found on. Without it the
# machine starts Atelier with a dead chat, because
# `node`, `npm` and `git` are all bare names looked up on a list a
# service is handed none of (bw-w5zs).
if grep -qF "Environment=\"PATH=$PLACES\"" "$UNIT_FILE"; then
  pass "it carried the places the user's own tools were found on"
else
  fail "the user's list of places was not carried into the definition:"
  grep -F 'Environment=' "$UNIT_FILE" | sed 's/^/      /'
fi

if grep -q 'WantedBy=default.target' "$UNIT_FILE"; then
  pass "it is wanted at login rather than waiting to be asked"
else
  fail "the definition is not wanted at login"
fi

if [ "$(loginctl show-user "$USER" -p Linger --value 2>/dev/null)" = "yes" ]; then
  pass "and it survives logging out, so a rebooted machine comes back with it"
else
  fail "lingering is off, so this stops the moment the user logs out"
fi

# ------------------------------------------- started by the machine, not us

say "Started by the service manager, from a cold reload"

systemctl --user daemon-reload
if systemctl --user restart "$UNIT"; then
  pass "the service manager started it (nothing here ran the program)"
else
  fail "the service manager refused to start it:"
  systemctl --user status --no-pager "$UNIT" 2>&1 | sed 's/^/      /'
fi

MAIN_PID="$(systemctl --user show -p MainPID --value "$UNIT" 2>/dev/null)"
if [ -n "$MAIN_PID" ] && [ "$MAIN_PID" != "0" ]; then
  PARENT="$(ps -o ppid= -p "$MAIN_PID" 2>/dev/null | tr -d ' ')"
  PARENT_NAME="$(ps -o comm= -p "$PARENT" 2>/dev/null)"
  if [ "$PARENT_NAME" = "systemd" ]; then
    pass "the running copy's parent is the service manager, not a shell"
  else
    fail "the running copy hangs off '$PARENT_NAME', not the service manager"
  fi
else
  fail "the service manager reports no running copy"
fi

serving=0
for _ in $(seq 1 60); do
  if [ "$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT/api/health")" = "200" ]; then
    serving=1
    break
  fi
  sleep 1
done

if [ "$serving" = "1" ]; then
  pass "it answers on the port it was registered with ($PORT)"
else
  fail "it never answered on port $PORT:"
  journalctl --user -u "$UNIT" -n 20 --no-pager 2>&1 | sed 's/^/      /'
fi

code=$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT/")
if [ "$code" = "200" ]; then
  pass "the board screen is up with it (/ returns $code)"
else
  fail "the board screen is not served (/ returns $code)"
fi

if [ -d "$WORK/data" ] && [ -n "$(ls -A "$WORK/data" 2>/dev/null)" ]; then
  pass "and it is using the data folder it was registered with, not the user's"
else
  fail "nothing was written to the data folder it was registered with"
fi

# ------------------------- the tools the user has, found by what it started

say "Finding the user's own tools"

if [ -n "$MAIN_PID" ] && [ "$MAIN_PID" != "0" ] && [ -r "/proc/$MAIN_PID/environ" ]; then
  RUNNING_PLACES="$(tr '\0' '\n' < "/proc/$MAIN_PID/environ" | sed -n 's/^PATH=//p')"
  if [ "$RUNNING_PLACES" = "$PLACES" ]; then
    pass "the copy the machine started is looking exactly where the user's tools are"
  else
    fail "the copy the machine started is looking somewhere else:"
    printf '      wanted: %s\n      got:    %s\n' "$PLACES" "$RUNNING_PLACES"
  fi
else
  fail "could not read the running copy's own settings"
fi

# The stand-ins are reachable only through the folder this check put at the
# front of that list. One of them being reached is proof the copy looked there
# — and a copy handed no list would have found the login manager's tools, or
# none at all, and said nothing about it.
reached=""
for _ in $(seq 1 90); do
  for tool in npm node; do
    if [ -f "$WORK/reached/$tool" ]; then
      reached="$tool"
      break
    fi
  done
  [ -n "$reached" ] && break
  sleep 1
done

if [ -n "$reached" ]; then
  pass "and it reached '$reached' through that list, not through the login manager's"
else
  fail "it never reached a tool through the list it was registered with:"
  journalctl --user -u "$UNIT" -n 30 --no-pager 2>&1 | sed 's/^/      /'
fi

# What the user notices: a chat that answers after a reboot. The SDK the
# chat server uses is fetched once, over the network, so a machine
# that is offline or slow is not a failure of the registration — but a tool
# that could not be found at all is exactly the failure this job is about.
#
# Two tools are looked up here, and the SDK fetch comes first: `npm` is run
# before `node` is ever reached, so a copy handed no list dies on npm and the
# line about node is never written. Watching for that line alone let this check
# fall through to the note below on the very failure it exists to catch
# (bw-bddz.6). A fetch that ran and failed is the network's business and stays a
# note; a tool that could not be run at all is this registration's doing.
lost_tool() {
  journalctl --user -u "$UNIT" --no-pager 2>/dev/null |
    grep -E 'could not start node|could not be run' | tail -5
}

# Those are the server's own words, and a check watching for words the server
# no longer writes catches nothing and says everything is fine. They are read
# back out of the source here, so a rename goes red now rather than the next
# time somebody reboots into a dead chat.
for said in 'could not start node' 'could not be run'; do
  if grep -qF "$said" server/src/routes/workbench.rs server/src/helper.rs; then
    pass "a chat that cannot find its tool still says '$said', which is what is watched for"
  else
    fail "nothing in the server says '$said' any more, so the check below is watching for nothing"
  fi
done

chat=0
for _ in $(seq 1 120); do
  curl -s -o /dev/null --max-time 2 "http://127.0.0.1:$WORKBENCH_PORT/" >/dev/null 2>&1
  if [ $? != 7 ]; then
    chat=1
    break
  fi
  if [ -n "$(lost_tool)" ]; then
    break
  fi
  sleep 1
done

if [ "$chat" = "1" ]; then
  pass "chat server responds without an interactive login"
elif [ -n "$(lost_tool)" ]; then
  fail "chat server failed to start because a required tool was not found:"
  lost_tool | sed 's/^/      /'
else
  echo "  · chat server setup is still downloading"
  echo "    service registration and tool lookup passed"
fi

# ------------------------------------------------------ taking it back off

say "Taking it back off"
echo "  atelier service uninstall"

REMOVE="$(registered uninstall)"
if [ $? = 0 ]; then
  pass "the uninstall ran"
else
  fail "the uninstall failed:"
  printf '%s\n' "$REMOVE" | sed 's/^/      /'
fi

if [ -f "$UNIT_FILE" ]; then
  fail "the definition is still at $UNIT_FILE"
else
  pass "the definition has been removed"
fi

if systemctl --user list-unit-files 2>/dev/null | grep -q "^$UNIT"; then
  fail "the service manager still lists $UNIT"
else
  pass "the service manager no longer lists it"
fi

gone=0
for _ in $(seq 1 30); do
  curl -s -o /dev/null --max-time 2 "http://127.0.0.1:$PORT/api/health"
  # 7 is curl's "could not connect": nothing is listening there any more.
  if [ $? = 7 ]; then
    gone=1
    break
  fi
  sleep 1
done

if [ "$gone" = "1" ]; then
  pass "and nothing is listening on $PORT any more"
else
  fail "something is still answering on port $PORT after the uninstall"
fi

STATUS="$(registered status)"
if printf '%s' "$STATUS" | grep -q 'not registered'; then
  pass "asking after it says it is not registered"
else
  fail "'service status' does not say it has been removed:"
  printf '%s\n' "$STATUS" | sed 's/^/      /'
fi

say "$failures failure(s)"
[ "$failures" = "0" ]
