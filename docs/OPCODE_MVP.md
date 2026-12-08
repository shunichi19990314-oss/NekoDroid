# DEX opcode MVP checklist

Implement these first (needed for `testdata/hello.apk`):

- [x] `nop` (0x00)
- [x] `move` / `move-object` family (0x01–0x09 subset used)
- [x] `move-result` / `move-result-object` (0x0a–0x0c)
- [x] `const/4` `const/16` `const` `const-string` (0x12–0x1a)
- [x] `return-void` `return` `return-object` (0x0e–0x11)
- [x] `goto` (0x28)
- [x] `if-eq` / `if-ne` / `if-eqz` / `if-nez` / `if-lt`…`if-le` (0x32–0x39)
- [x] `new-instance` (0x22)
- [x] `invoke-virtual` `invoke-direct` `invoke-static` (0x6e–0x71)
- [x] `iget` / `iput` object variants (0x52–0x5b subset)

Session 55 additions:

- [x] `check-cast` (0x1f)
- [x] `array-length` (0x21) / `new-array` (0x23)
- [x] `aget` / `aput` (0x44 / 0x4b)
- [x] `add-int` / `sub-int` / `mul-int` (+ `/2addr`) (0x90–0x92, 0xb0–0xb2)

Fork milestone 1 additions (full integer arithmetic + real field access):

- [x] `div-int` / `rem-int` / `and-int` / `or-int` / `xor-int` / `shl-int` / `shr-int` / `ushr-int` (+ `/2addr`) (0x93–0x9a, 0xb3–0xba) — shift distances masked to 5 bits; `/ by zero` halts the VM like an uncaught `ArithmeticException`
- [x] `neg-int` / `not-int` / `int-to-byte` / `int-to-char` / `int-to-short` (0x7b–0x7c, 0x8d–0x8f)
- [x] `add-int/lit16` family incl. `rsub-int` (0xd0–0xd7)
- [x] `add-int/lit8` family incl. `rsub-int/lit8` and shift-by-literal (0xd8–0xe2)
- [x] `if-ltz` / `if-gez` / `if-gtz` / `if-lez` (0x3a–0x3d), `goto/32` (0x2a)
- [x] Real instance fields: `iget` / `iput` in all int-family variants (0x52–0x57, 0x59–0x5e) backed by per-object field storage (previously `iget-object` returned null and `iput-object` was a no-op)
- [x] Real static fields: `sget` / `sput` in all int-family variants (0x60–0x65, 0x67–0x6c) backed by a static field table (`System.out` still resolves to an HLE `PrintStream`)

Covered end-to-end by the `ops` fixture DEX (`build_ops_dex`): lit-arith chain, field round-trips, and a counted loop print `164, 78, 15, 10`.

Fork milestone 2 additions (java.lang string HLE — no new opcodes, but the
invoke targets real code hits most):

- [x] `java.lang.StringBuilder` / `StringBuffer`: `<init>` (empty / String / CharSequence / capacity), `append` for String, Object, CharSequence, StringBuilder/StringBuffer, int, boolean, char, long, float, double, and `char[]` overloads (append returns `this`), `toString`, `length`, `charAt`. Backed by a real mutable buffer object in the HLE host.
- [x] `java.lang.String`: `<init>` (empty / String / CharSequence / `char[]`) converting the fresh instance into a real String, `length`, `isEmpty`, `charAt`, `equals`, `hashCode` (real Java algorithm), `concat`, `substring(int)` / `substring(int, int)`, `toString`, and `valueOf` for int, boolean, char, long, float, double, Object, and `char[]`. String indexing follows Java UTF-16 code-unit semantics.
- [x] `java.lang.CharSequence` interface dispatch (`length`, `charAt`, `subSequence`, `toString`) on String/builder receivers.
- [x] `PrintStream.print`/`println` (and the `Lnekodroid/Hle;` equivalents) now format every overload by proto — `println(int)` prints the number instead of `<null>`, `println(Object)` prints builder contents, `println()` prints an empty line. `android.util.Log` also resolves builder messages.

