# Supported APKs

NekoDroid's browser APK path is a constrained HLE Dalvik runner. It is not full Android.

## Supported now (Milestone 8)

| APK | Notes |
|-----|--------|
| `testdata/real-modern.apk` | **A third real APK, compiled with default javac settings and `d8 --no-desugaring`** (sources in `examples/real-modern/`), so its DEX keeps the invokedynamic constructs the milestone-6/7 APKs avoided: a **lambda `OnClickListener`** (`invoke-custom` / `LambdaMetafactory`), **string concatenation with `+`** (`invoke-custom` / `StringConcatFactory.makeConcatWithConstants`, recipe `Tapped: \u0001!`), a **non-constant `<clinit>`** (a `StringBuilder`-built static field), and **multidex** — `GreetingHelper` lives in `classes2.dex`. Launch renders `Greeting from clinit #42` / `Tap`; clicking the button runs the lambda and the title becomes `Tapped: Greeting from clinit #42!`. Verified by the Rust test `real_modern_apk_runs_lambda_concat_clinit_and_multidex` |

Milestone 8 removes the three structural blockers for default-built
APKs: `invoke-custom` (call-site + method-handle tables parsed from
the DEX map list; LambdaMetafactory and StringConcatFactory
bootstraps implemented, anything else halts with a report naming the
bootstrap), `<clinit>` execution on first active use (new-instance,
static method calls, static field access, Activity launch — with
`static_values` constant initializers applied first and ART's
same-thread recursion rule), and multidex loading (`classes.dex` +
`classesN.dex` merged into one unified, index-remapped table space,
first-dex-wins on duplicate classes).

## Supported before (Milestone 7)

| APK | Notes |
|-----|--------|
| `testdata/real-layout.apk` | **A second real APK built with the Android SDK toolchain** (sources in `examples/real-layout/`). Its UI is declared in `res/layout/main.xml` — a `LinearLayout` with a `TextView`, an `EditText` and a `Button`, all with `@+id/…` and `@string/…` text — and inflated for real: `resources.arsc` is parsed, `setContentView(R.layout.main)` builds the view tree, `findViewById` returns the actual views, simulated typing puts text in the `EditText`, and a delivered click runs the DEX `OnClickListener` that rewrites the title. Launch renders `Enter your name` / `Greet`; after typing `Neko` and clicking, the title is `Hello, Neko!`. Verified by the Rust test `real_layout_apk_inflates_and_greets` |
| `testdata/real-hello.apk` | The milestone-6 APK below; its test now also delivers a click to the programmatic `Button` — the anonymous listener runs in the VM and the `TextView` becomes `Tapped!` |

Milestone 7 adds the resource layer and event delivery: a
`resources.arsc` reader (reusing the crate's `apkrt` resource-table
and binary-XML parsers), binary layout inflation for
`setContentView(int)` (real: `android:id`, `android:text` incl.
`@string/…`; geometry attributes are parsed but not modelled — the
renderer is text-only), real `findViewById` on both `Activity` and
`View`, and host-driven click delivery (`AppRuntime::click`, exposed
in the web UI as a "Tap button" control) that dispatches
`OnClickListener.onClick` through the VM's virtual dispatch.
`EditText.getText`/`setText` hold real state, so the
`getText().toString()` idiom works end to end.

## Supported before (Milestone 6)

| APK | Notes |
|-----|--------|
| `testdata/real-hello.apk` | **A real APK built with the Android SDK toolchain** (javac → d8 → aapt2 → zipalign → apksigner; sources in `examples/real-hello/`). `MainActivity` (programmatic UI, no AndroidX) runs end to end: DEX constructor with a `long` field initializer, wide arithmetic, a caught `ArithmeticException`, a `StringBuilder` chain, and a `LinearLayout` + `TextView` + `Button` passed to `setContentView` → rendered text `Real APK: sum=14999999921 caught=/ by zero` / `Tap me`. Verified by the Rust test `real_sdk_apk_launches_and_renders`, and launchable in the web UI through the HLE launch path |

