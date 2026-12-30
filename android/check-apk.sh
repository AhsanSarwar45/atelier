#!/usr/bin/env bash
# Checks a built APK the way a phone would before it installs it.
# Usage: android/check-apk.sh FILE   (needs aapt2 and apksigner on PATH or in $ANDROID_HOME)
set -euo pipefail
source "$(dirname "$0")/env.sh"
apk=${1:?the APK to check}
fail() { echo "APK CHECK FAILED: $*"; exit 1; }
[ -s "$apk" ] || fail "$apk does not exist"
tools=$(ls -d "${ANDROID_HOME:-/nonexistent}"/build-tools/* 2>/dev/null | sort -V | tail -1 || true)
PATH="${tools:+$tools:}$PATH"

apksigner verify --min-sdk-version 26 "$apk" >/dev/null || fail "the signature does not verify"
badging=$(aapt2 dump badging "$apk")
manifest=$(aapt2 dump xmltree --file AndroidManifest.xml "$apk")
has() { grep -q -- "$2" <<<"$1" || fail "$3"; }
has "$badging" "package: name='app.atelier.android'" "the package is not app.atelier.android"
has "$badging" "minSdkVersion:'26'\|sdkVersion:'26'" "it does not install on Android 8"
has "$badging" "application-label:'Atelier'" "the app is not called Atelier"
version=$(sed -n 's/.*ANDROID_APP_VERSION = \([0-9]*\).*/\1/p' "$(dirname "$0")/../src/workbench/android-app.ts")
has "$badging" "versionCode='$version'" "its version is not the page's ANDROID_APP_VERSION ($version)"
for permission in INTERNET POST_NOTIFICATIONS FOREGROUND_SERVICE FOREGROUND_SERVICE_CONNECTED_DEVICE RECEIVE_BOOT_COMPLETED REQUEST_IGNORE_BATTERY_OPTIMIZATIONS CAMERA REQUEST_INSTALL_PACKAGES; do
  has "$badging" "uses-permission: name='android.permission.$permission'" "it does not ask for $permission"
done
has "$(grep -A12 'app.atelier.android.SiftActivity' <<<"$manifest")" "enabled.*=false" "Sift would have an icon before it is enabled"
has "$manifest" "supportsPictureInPicture.*=true" "a video would not float over other apps"
has "$manifest" "usesCleartextTraffic\|networkSecurityConfig" "a plain http address on the local network would be refused"
grep -q "debuggable.*=true\|application-debuggable" <<<"$badging$manifest" && fail "it is a debug build"
size=$(stat -c %s "$apk")
[ "$size" -lt 6000000 ] || fail "it is $size bytes; the limit is 6000000"
echo "APK OK version $version, $size bytes"
