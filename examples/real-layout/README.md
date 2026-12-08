# real-layout — a real APK with an XML layout, built with the real toolchain

A minimal Android app written in plain Java, built **without Gradle**
through the same pipeline Android Studio drives:

```
aapt2 compile/link  →  javac  →  d8  →  zipalign  →  apksigner
```

The result is committed as `testdata/real-layout.apk` and exercised by
the Rust test `real_layout_apk_inflates_and_greets`
(`src/android/runtime.rs`), which loads it with the fork's HLE runner,
launches its Activity, simulates typing into the `EditText`, delivers
a click to the `Button`, and asserts the resulting view text.

## What the app does

`MainActivity extends android.app.Activity` (no AndroidX). Unlike
`examples/real-hello`, which builds its UI in code, this app:

- declares its UI in `res/layout/main.xml` — a `LinearLayout` holding
  a `TextView` (`@+id/title`, text `@string/hello_title`), an
  `EditText` (`@+id/name_input`, hint `@string/name_hint`) and a
  `Button` (`@+id/greet_button`, text `@string/greet_label`) — and
  calls `setContentView(R.layout.main)`, so the runner must parse
  `resources.arsc`, inflate the compiled layout AXML, and resolve the
  `@string/…` references;
- looks all three views up with `findViewById(R.id.…)` — the ID
  integers javac inlines from `R.java` must match the integers the
  compiled layout stores in its `android:id` attributes (both come
  from the same aapt2 link);
- registers an anonymous `View.OnClickListener` on the Button that
  reads `nameInput.getText().toString()` and rewrites the title to
  `Hello, <name>!`.

Expected behaviour in the runner:

```
launch        → rendered text "Enter your name\nGreet"
type "Neko"   → EditText holds "Neko"
click Greet   → title becomes "Hello, Neko!"
```

## Rebuilding

Same toolchain as `examples/real-hello` (Temurin JDK 21 in `~/jdk`,
Android SDK build-tools 35.0.0 + platform android-35 in
`~/android-sdk`):

```sh
export JAVA_HOME=~/jdk ANDROID_HOME=~/android-sdk
./build.sh   # writes ../../testdata/real-layout.apk
```

Honest notes, same as real-hello: `javac -source 8` keeps string
concatenation on `StringBuilder` (no `invokedynamic`), the click
listener is an anonymous class rather than a lambda, and the APK is
single-dex. The layout's geometry attributes (`layout_width`,
`layout_height`, `layout_weight`, `orientation`, the `EditText`
hint) are present in the compiled XML but the HLE renderer is
text-only, so they are parsed and intentionally not modelled.
