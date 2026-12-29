#!/usr/bin/env bash
# Builds and tests the Android app in android/.
#
#   scripts/android.sh test [CLASS]   run the unit tests, or those of one class
#   scripts/android.sh apk            build public/atelier.apk, signed
#
# The APK is signed with one key for good: Android refuses an update signed
# with another. The key comes from ANDROID_KEYSTORE_BASE64 and
# ANDROID_KEYSTORE_PASSWORD, or else from release.p12 and password in
# ~/.config/atelier-android. It is never in the repository.
set -euo pipefail
cd "$(dirname "$0")/.."
source android/env.sh

# No daemon stays behind, and the build gives way to whatever else is running.
run_gradle() {
  find_gradle
  nice "$gradle" --project-dir android --no-daemon --console=plain --quiet "$@"
}

find_key() {
  local kept="${XDG_CONFIG_HOME:-$HOME/.config}/atelier-android"
  if [ -n "${ANDROID_KEYSTORE_BASE64:-}" ]; then
    [ -n "${ANDROID_KEYSTORE_PASSWORD:-}" ] || { echo "ANDROID_KEYSTORE_PASSWORD is not set." >&2; return 1; }
    key="$work/release.p12"
    (umask 077 && base64 --decode <<<"$ANDROID_KEYSTORE_BASE64" >"$key")
  elif [ -s "$kept/release.p12" ] && [ -s "$kept/password" ]; then
    key="$kept/release.p12"
    ANDROID_KEYSTORE_PASSWORD=$(<"$kept/password")
  else
    echo "No signing key. Set ANDROID_KEYSTORE_BASE64 and ANDROID_KEYSTORE_PASSWORD, or put release.p12 and password in $kept." >&2
    return 1
  fi
  export ANDROID_KEYSTORE_PASSWORD
}

case "${1:-}" in
  test)
    run_gradle :app:testDebugUnitTest ${2:+--tests "app.atelier.android.$2"}
    ;;
  apk)
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    find_key
    run_gradle :app:assembleRelease
    "$ANDROID_HOME/build-tools/36.0.0/apksigner" sign \
      --ks "$key" --ks-type PKCS12 --ks-pass env:ANDROID_KEYSTORE_PASSWORD \
      --v4-signing-enabled false --out "$work/atelier.apk" \
      android/app/build/outputs/apk/release/app-release-unsigned.apk
    mv "$work/atelier.apk" public/atelier.apk
    echo "Built public/atelier.apk"
    ;;
  *)
    sed -n '2,5p' "$0" >&2
    exit 2
    ;;
esac
