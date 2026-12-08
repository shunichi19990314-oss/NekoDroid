# real-hello — a real APK, built with the real Android toolchain

A minimal Android app written in plain Java, built **without Gradle**
through the same pipeline Android Studio drives:

```
aapt2 compile/link  →  javac  →  d8  →  zipalign  →  apksigner
```

The result is committed as `testdata/real-hello.apk` and exercised by
the Rust test `real_sdk_apk_launches_and_renders`
(`src/android/runtime.rs`), which loads it with the fork's HLE runner,
launches its Activity, and asserts the rendered view text. It is the
first NekoDroid fixture that the in-tree DexBuilder did **not**
hand-craft — every byte of its DEX came out of `javac` + `d8`.

## What the app does

`MainActivity extends android.app.Activity` (no AndroidX, no XML
layouts — the UI is built programmatically):

- a `long` field initializer (`5000000007L`) that javac emits into
  `<init>` as `const-wide` + `iput-wide` — the expected output is only
  correct if the VM really executes DEX constructors;
- wide arithmetic (`base * 3 - 100` = `14999999921`);
- a real `try/catch (ArithmeticException)` around a runtime division
  by zero, printing the caught message (`/ by zero`);
- a `StringBuilder` chain composing the `TextView` text;
- a `LinearLayout` containing the `TextView` and a `Button`
  ("Tap me") with an anonymous `View.OnClickListener`, passed to
  `setContentView`.

Expected rendered text:

```
Real APK: sum=14999999921 caught=/ by zero
Tap me
```

## Rebuilding

Toolchain used for the committed APK (installed under the home
directory of the dev VM; sdkmanager itself could not be used there —
its Java HTTP client cannot traverse the VM's authenticated egress
proxy — so the SDK packages were fetched as zips from
`dl.google.com` and laid out by hand):

- Temurin JDK **21.0.13.1** (`~/jdk`)
- Android SDK build-tools **35.0.0** — aapt2 2.19-11948202,
  D8 8.6.2-dev, apksigner 0.9 (`~/android-sdk`)
- platform **android-35** (`android.jar`)

```sh
export JAVA_HOME=~/jdk ANDROID_HOME=~/android-sdk
./build.sh   # writes ../../testdata/real-hello.apk
```

Notes on choices the build makes, honestly:

- `javac -source 8 -target 8`: string concatenation compiles to
  `StringBuilder` chains (what the HLE implements) instead of the
  `invokedynamic` string-concat recipe Java 9+ emits, which the VM
  does not implement yet. This is the one place the source level was
  chosen around a VM gap rather than the VM being fixed; lambdas were
  avoided for the same reason (an anonymous inner class is used for
  the click listener).
- The APK is single-dex (4 classes: `MainActivity`, `MainActivity$1`,
  `R`, `R$string`). Multidex is still unsupported by the loader.
- `R$string.app_name` is a compile-time constant, so javac inlines it
  and no code reads the `R` class at runtime; the class is present in
  the DEX and loads fine.