Milestone 6 closes the "hand-built fixtures only" gap: the APK above
was compiled by the real toolchain, and the web UI now prefers the
fork's `AppRuntime` launch path (logcat-style launch log + rendered
view text in the phone stage), keeping the upstream apkrt player as
fallback. Two VM bugs the real APK exposed were fixed in the VM, not
worked around in the app: DEX-defined `<init>` methods now execute
(the HLE `<init>` stub no longer swallows app/library constructors),
and the Activity launch path runs the activity's no-arg constructor
before `onCreate`. Honest limits remaining: multidex still
unsupported; `javac` was run at `-source 8` so string concat is
`StringBuilder`, not `invokedynamic` (`invoke-custom` is still
unimplemented — lambdas and Java 9+ string concat will need it);
`<clinit>` static initializers do not run yet (compile-time-constant
statics, the common `R`-class case, are inlined by javac and
unaffected).

## Supported before (Milestone 5)

| APK | Notes |
|-----|--------|
| `testdata/hello.apk` | Single DEX, no native `.so`, prints via HLE Log / canvas text |
| arith DEX (in-tree fixture) | `build_arith_dex`: 2+3 → `printInt` → logs `5` |
| ops DEX (in-tree fixture) | `build_ops_dex`: lit8/lit16 arithmetic, instance + static field round-trips, counted loop → logs `164, 78, 15, 10` |
| strings DEX (in-tree fixture) | `build_strings_dex`: StringBuilder append chain, String equals/length/substring/valueOf → logs `Hello, count=42, 1, 15, Hello, 7` |
| wide DEX (in-tree fixture) | `build_wide_dex`: long accumulator > 2^32 through a DEX method (`return-wide`), `fill-array-data` int/long arrays summed in a loop, `filled-new-array(/range)`, object array readback → logs `14999999921, 150, 7, 5000000007, beta, 2` |
| exceptions DEX (in-tree fixture) | `build_exceptions_dex`: try/catch div-by-zero printing the caught message, packed + sparse switch, double addition via `println(D)`, `invoke-static/range` sum, exception propagating from a callee into the caller's catch → logs `/ by zero, 200, 700, 3.75, 21, 55`; its `boom()` method verifies the uncaught-exception halt report |
| activity APK (in-tree fixture) | `build_activity_apk`: real binary AXML manifest; an `Activity` subclass overriding `onCreate(Bundle)` builds a `TextView` in a `LinearLayout` and calls `setContentView` — rendered text `Activity: main-title / from-base` (override + base-class dispatch both exercised). The same DEX's `CastChecks.main` covers `instance-of`/`check-cast` incl. interfaces and a caught `ClassCastException` |

Milestone 5 adds the class hierarchy and the first real launch path:
class defs parse `interfaces_off`; `invoke-virtual`/`invoke-interface`
resolve through the receiver's superclass chain (overrides win);
`invoke-super` starts at the calling class's superclass;
`instance-of` is real and `check-cast` throws a catchable
`ClassCastException`; binary AXML manifests yield the package and the
MAIN/LAUNCHER activity; and an Activity-subclass launcher is
instantiated with `onCreate(Bundle)` dispatched virtually, with a
minimal real view surface (`TextView` text, `ViewGroup.addView`,
`Activity.setContentView` rendering to the canvas text path).

Stubbed at milestone 5, honestly: `setContentView(int)` (no XML
layout inflation), `findViewById` (returned null) and click delivery
(listener recorded, never invoked) — all three were implemented for
real in milestone 7 (top of this page). Still stubbed: `Bundle`
contents and cosmetic view setters. Interface default methods are
not modelled.

## Requirements for a fixture APK

- One `classes.dex` (no multidex)
- No JNI / `.so` libraries
- Entry: a launcher activity (binary AXML manifest with MAIN/LAUNCHER) that is an `Activity` subclass with `onCreate(Bundle)`, or a static `main` / no-arg `onCreate` on a findable class
- Uses only MVP Dalvik opcodes listed in `OPCODE_MVP.md`
- Framework calls limited to stubbed HLE methods (`Log`, `println`, the view surface — `TextView`/`Button`/`EditText`/`LinearLayout`/`ViewGroup`, `Activity.setContentView` in both overloads, `findViewById`, click listeners — and the `java.lang` string family: `String`, `StringBuilder`/`StringBuffer`, `CharSequence`); XML layouts are inflated from `resources.arsc` + compiled `res/layout/*.xml`

## Not supported

- Play Store apps in general
- Multidex, Google Play Services, Binder-heavy apps
- Full ART JIT/AOT, SurfaceFlinger, zygote
