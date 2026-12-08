# real-modern — a default-built multidex APK with invokedynamic

A minimal Android app written in plain Java, built **without Gradle**
through the same pipeline Android Studio drives:

```
aapt2 compile/link  →  javac  →  d8  →  zipalign  →  apksigner
```

The result is committed as `testdata/real-modern.apk` and exercised by
the Rust test `real_modern_apk_runs_lambda_concat_clinit_and_multidex`
(`src/android/runtime.rs`), which loads it with the fork's HLE runner,
launches its Activity, delivers a click to the Button, and asserts the
resulting view text.

## How this app differs from real-hello / real-layout

Those two are compiled at `javac -source 8`, which keeps them on the
pre-Java-9 shapes (anonymous listener classes, `StringBuilder` string
concatenation). This app is compiled with **default javac settings**
and dexed with `d8 --no-desugaring` at `--min-api 26` (the first API
level whose runtime supports invokedynamic natively), so its DEX
keeps the constructs an ordinary modern build emits:

- **a lambda `OnClickListener`** — `invoke-custom` on
  `LambdaMetafactory.metafactory`, implementation handle pointing at
  the synthetic `lambda$onCreate$0(TextView, View)` method, capturing
  the title `TextView`;
- **string concatenation with `+`** — `invoke-custom` on
  `StringConcatFactory.makeConcatWithConstants` with the recipe
  `"Tapped: \u0001!"`;
- **multidex** — the app classes (`MainActivity`, `R`) are dexed into
  `classes.dex`, while `com.nekodroid.realmodern.lib.GreetingHelper`
  (under `libsrc/`, compiled separately) is dexed into
  `classes2.dex`, the same split the Android packager produces when
  an app outgrows one DEX;
- **a non-constant `<clinit>`** — `GreetingHelper.PREFIX` is built by
  a `StringBuilder` inside a static block, so the value exists only
  if the VM actually runs the initializer when `MainActivity`'s
  `sget-object` first touches the class.

Honest note on `--no-desugaring`: a default d8 run desugars lambdas
and string concat even at min-api 26 (into `$$ExternalSyntheticLambda`
classes and `StringBuilder` chains — that is the shape most
AGP-built APKs actually ship, and the milestone-6/7 APKs already
cover it). This example exists to cover the other shape: DEX that
keeps `invoke-custom`, which is what API-26+ runtimes execute
natively and what non-AGP build pipelines can produce.

## What the app does

`MainActivity extends android.app.Activity` (no AndroidX), UI from
`res/layout/main.xml` (a `TextView` `@+id/title` and a `Button`
`@+id/tap_button` labelled `@string/tap_label`):

```
launch  → title "Greeting from clinit #42"   (PREFIX, from <clinit>)
click   → title "Tapped: Greeting from clinit #42!"
          (lambda runs; the text is built by StringConcatFactory)
```

## Rebuilding

Same toolchain as `examples/real-hello` (Temurin JDK 21 in `~/jdk`,
Android SDK build-tools 35.0.0 + platform android-35 in
`~/android-sdk`):

```sh
export JAVA_HOME=~/jdk ANDROID_HOME=~/android-sdk
./build.sh   # writes ../../testdata/real-modern.apk
```
