#!/usr/bin/env bash
# Build testdata/real-flow.apk from the sources in this directory
# with the real Android toolchain: aapt2 -> javac -> d8 -> zipalign ->
# apksigner. No Gradle, no AndroidX.
#
# The app is the milestone-10 surface in one small arc:
#   * an app-defined interface (Greeter) with a default method that
#     MainActivity implements but does not override;
#   * a `synchronized` block (monitor-enter / monitor-exit);
#   * startActivityForResult -> EditorActivity -> setResult(RESULT_OK,
#     data) + finish() -> MainActivity.onActivityResult;
#   * onPause / onResume lifecycle callbacks appending to a
#     SharedPreferences log so their ordering is observable;
#   * a Toast shown when the result arrives.
#
# Compilation shape: DEFAULT javac settings and `d8 --min-api 26
# --no-desugaring` (the real-modern recipe), so string concatenation
# stays StringConcatFactory invoke-custom and the Done button's
# listener stays a LambdaMetafactory lambda. min-api 26 also means
# d8 does NOT desugar the interface default method (default methods
# are native from API 24): it stays a concrete virtual method of the
# Greeter interface class def, reached by invoke-interface /
# invoke-virtual dispatch — exactly what milestone 10 implements.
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

OUT="$PWD/../../testdata/real-flow.apk"
BUILD="$PWD/build"
rm -rf "$BUILD"
mkdir -p "$BUILD/gen" "$BUILD/classes" "$BUILD/dex"

echo "== aapt2 compile + link (generates R.java) =="
"$BT/aapt2" compile --dir res -o "$BUILD/compiled.zip"
"$BT/aapt2" link -o "$BUILD/base.apk" \
    -I "$ANDROID_JAR" \
    --manifest AndroidManifest.xml \
    --java "$BUILD/gen" \
    --min-sdk-version 26 \
    "$BUILD/compiled.zip"

echo "== javac (default source level: concat and the lambda stay =="
echo "   invokedynamic; the default method stays on the interface) =="
find src "$BUILD/gen" -name '*.java' > "$BUILD/sources.txt"
javac -cp "$ANDROID_JAR" \
    -d "$BUILD/classes" @"$BUILD/sources.txt"

echo "== d8 (min-api 26 + --no-desugaring) =="
"$BT/d8" --min-api 26 --no-desugaring --lib "$ANDROID_JAR" --output "$BUILD/dex" \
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
