# Finds the tools that build the Android app, and downloads Gradle when it is
# missing. Sourced, not run.
#
# JAVA_HOME and ANDROID_HOME win when they are set, as they are on GitHub's
# runners. Otherwise the tools are looked for in ~/.cache/atelier-android: a
# JDK in jdk/, and an SDK with platforms/android-36 and build-tools/36.0.0 in
# sdk/.
gradle_version=9.9.4
gradle_sha256=b2e9488498a2495d12f499d55c9a16fc48b1961ef051d384e13276e333de9f9b
android_cache="${XDG_CACHE_HOME:-$HOME/.cache}/atelier-android"

if [ ! -x "${JAVA_HOME:-/nonexistent}/bin/javac" ] && [ -x "$android_cache/jdk/bin/javac" ]; then
  export JAVA_HOME="$android_cache/jdk"
fi
if [ ! -d "${ANDROID_HOME:-/nonexistent}/build-tools" ] && [ -d "$android_cache/sdk/build-tools" ]; then
  export ANDROID_HOME="$android_cache/sdk"
fi

find_gradle() {
  [ -x "${JAVA_HOME:-/nonexistent}/bin/javac" ] || { echo "No JDK found. Set JAVA_HOME, or put a JDK 21 in $android_cache/jdk." >&2; return 1; }
  [ -d "${ANDROID_HOME:-/nonexistent}/build-tools" ] || { echo "No Android SDK found. Set ANDROID_HOME, or put one in $android_cache/sdk." >&2; return 1; }
  gradle="$android_cache/gradle/gradle-$gradle_version/bin/gradle"
  [ -x "$gradle" ] && return
  local download
  download=$(mktemp -d)
  curl -fsSL --retry 3 -o "$download/gradle.zip" "https://services.gradle.org/distributions/gradle-$gradle_version-bin.zip"
  echo "$gradle_sha256  $download/gradle.zip" | sha256sum --check --quiet
  mkdir -p "$android_cache/gradle"
  unzip -q "$download/gradle.zip" -d "$android_cache/gradle"
  rm -r "$download"
}
