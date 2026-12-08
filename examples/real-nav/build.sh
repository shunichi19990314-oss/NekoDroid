#!/usr/bin/env bash
# Build testdata/real-nav.apk from the sources in this directory
# with the real Android toolchain: aapt2 -> javac -> d8 -> zipalign ->
# apksigner. No Gradle, no AndroidX. Same pipeline as
# examples/real-layout/build.sh; the difference is the app itself: it
# has TWO activities, and the first starts the second with an
# explicit Intent carrying a String extra — the milestone-9 surface
# (const-class, Intent extras, getIntent, Resources.getString,
# SharedPreferences) is what this APK exists to exercise.
#
# Source level: javac runs at -source 8 (like real-hello and
# real-layout), so string concatenation is StringBuilder chains and
# the click listener is an anonymous class. The invokedynamic shapes
# (lambdas, StringConcatFactory) are real-modern's job; this app
# deliberately stays on the desugared shape most AGP APKs ship.
#
# Requirements (all under the home directory in the dev VM):
#   JAVA_HOME       JDK 17+        (default: ~/jdk, Temurin 21)
#   ANDROID_HOME    Android SDK    (default: ~/android-sdk) with
#                   build-tools 35.0.0 and platforms/android-35.
set -euo pipefail

cd "$(dirname "$0")"
export JAVA_HOME="${JAVA_HOME:-$HOME/jdk}"
export ANDROID_HOME="${ANDROID_HOME:-$HOME/android-sdk}"
BT="$ANDROID_HOME/build-tools/35.0.0"
ANDROID_JAR="$ANDROID_HOME/platforms/android-35/android.jar"
export PATH="$JAVA_HOME/bin:$PATH"

OUT="$PWD/../../testdata/real-nav.apk"
BUILD="$PWD/build"
rm -rf "$BUILD"
mkdir -p "$BUILD/gen" "$BUILD/classes" "$BUILD/dex"

echo "== aapt2 compile + link (generates R.java) =="
"$BT/aapt2" compile --dir res -o "$BUILD/compiled.zip"
"$BT/aapt2" link -o "$BUILD/base.apk" \
    -I "$ANDROID_JAR" \
    --manifest AndroidManifest.xml \
    --java "$BUILD/gen" \
    "$BUILD/compiled.zip"

echo "== javac (source/target 8: string concat is StringBuilder, =="
echo "   the listener is an anonymous class — see header) =="
find src "$BUILD/gen" -name '*.java' > "$BUILD/sources.txt"
javac -source 8 -target 8 -bootclasspath "$ANDROID_JAR" \
    -d "$BUILD/classes" @"$BUILD/sources.txt"

echo "== d8 =="
"$BT/d8" --min-api 21 --lib "$ANDROID_JAR" --output "$BUILD/dex" \
    $(find "$BUILD/classes" -name '*.class')

echo "== package dex, zipalign, sign =="
cp "$BUILD/base.apk" "$BUILD/with-dex.apk"
(cd "$BUILD/dex" && zip -q "$BUILD/with-dex.apk" classes.dex)
"$BT/zipalign" -f -p 4 "$BUILD/with-dex.apk" "$BUILD/aligned.apk"

if [ ! -f "$BUILD/debug.keystore" ]; then
    keytool -genkeypair -keystore "$BUILD/debug.keystore" \
        -storepass android -keypass android -alias androiddebugkey \
        -keyalg RSA -keysize 2048 -validity 10000 \
        -dname "CN=Android Debug,O=Android,C=US" >/dev/null 2>&1
fi
"$BT/apksigner" sign --ks "$BUILD/debug.keystore" \
    --ks-pass pass:android --key-pass pass:android \
    --out "$OUT" "$BUILD/aligned.apk"
"$BT/apksigner" verify --print-certs "$OUT" | head -3
echo "built: $OUT ($(stat -c%s "$OUT") bytes)"