Covered end-to-end by the `strings` fixture DEX (`build_strings_dex`): a StringBuilder append chain plus equals/length/substring/valueOf print `Hello, count=42, 1, 15, Hello, 7`.

Fork milestone 3 additions (wide values in the VM core + object/wide arrays):

- [x] `Value::Wide(i64)`: a real 64-bit value stored in the low register of a pair (high register holds a placeholder). `push_frame` now walks a slot cursor so wide arguments occupy two frame slots — previously every parameter after a `long`/`double` landed one register off.
- [x] `const-wide/16` / `const-wide/32` / `const-wide` (0x16–0x18), `move-wide` family (0x04–0x06), `move-result-wide` (0x0b), `return-wide` (0x10)
- [x] Long arithmetic: `add`/`sub`/`mul`/`div`/`rem`/`and`/`or`/`xor-long` (0x9b–0xa2) and `/2addr` forms (0xbb–0xc2); `shl`/`shr`/`ushr-long` (0xa3–0xa5, 0xc3–0xc5) with the distance in a plain int register masked to 6 bits; `neg-long` / `not-long` (0x7d–0x7e); `cmp-long` (0x31 — renumbered in milestone 4; it was wrongly listed as 0xaa, which is `rem-float`). Division by zero raises an `ArithmeticException` (catchable since milestone 4); `MIN / -1` wraps.
- [x] Conversions: `int-to-long` / `long-to-int` plus the full float/double bridge (0x81–0x8c) — doubles ride the same 64-bit storage as bit patterns. Full double *arithmetic* (`add-double` etc.) is still unimplemented.
- [x] `iget-wide` / `iput-wide` / `sget-wide` / `sput-wide`, backed by the real field storage.
- [x] Arrays: `aget-wide` / `aput-wide` (0x45 / 0x4c), `aget-object` / `aput-object` (0x46 / 0x4d), sub-int `aget-*` / `aput-*` variants with load-time narrowing (0x47–0x51), `filled-new-array` (0x24) and `filled-new-array/range` (0x25) for both narrow and wide element types, and `fill-array-data` (0x26) with payload parsing for element widths 1/2/4/8. `new-array` on reference-component types now null-fills its elements.
- [x] **Field opcode renumbering (bug fix)**: milestones 1–2 skipped the `*-wide` slot in the iget/iput/sget/sput families, shifting boolean/byte/char/short one position low versus the Dalvik spec (0x53 decoded as `iget-boolean`; it is really `iget-wide`). All four families now match the official table, with the wide variants implemented. Object variants were already correct.

Covered end-to-end by the `wide` fixture DEX (`build_wide_dex`): a long accumulator above 2^32 round-trips through a DEX method via `return-wide`, `fill-array-data` arrays sum in a loop, and an object array reads back — printing `14999999921, 150, 7, 5000000007, beta, 2`.

Fork milestone 4 additions (exceptions, switches, invoke-range, float/double arithmetic):

