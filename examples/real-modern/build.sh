#!/usr/bin/env bash
# Build testdata/real-modern.apk from the sources in this directory
# with the real Android toolchain: aapt2 -> javac -> d8 -> zipalign ->
# apksigner. No Gradle, no AndroidX.
#
# Unlike real-hello / real-layout (compiled at -source 8), this app is
# compiled with DEFAULT javac settings, so the DEX keeps the
# invokedynamic constructs an ordinary modern APK ships with:
#   * a lambda OnClickListener        -> invoke-custom (LambdaMetafactory)
#   * string concatenation with '+'   -> invoke-custom (StringConcatFactory)
# d8 runs at --min-api 26 (the first level whose runtime supports
# invokedynamic natively) with --no-desugaring, so d8 keeps both
# constructs as invoke-custom instead of rewriting them into
# synthetic lambda classes / StringBuilder chains. (A default d8 run
# desugars them even at min-api 26 — that is what AGP-built APKs
# usually contain, and the milestone-6/7 APKs already cover that
# shape; this example exists to cover the other one.)
#
# The APK is also genuinely multidex: the app classes (MainActivity,
# R) are dexed into classes.dex, while the library class
# com.nekodroid.realmodern.lib.GreetingHelper is dexed separately
# into classes2.dex — the same split the Android packager produces
# when an app outgrows one DEX.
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

OUT="$PWD/../../testdata/real-modern.apk"
BUILD="$PWD/build"
rm -rf "$BUILD"
mkdir -p "$BUILD/gen" "$BUILD/classes" "$BUILD/libclasses" "$BUILD/dex" "$BUILD/libdex"

echo "== aapt2 compile + link (generates R.java) =="
"$BT/aapt2" compile --dir res -o "$BUILD/compiled.zip"
"$BT/aapt2" link -o "$BUILD/base.apk" \
    -I "$ANDROID_JAR" \
    --manifest AndroidManifest.xml \
    --java "$BUILD/gen" \
    --min-sdk-version 26 \
    "$BUILD/compiled.zip"

echo "== javac (default source level: lambdas and string concat stay =="
echo "   invokedynamic; the library is compiled separately for classes2.dex) =="
find libsrc -name '*.java' > "$BUILD/libsources.txt"
javac -cp "$ANDROID_JAR" \
    -d "$BUILD/libclasses" @"$BUILD/libsources.txt"
# The library classes are on the app's compile classpath for symbol
# resolution only; they are dexed separately into classes2.dex below
# and never land in the app's own classes.dex.
find src "$BUILD/gen" -name '*.java' > "$BUILD/sources.txt"
javac -cp "$ANDROID_JAR:$BUILD/libclasses" \
    -d "$BUILD/classes" @"$BUILD/sources.txt"

echo "== d8 (min-api 26 + --no-desugaring: invokedynamic is kept) =="
"$BT/d8" --min-api 26 --no-desugaring --lib "$ANDROID_JAR" --output "$BUILD/dex" \
    $(find "$BUILD/classes" -name '*.class')
"$BT/d8" --min-api 26 --no-desugaring --lib "$ANDROID_JAR" --output "$BUILD/libdex" \
    $(find "$BUILD/libclasses" -name '*.class')
mv "$BUILD/libdex/classes.dex" "$BUILD/dex/classes2.dex"

echo "== package both dexes, zipalign, sign =="
cp "$BUILD/base.apk" "$BUILD/with-dex.apk"
(cd "$BUILD/dex" && zip -q "$BUILD/with-dex.apk" classes.dex classes2.dex)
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
