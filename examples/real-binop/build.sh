#!/usr/bin/env bash
# Build testdata/real-binop.apk from the Java sources in this directory
# with the real Android toolchain: aapt2 -> javac -> d8 -> zipalign ->
# apksigner. No Gradle, no AndroidX. Same pipeline as
# examples/real-hello/build.sh; the difference is the app itself: a
# calculator whose only job is to make d8 emit genuine three-register
# (format 23x) binops — the decoder form milestone 14 fixed — plus a
# cmp-long and a const-wide/high16 candidate, with the computed
# results rendered into a TextView.
#
# Source level: javac runs at -source 8 (like real-hello), so string
# concat is StringBuilder; the invokedynamic shapes are real-modern's
# job. All arithmetic inputs are method parameters so nothing is
# constant-folded, and all intermediates stay live to the end so d8
# allocates distinct registers (23x, not /2addr). Verify with:
#   dexdump -d build/dex/classes.dex | grep -E 'add-int|mul-long'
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

OUT="$PWD/../../testdata/real-binop.apk"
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

echo "== javac (source/target 8, so string concat is StringBuilder, =="
echo "   not invokedynamic — matching what the HLE implements) =="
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