- [x] **Exception machinery**: the DEX parser now reads `code_item` try tables and the encoded catch handler lists (typed + catch-all handlers). `throw` (0x27) and `move-exception` (0x0d) are implemented. Dispatch searches the current frame's handlers at the faulting pc (typed match walks the superclass chain — DEX `super_class_idx` for classes in the DEX plus a built-in parent table for the `java.lang` exception hierarchy; interfaces were not modelled at this milestone — they are since milestone 5), then the catch-all; on a miss the frame pops and the search retries in the caller at the invoke pc; an exception escaping the entry method halts with `Uncaught exception: <class>: <message>`.
- [x] **Real exception objects** (`HleObject::Exception { class, message }`): VM faults raise them — `ArithmeticException` (int/long div/rem by zero), `ArrayIndexOutOfBoundsException` (`aget`/`aput` out of range), `NullPointerException` (field/array access on null, `array-length` on null, `throw` of null), and `StringIndexOutOfBoundsException` for `String`/`StringBuilder`/`CharSequence` `charAt`/`substring`/`subSequence` out of range (replacing milestone 2's lenient clamping; HLE methods raise through a `pending_throw` channel the interpreter drains after each invoke). `Throwable.getMessage()`/`toString()` work, and `new`+`<init>` on the well-known `java.lang` throwable classes produces real exception objects carrying the message argument.
- [x] `packed-switch` (0x2b) / `sparse-switch` (0x2c) with payload parsing (same 31t + payload pattern as `fill-array-data`).
- [x] `invoke-virtual/range`, `invoke-super/range`, `invoke-direct/range`, `invoke-static/range`, `invoke-interface/range` (0x74–0x78, 3rc decode) on top of the milestone-3 wide-aware argument collection.
- [x] Float arithmetic: `add`/`sub`/`mul`/`div`/`rem-float` (0xa6–0xaa) + `/2addr` (0xc6–0xca) on raw register bits, and `cmpl-float` / `cmpg-float` (0x2d–0x2e) with correct NaN bias. Double arithmetic: `add`/`sub`/`mul`/`div`/`rem-double` (0xab–0xaf) + `/2addr` (0xcb–0xcf) on the wide bit patterns, and `cmpl-double` / `cmpg-double` (0x2f–0x30). Float/double division by zero yields ±Infinity/NaN, never a throw.
- [x] **Compare opcode renumbering (bug fix)**: `cmp-long` was 0xaa following upstream, but 0xaa is `rem-float`; the whole compare family lives at 0x2d–0x31 (`cmpl-float` 0x2d, `cmpg-float` 0x2e, `cmpl-double` 0x2f, `cmpg-double` 0x30, `cmp-long` 0x31). Same class of bug as the milestone-3 field renumbering; cross-checked against upstream's own apkrt VM.

Covered end-to-end by the `exceptions` fixture DEX (`build_exceptions_dex`): a try/catch div-by-zero prints the caught `ArithmeticException` message, packed- and sparse-switches dispatch, a double sum prints, an `invoke-static/range` sums six arguments, and an exception propagates from a callee into the caller's handler — printing `/ by zero, 200, 700, 3.75, 21, 55`. A separate `boom()` method verifies the uncaught halt report.

Fork milestone 5 additions (real class hierarchy, virtual dispatch, first Activity launch path):

- [x] **Class model**: class defs now parse `interfaces_off` type lists (`ClassDef.interfaces`). The hierarchy view combines DEX class defs with a built-in parent/interface table extended to the Android framework chain (`Activity` → `ContextThemeWrapper` → `ContextWrapper` → `Context` → `Object`; `View`/`ViewGroup`/`TextView`/`Button`/`LinearLayout`; `Bundle`) and the well-known `java.lang` interfaces (`String` implements `CharSequence`/`Serializable`/`Comparable`, …). `class_is_a` consults interfaces, so interface-typed catch handlers and type checks work.
- [x] **Virtual dispatch**: `invoke-virtual` / `invoke-interface` (and `/range` forms) resolve against the receiver's runtime class, walking the superclass chain matching name + prototype — overrides win, and methods defined only on a base class are found on subclass instances. A null receiver raises `NullPointerException`. `invoke-super` starts resolution at the superclass of the calling class (anchored on the executing frame's method class — the resolved defining class when the method was itself dispatched, otherwise the reference class; documented approximation). `invoke-direct` / `invoke-static` keep exact method-idx resolution. HLE dispatch for `java`/`android` stub classes still runs first. Interface *default* methods are not modelled: an interface method with no implementation on the receiver's class chain falls through to the stub-success path.
- [x] `instance-of` (0x20, 22c): real implementation on the hierarchy — null → 0; arrays are instances of `Object`/`Cloneable`/`Serializable` only (the heap does not record array component types, so array-to-array checks answer 0 — documented limit).
- [x] `check-cast` (0x1f) is no longer a soft no-op: a failed check raises a catchable `ClassCastException` ("<src> cannot be cast to <dst>") through the milestone-4 machinery.
- [x] **Binary AXML**: `AndroidManifest.xml` is parsed for real (string pool — UTF-16 and UTF-8 — plus a start/end-element chunk walk): package name, and the activity carrying a MAIN/LAUNCHER intent-filter, resolved to a DEX descriptor. The text-manifest fixture format still works.
- [x] **Activity launch path**: when the manifest's launcher activity is an `android.app.Activity` subclass in the DEX, `AppRuntime::launch` instantiates it and calls `onCreate(android.os.Bundle)` (a stub Bundle object) through the new virtual dispatch, logging logcat-style lines (package, activity, onCreate). Minimal real view surface in the HLE host (`HleObject::View`): `TextView.setText`/`getText`, `ViewGroup.addView`, `getChildCount`/`getChildAt` keep real state; `Activity.setContentView(View)` stores the view tree and renders its text (depth-first) to the canvas/VRAM text path. Stubbed: `setContentView(int)` (no XML layout inflation), `setOnClickListener` (listener recorded, never invoked — no event loop), `Bundle` getters, cosmetic view setters (`setOrientation`, `setVisibility`, …) as no-ops.

Covered end-to-end by the `activity` fixture (`build_activity_dex` / `build_activity_apk`, whose manifest is real binary AXML written by a fixture builder): `MainActivity extends BaseActivity extends Activity` overrides `onCreate` and `title()`; onCreate composes a StringBuilder string from the override (`main-title`) and a base-only method (`from-base`), sets it on a TextView inside a LinearLayout, and calls `setContentView` — the rendered canvas text is `Activity: main-title / from-base`. A `CastChecks.main` in the same DEX prints instance-of results `1, 1, 0, 1, 1, 0` (including a DEX-declared interface match and the null case) and catches the `ClassCastException` from a bad check-cast, printing `cast-caught, done`. The DexBuilder now emits true virtual methods, interface type lists, and class access flags.

Fork milestone 6 additions (a real Android-SDK-built APK, end to end):

- [x] **Real-toolchain proof**: `testdata/real-hello.apk` is compiled from Java sources (`examples/real-hello/`) with Temurin JDK 21 + Android SDK build-tools 35.0.0 (aapt2 → javac → d8 → zipalign → apksigner) and runs through the launch path in the Rust test `real_sdk_apk_launches_and_renders`: binary-AXML manifest → launcher `MainActivity` → constructor → `onCreate` → `setContentView`, rendering `Real APK: sum=14999999921 caught=/ by zero` and `Tap me`.
- [x] **DEX constructors execute (bug fix)**: the HLE host stubs every `<init>`, and that stub ran *before* DEX resolution, so constructors of classes defined in the APK (app classes, bundled libraries) never executed — field initializers silently did not run. An `invoke-direct`/`invoke-direct/range` `<init>` with an exact DEX hit now runs in the VM; framework constructors (never present in an app DEX) keep hitting the HLE stub. The real APK proves it: its `long` field initializer lives in `<init>`, and the expected sum only appears when the constructor runs.
- [x] **Activity instantiation runs `<init>`**: `AppRuntime`'s launch path now executes the activity class's own no-arg `<init>` to completion before dispatching `onCreate`, as Android does; a constructor fault stops the launch instead of being papered over.
- [x] **Web UI wiring**: new wasm exports (`hle_load_apk`, `hle_launch_apk`, `hle_apk_info`, `hle_logs`, `hle_content_text`) drive the fork's `AppRuntime` from the page: loading an APK prefers the HLE launch path and shows the logcat-style launch log plus the rendered content-view text in the phone stage; the upstream apkrt player remains the fallback (and the only path when the HLE loader rejects the APK).

Still missing (milestone 7 candidates): multidex (`classes2.dex`…), `invoke-custom` (lambdas / Java 9+ invokedynamic string concat — the real-hello sources were compiled at `-source 8` to stay on `StringBuilder` concat, the one source-level avoidance, documented in `examples/real-hello/README.md`), `<clinit>` execution (static initializers with non-constant expressions; compile-time constants are inlined by javac and unaffected), XML layout inflation (`setContentView(int)`, `findViewById` returning real views), click/event delivery to the recorded `OnClickListener`s, interface default methods, array component-type tracking for `instance-of`/`check-cast`, `monitor-enter`/`exit`, and the broader framework surface (`Intent`, resources/`getString`, `Bundle` contents) real apps touch in `onCreate`.

Unimplemented opcodes log op+pc and halt the VM cleanly.
