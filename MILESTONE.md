# Fork milestones

This fork of [nishal21/NekoDroid](https://github.com/nishal21/NekoDroid)
(MIT) is developed by **shunichi19990314-oss** with one goal: **push the
technology for running Android APKs directly in the browser** — no server,
no remote VM, everything client-side in WebAssembly.

Upstream attribution and the MIT license in [LICENSE](LICENSE) are
unchanged; upstream work is credited in the README.

## Milestone 1 — full integer arithmetic + real field access

The DEX HLE runner previously implemented only `add`/`sub`/`mul` on ints,
and instance/static field access was stubbed (`iget-object` always returned
null, `iput-object` was a no-op, statics were faked). Almost any real DEX
method uses literal arithmetic and object fields, so both were hard walls.

Implemented (see `docs/OPCODE_MVP.md` for the full checklist):

- **Integer arithmetic, complete**: `div`/`rem`/`and`/`or`/`xor`/`shl`/
  `shr`/`ushr` in 23x and `/2addr` forms, `neg-int`, `not-int`,
  `int-to-byte`/`char`/`short`. Shift distances are masked to 5 bits;
  division by zero halts the VM like an uncaught `ArithmeticException`.
- **Literal arithmetic**: the whole `*/lit16` family (0xd0–0xd7, including
  `rsub-int`) and `*/lit8` family (0xd8–0xe2, including shift-by-literal) —
  the forms compilers actually emit for counters, increments, and small
  constants.
- **Branches**: `if-ltz`/`if-gez`/`if-gtz`/`if-lez` and `goto/32`.
- **Real fields**: `iget`/`iput` and `sget`/`sput` in every int-family
  variant, backed by per-object field storage in the HLE host and a static
  field table, with correct sub-int narrowing on loads (boolean masks to
  0/1, byte/short sign-extend, char zero-extends). `System.out` still
  resolves to the HLE `PrintStream`.

Tests: `cargo test --lib` went from **179 → 185 passing**, including a new
end-to-end fixture DEX (`build_ops_dex`) whose `main` prints
`164, 78, 15, 10` by chaining lit-arithmetic, field round-trips, and a
counted loop. The fixture builder (`DexBuilder`) also learned to emit
`field_ids` and class field lists. Web build (`npm run build`) passes, and
the live demo is deployed from this fork via GitHub Pages.

## Milestone 2 — java.lang string HLE (StringBuilder + String)

With arithmetic and fields real, the next wall for real APK entry points
was strings: virtually every `main`/`onCreate` builds UI text and log
lines with `StringBuilder` append chains, and the HLE had neither a
builder object nor any `String` methods — and `PrintStream.println`
printed `<null>` for every non-String overload.

Implemented (see `docs/OPCODE_MVP.md` for the full list):

- **`java.lang.StringBuilder` / `StringBuffer`** backed by a real mutable
  buffer object in the HLE host: `<init>` (empty / String / CharSequence /
  capacity), the full `append` overload set (String, Object, CharSequence,
  StringBuilder/StringBuffer, int, boolean, char, long, float, double,
  `char[]` — append returns `this`, so chains work), `toString`,
  `length`, `charAt`.
- **`java.lang.String`**: constructors that convert the fresh instance
  into a real String, `length`, `isEmpty`, `charAt`, `equals`, `hashCode`
  (the real Java algorithm), `concat`, `substring` (both forms),
  `toString`, and `valueOf` for int, boolean, char, long, float, double,
  Object, and `char[]`. Indexing follows Java UTF-16 code-unit semantics.
- **`java.lang.CharSequence`** interface dispatch on string-like
  receivers (`length`, `charAt`, `subSequence`, `toString`).
- **`PrintStream.print`/`println`** now format every overload by proto
  (ints print as numbers, builders as their contents, `println()` as an
  empty line); `android.util.Log` resolves builder messages too.
- Wide note: the VM still has no 64-bit `Value`, but HLE entry points
  that take a `long`/`double` parameter (`append`, `String.valueOf`,
  `println`) reassemble the (lo, hi) register pair at the HLE boundary,
  so those overloads produce correct values today.

Tests: `cargo test --lib` went from **185 → 196 passing**, including a
new end-to-end fixture DEX (`build_strings_dex`) whose `main` builds
`"Hello, count=42"` via an append chain and prints
`Hello, count=42, 1, 15, Hello, 7` (built string, equals, length,
substring, valueOf). Web build (`npm run build`) passes.

## Milestone 3 — wide values + arrays in the VM core

Milestone 2's HLE could *print* longs, but DEX code still could not
carry one: there was no 64-bit `Value`, `move-wide`/`return-wide` did
not exist, and object arrays were only reachable through the generic
int `aget`/`aput`. Real methods hit all three within a few
instructions.

Implemented (see `docs/OPCODE_MVP.md` for the full checklist):

- **`Value::Wide(i64)`** stored in the low register of a pair (the high
  register holds a placeholder `Int(0)`); `reg_wide` also reassembles a
  raw (lo, hi) pair as a fallback. `push_frame` now walks a slot
  cursor: a wide argument consumes two frame slots, fixing the
  misalignment of every parameter after a `long`/`double` in
  DEX-to-DEX calls. The HLE boundary still speaks register words —
  `do_invoke` collapses listed pairs into logical args and re-expands
  wides into (lo, hi) for `try_invoke`, so milestone 2's HLE formatting
  is untouched.
- **Wide opcodes**: `const-wide/16` / `const-wide/32` / `const-wide`,
  `move-wide` (+ `/from16`, `/16`), `move-result-wide`, `return-wide`.
- **Long arithmetic**: add/sub/mul/div/rem/and/or/xor in 23x and
  `/2addr` forms, shl/shr/ushr with the distance in an int register
  masked to 6 bits, `neg-long`, `not-long`, and `cmp-long`. Division
  by zero halts like an uncaught `ArithmeticException`.
- **Conversions**: `int-to-long` / `long-to-int` and the full
  float/double bridge (`int/long/float/double-to-*`, 0x81–0x8c) plus
  `neg-float` / `neg-double`. Doubles ride the wide storage as bit
  patterns; double *arithmetic* is deferred.
- **Wide fields**: `iget-wide` / `iput-wide` / `sget-wide` /
  `sput-wide` on the real field storage.
- **Arrays**: `aget-wide` / `aput-wide`, `aget-object` / `aput-object`,
  sub-int `aget-*`/`aput-*` with load-time narrowing,
  `filled-new-array` and `filled-new-array/range` (narrow and wide
  element types), and `fill-array-data` with payload parsing for
  element widths 1/2/4/8. `new-array` null-fills reference arrays.
- **Bug fix — field opcode numbering**: the iget/iput/sget/sput
  families skipped the `*-wide` slot, so boolean/byte/char/short were
  numbered one low versus the Dalvik spec (0x53 decoded as
  `iget-boolean`; it is really `iget-wide`). All four families now
  match the official table. Object variants were already correct, and
  the one decode test that encoded the wrong number was updated.

Tests: `cargo test --lib` went from **196 → 201 passing**, including a
new end-to-end fixture DEX (`build_wide_dex`) whose `main` runs a long
accumulator (5,000,000,007) through a DEX method via `return-wide`,
sums `fill-array-data` int and long arrays in loops, and reads back a
`filled-new-array` string array, printing
`14999999921, 150, 7, 5000000007, beta, 2`. Web build
(`npm run build`) passes.

## Milestone 4 — exceptions, switches, invoke-range, float/double arithmetic

Milestone 3's VM could compute, but it could not *fail* the way real
code fails: every fault halted the VM, `switch` statements (which
compilers emit for `switch` on ints and for string/enum switches after
desugaring) had no opcodes, methods with more than five argument words
could not be called, and `double` values could be converted but never
added. Ordinary DEX hits all four quickly.

Implemented (see `docs/OPCODE_MVP.md` for the full checklist):

- **Exception machinery**: the DEX parser now reads `code_item` try
  tables and the encoded catch handler lists (typed + catch-all).
  `throw` (0x27) and `move-exception` (0x0d) execute for real. Dispatch
  searches the faulting frame's handlers at the faulting pc — a frame
  records the invoke pc that created it, so when a callee's exception
  propagates, the caller's lookup runs at the invoke instruction —
  and unwinds frame by frame; an exception escaping the entry method
  halts with `Uncaught exception: <class>: <message>` instead of a
  generic fault. Typed matching walks the superclass chain: DEX
  `super_class_idx` for classes defined in the DEX, plus a built-in
  parent table for the `java.lang` hierarchy (those classes are not in
  the DEX). Interfaces are not modelled, so interface-typed handlers
  never match — the honest limit of the current class model.
- **Real exception objects** (`HleObject::Exception { class, message }`):
  `ArithmeticException` on int/long div/rem by zero,
  `ArrayIndexOutOfBoundsException` on `aget`/`aput` out of range,
  `NullPointerException` on field/array access through a null ref
  (and on `throw` of null), `StringIndexOutOfBoundsException` for
  `String`/`StringBuilder`/`CharSequence` index faults — the last
  replaces milestone 2's lenient clamping, with HLE methods raising
  through a `pending_throw` slot the interpreter drains after each
  invoke. `Throwable.getMessage()`/`toString()` answer from these
  objects, and `new` + `<init>(String)` on the well-known throwable
  classes produces a real exception object carrying its message.
- **Switches**: `packed-switch` (0x2b) and `sparse-switch` (0x2c) with
  payload parsing, reusing the milestone-3 31t payload pattern.
- **invoke-range**: all five `invoke-*/range` forms (0x74–0x78, 3rc)
  share the milestone-3 wide-aware argument collection.
- **Float/double arithmetic**: `add`/`sub`/`mul`/`div`/`rem` for float
  (0xa6–0xaa + `/2addr`) and double (0xab–0xaf + `/2addr`, on the wide
  bit patterns), plus `cmpl`/`cmpg` for both with correct NaN bias.
  Float division by zero yields ±Infinity/NaN, never a throw.
- **Bug fix — compare opcode numbering**: `cmp-long` sat at 0xaa
  following upstream, but 0xaa is `rem-float`; the compare family
  lives at 0x2d–0x31. Same class of bug as milestone 3's field
  renumbering; the correction was cross-checked against upstream's
  own apkrt VM, which numbers them correctly. No fixture used the old
  value, so nothing regressed.

Tests: `cargo test --lib` went from **201 → 208 passing**, including a
new end-to-end fixture DEX (`build_exceptions_dex`, whose builder
learned to emit try/catch tables) printing
`/ by zero, 200, 700, 3.75, 21, 55` — caught `getMessage()`,
packed-switch, sparse-switch, double addition, an
`invoke-static/range` sum, and a callee-to-caller propagated catch —
plus a `boom()` method proving the uncaught halt report. Web build
(`npm run build`) passes.

## Fork milestone 5 — class hierarchy, virtual dispatch, first Activity launch path

Goal: the step from "fixtures that call `main`" toward "ordinary APKs
have a launcher Activity" — a real class model, real dispatch, and a
minimal but honest Activity launch.

- **Class model**: DEX class defs parse `interfaces_off` type lists.
  The hierarchy view (`class_is_a`) combines DEX defs with a built-in
  table extended to the Android framework chain (`Activity` →
  `ContextThemeWrapper` → `ContextWrapper` → `Context` → `Object`;
  the view/widget classes; `Bundle`) and well-known interfaces
  (`String` implements `CharSequence`/`Serializable`/`Comparable`).
  Interface-typed catch handlers and type checks now match.
- **Virtual dispatch**: `invoke-virtual` / `invoke-interface` (and
  `/range`) resolve by name + prototype starting at the receiver's
  runtime class, walking superclasses — overrides win, base-only
  methods are found on subclass instances, and a null receiver raises
  `NullPointerException`. `invoke-super` starts at the superclass of
  the calling class, anchored on the executing frame's method class
  (the resolved defining class when the method was itself dispatched;
  the reference class otherwise — a documented approximation).
  `invoke-direct` / `invoke-static` keep exact resolution, and HLE
  dispatch for stub classes still runs first. Interface *default*
  methods are not modelled.
- **`instance-of` / `check-cast`**: `instance-of` (0x20) is real on
  the hierarchy (null → 0; arrays count as `Object`/`Cloneable`/
  `Serializable` only — array component types are not tracked, so
  array-to-array checks answer 0). `check-cast` (0x1f) raises a
  catchable `ClassCastException` on failure instead of the old soft
  no-op.
- **Binary AXML**: `AndroidManifest.xml` is parsed for real (UTF-16 /
  UTF-8 string pool + element chunk walk): package name and the
  MAIN/LAUNCHER activity, resolved to a DEX descriptor. The fixture
  text-manifest format still works, and the ASCII scan remains as a
  fallback for unusual files.
- **Activity launch path**: `AppRuntime::launch` prefers the launch
  path when the manifest's launcher activity is an `Activity`
  subclass in the DEX: instantiate it, call `onCreate(Bundle)` (stub
  Bundle object) through the new virtual dispatch, and log
  logcat-style lines. The HLE host gained a real view object
  (`HleObject::View`): `TextView.setText`/`getText`,
  `ViewGroup.addView`, `getChildCount`/`getChildAt` keep state, and
  `Activity.setContentView(View)` stores the tree and renders its
  text depth-first to the canvas/VRAM text path. **Stubbed**:
  `setContentView(int)` (no layout inflation), `findViewById`
  (null), `setOnClickListener` (recorded, never invoked — no event
  loop), `Bundle` contents, cosmetic view setters.

Tests: `cargo test --lib` went from **208 → 211 passing**. The new
fixture (`build_activity_dex` / `build_activity_apk`; the DexBuilder
learned true virtual methods, interface lists, and class access
flags, plus a binary-AXML writer) proves the chain end to end:
`MainActivity.onCreate` — dispatched to the subclass override, not a
stub — composes `Activity: main-title / from-base` (`main-title` from
the override, `from-base` from a base-only method), and that exact
string lands in the view tree and the canvas text. A `CastChecks`
class in the same DEX prints instance-of results `1, 1, 0, 1, 1, 0`
and catches the bad check-cast's `ClassCastException`. Web build
(`npm run build`) passes.

### Next (milestone 6 candidates)

- **The end-to-end proof**: compile a hello-world APK with the real
  Android SDK (aapt2/d8) and run it through this path — expect to fix
  whatever the real toolchain emits that the hand-built fixtures
  don't (multidex, resource references, `R` classes, desugared
  lambdas / `invoke-custom`, string switches, …).
- Multidex (`classes2.dex`, …) in the APK loader.
- XML layout inflation for `setContentView(int)` + `findViewById`,
  and a click path that actually delivers `OnClickListener` events.
- Interface default methods; array component-type tracking for
  `instance-of` / `check-cast`; `monitor-enter`/`exit`.

## Fork milestone 6 — a real Android-SDK-built APK, end to end

Goal: stop proving the VM against hand-built fixture DEX and run an
APK produced by the **real Android toolchain**.

- **Toolchain** (installed under the home directory; no system
  packages): Temurin JDK **21.0.13.1** (`~/jdk`) and Android SDK
  **build-tools 35.0.0** + **platform android-35** (`~/android-sdk`).
  sdkmanager could not traverse this VM's authenticated egress proxy
  (its Java HTTP client fails the proxy tunnel), so the SDK packages
  were downloaded as zips from dl.google.com and laid out by hand —
  the tools themselves (aapt2 2.19, D8 8.6.2-dev, apksigner 0.9) are
  the genuine article.
- **The app** (`examples/real-hello/`, build script included):
  `MainActivity extends Activity`, no AndroidX, no XML layouts.
  Pipeline: aapt2 compile/link (generates `R.java`) → javac → d8 →
  zipalign → apksigner with a generated debug key. The signed APK
  (12,715 bytes, 4 classes incl. `MainActivity$1` and the `R`
  classes) is committed as `testdata/real-hello.apk`.
- **What it exercises**: a `long` field initializer in `<init>`,
  wide arithmetic (`5000000007*3-100`), a real try/catch of
  `ArithmeticException` (`/ by zero`), a `StringBuilder` chain,
  `invoke-super` to `Activity.onCreate`, an anonymous
  `View.OnClickListener`, and a `LinearLayout`/`TextView`/`Button`
  tree through `setContentView`. The Rust test
  `real_sdk_apk_launches_and_renders` asserts the package, the
  launcher activity from the binary-AXML manifest, a clean halt, and
  the exact rendered text
  `Real APK: sum=14999999921 caught=/ by zero` / `Tap me`.
- **VM gaps the real APK exposed — both fixed in the VM**:
  1. *Every* `<init>` was stubbed by the HLE before DEX resolution,
     so app/library constructors never ran and field initializers
     silently did nothing. An exact DEX hit for `invoke-direct
     <init>` now executes in the VM (framework constructors are
     never in an app DEX, so the HLE stub still serves them).
  2. The launch path instantiated the Activity without running its
     constructor. It now runs the class's own no-arg `<init>` to
     completion before `onCreate`, and a constructor fault stops
     the launch. The test's expected sum is only correct because
     the constructor ran — the fix is load-bearing, not cosmetic.
- **Notably absent** from the real DEX, so nothing to fix: no
  `invoke-custom`/`invoke-polymorphic` (javac was run at
  `-source 8`, so string concat is `StringBuilder` and the listener
  is an anonymous class, not a lambda — the one documented
  source-level avoidance, see `examples/real-hello/README.md`), no
  `<clinit>` (the app's only statics are compile-time constants,
  which javac inlines; the `R` classes carry their values in the
  DEX `static_values` array and are never read at runtime), single
  dex. Multidex therefore remains unimplemented — the loader reads
  `classes.dex` only and ignores any further dex files rather than
  choking on the APK.
- **Web UI**: the fork's `AppRuntime` is wired into the demo
  (`hle_load_apk` / `hle_launch_apk` / `hle_apk_info` / `hle_logs` /
  `hle_content_text`). Loading an APK now prefers the HLE launch
  path — the phone stage shows the rendered content-view text and
  the logcat pane shows the launch trace — with the upstream apkrt
  player kept intact as fallback.

Tests: `cargo test --lib` went from **211 → 212 passing** (the new
real-APK end-to-end test). Web build (`npm run build`) passes.

## Fork milestone 7 — resources, layout inflation, click delivery

Goal: close the three framework gaps milestone 6 left stubbed —
`setContentView(int)`, `findViewById`, and click delivery — and prove
them with a second real-toolchain APK whose UI comes from XML.

- **resources.arsc reader** (`src/android/res.rs`): the APK loader
  now extracts `resources.arsc` plus the compiled `res/**.xml` files,
  and the table is parsed with the crate's **existing**
  `apkrt::arsc::ResTable` / `apkrt::binxml` parsers — the HLE runner
  reuses the upstream apkrt player's resource code rather than
  duplicating it. Resolves ID → (type, entry name), ID → string
  (following `@string` reference chains), and ID → layout file.
- **Layout inflation**: `setContentView(int)` inflates the compiled
  layout into a real view tree. Real tags: `LinearLayout`,
  `FrameLayout`, `RelativeLayout`, `ScrollView`, `ListView`, `View`,
  `ViewGroup`, `TextView`, `Button`, `EditText`, `ImageView`, and
  fully-qualified custom view classes (kept as their real
  descriptor). Real attributes: `android:id` (the reference value
  *is* the resource ID) and `android:text` (literal, pool string, or
  `@string/…`). Parsed but deliberately not modelled:
  `layout_width`/`layout_height`/`layout_weight`/margins,
  `orientation`, `hint`, `gravity`, padding — there is no layout
  engine, rendering is text-only. TextView-family views default to
  the real Android text `""` when the layout sets none.
- **findViewById**: views carry their resource ID
  (`HleObject::View.id`; `View.setId`/`getId` real too).
  `Activity.findViewById` and `View.findViewById` search the tree
  depth-first and return the actual view object. Matching is integer
  equality — the `R.id.…` constant javac inlines and the layout's
  `android:id` reference are the same integer from the same aapt2
  link, so no name table is needed at runtime.
- **Click delivery**: `AppRuntime::click(view_id)` locates the view
  (exact ID; `-1`/`View.NO_ID` falls back to the first view with a
  listener, since programmatic views have no IDs to click by) and
  dispatches the recorded listener's `onClick(View)` through the
  milestone-5 virtual dispatch into DEX code, then re-renders.
  Wasm exports `hle_click` / `hle_set_text` (simulated typing) and a
  "Tap button" control in the web demo drive it.
- **One dispatch gap the real DEX exposed**: `editText.getText()
  .toString()` compiles to `invoke-virtual Ljava/lang/Object;
  .toString` on the string the HLE `getText` returns — a static type
  the class-exact string branches never matched. `toString` /
  `length` / `charAt` / `subSequence` now also dispatch on the
  receiver's runtime string content, which covers `Editable`,
  `Object`, and any other declared type over a string object.
- **The second real APK** (`examples/real-layout/` →
  `testdata/real-layout.apk`, 12,780 bytes, same pipeline):
  `LinearLayout` + `TextView`/`EditText`/`Button` in
  `res/layout/main.xml` with `@+id/…` and `@string/…`;
  `setContentView(R.layout.main)`, `findViewById` × 3, and a click
  listener that greets with the typed name. The new test
  `real_layout_apk_inflates_and_greets` asserts the full arc —
  launch renders `Enter your name` / `Greet`; typing `Neko` +
  click → title `Hello, Neko!`, content `Hello, Neko!\nNeko\nGreet`.
  The milestone-6 test was extended in place: real-hello's
  programmatic Button receives `click(-1)` and its TextView becomes
  `Tapped!` (content `Tapped!\nTap me`).

Tests: `cargo test --lib` went from **212 → 213 passing** (one new
end-to-end test, one extended). Web build (`npm run build`) passes;
the deployed JS contains `hle_click`.

### Next (milestone 8 candidates)

- `invoke-custom` for lambdas / Java 9+ string concat — the last
  source-level avoidance in both real APKs (both are compiled at
  `-source 8`); ordinary APKs built with default settings hit this
  immediately, so it is probably next.
- `<clinit>` execution: static initializers with non-constant
  expressions (library code does this constantly; `R`-class
  constants are inlined and unaffected).
- Multidex (`classes2.dex`, …) in the APK loader — any APK over
  ~64K methods needs it; small apps do not.
- `Intent` + a second Activity (`startActivity`, extras), and the
  framework surface around it (`Resources.getString`, `Bundle`
  contents) — the next layer of "ordinary app" behaviour after
  single-screen interaction works.
- Interface default methods; array component-type tracking;
  `monitor-enter`/`exit`; layout geometry/hints if a visual
  renderer ever replaces the text one.

## Milestone 8 — invoke-custom (lambdas + string concat), <clinit>, multidex

The three structural blockers for APKs built with default settings,
in the order such APKs hit them. Tests: `cargo test --lib` went from
**213 → 216 passing**. Web build (`npm run build`) passes.

- **Call-site + method-handle tables**: the DEX parser now reads the
  `call_site_ids` (map type 0x0007) and `method_handle_ids` (0x0008)
  sections through the map_list (version-independent; hand-built
  DEX 035 fixtures have `map_off == 0` and get empty tables). Call
  sites are decoded at parse time into a bootstrap handle index, a
  name, the invoked proto, and bootstrap arguments with string/proto
  payloads pre-resolved (`CallSiteArg`), so the interpreter never
  walks encoded values at run time. A general `encoded_value`
  parser (all primitive kinds, string/type/field/method/enum
  indices, method type/handle, arrays) backs both this and
  `static_values`. Float/double payloads are left-aligned per spec.
- **invoke-custom (0xfc) / invoke-custom/range (0xfd)**: decoded as
  45cc / 4rcc (the 45cc register layout is 35c's, verified against
  real d8 output bytes). Two bootstrap families are real:
  - `LambdaMetafactory.metafactory` produces a new heap object,
    `HleObject::Lambda`, whose runtime class is the functional
    interface (so `instance-of`/`check-cast`/listener registration
    treat it as one) and which records the SAM name, the specialized
    SAM parameter list, the impl method handle, and the captured
    values. Invoking the SAM — via `invoke-virtual`/`invoke-interface`
    in DEX or via the runtime's click delivery (`Vm::call_object_method`)
    — dispatches to the impl: **invoke-static** (captured + SAM args),
    **invoke-instance / invoke-interface** (first captured value is
    the receiver; virtual resolution, exact for private impls),
    **invoke-direct** (private instance methods exactly;
    `<init>` as a constructor reference), and **invoke-constructor**
    (`Foo::new`: the instance is built, `<init>` runs, and the SAM
    result is the instance, via a per-frame return override, since
    `<init>` itself returns void). Field-access handle kinds and
    unknown kinds halt with a report naming them.
  - `StringConcatFactory.makeConcatWithConstants` evaluates the
    recipe at the call site: `\u0001` consumes the next dynamic
    argument (formatted by its invoked-signature type — primitives
    by value, objects via `String.valueOf` semantics), `\u0002`
    consumes the next bootstrap constant. `makeConcat` (no recipe)
    concatenates all arguments in order.
  - Anything else (`altMetafactory`, other bootstraps, malformed
    sites) halts the VM with `unsupported invoke-custom bootstrap:
    <class>-><name>` in the halt reason — never a silent wrong
    result. `invoke-polymorphic` (0xfa/0xfb) is decoded (and
    index-remapped by the merge) but not executed;
    `const-method-handle`/`const-method-type` likewise decode-only.
- **`<clinit>` execution**: `Vm::ensure_initialized` runs a DEX
  class's static initializer exactly once on first active use —
  `new-instance`, `invoke-static(/range)`, the whole `sget`/`sput`
  family, and host entry points (`call_method`, the Activity launch
  path). Superclasses initialize first. The class def's
  `static_values` (which the parser now reads, lined up against the
  newly recorded `class_data` static-field list) are applied before
  `<clinit>` runs, so constant-initialized fields hold their values
  even when nothing else triggers the class. Recursion follows
  ART's same-thread rule: a class whose initializer is already
  running is treated as initialized for nested requests (a
  `<clinit>` writing its own class's statics — the normal shape —
  proceeds). If an exception escapes `<clinit>` into the triggering
  frame's handler, the triggering instruction is abandoned and the
  handler runs; an uncaught fault halts with the cause in the halt
  reason. The initializer runs on the same step loop with a step
  budget, so a runaway `<clinit>` halts instead of hanging.
- **Multidex**: the APK loader collects `classes.dex`,
  `classes2.dex`, … in numeric order, parses the first as the base,
  and merges the rest (`DexFile::merge`). Tables unify *by value* —
  strings/types by content, protos/fields/methods by resolved
  identity — so a member defined in one DEX and referenced from
  another lands on a single index. Merged classes have every index
  operand in their code rewritten (const-string incl. jumbo,
  type/field/method/call-site operands across the 21c/22c/35c/3rc/
  45cc/4rcc formats), try/catch handler type indices remapped, and
  `static_values` remapped; switch / fill-array-data payloads are
  located from their instructions and skipped, never decoded as
  code. Duplicate class definitions keep the first DEX's copy
  (Android's rule). Inherited limit, documented in `merge`: merged
  tables are addressed through u16 instruction operands, so up to
  65536 entries per kind — ample at this VM's scale.
- **The third real APK** (`examples/real-modern/` →
  `testdata/real-modern.apk`, 12,862 bytes): compiled with
  **default javac settings** (no `-source 8`) and
  `d8 --min-api 26 --no-desugaring`, so the DEX keeps real
  `invoke-custom` for both the lambda listener and the `+` string
  concat (recipe `Tapped: \u0001!`). It is also genuinely multidex:
  `MainActivity` + `R` in `classes.dex`,
  `com.nekodroid.realmodern.lib.GreetingHelper` in `classes2.dex`,
  whose `PREFIX` is built by a `StringBuilder` inside a static
  block. The new test
  `real_modern_apk_runs_lambda_concat_clinit_and_multidex` asserts
  the full arc: the parsed call sites/handles (impl handle →
  `MainActivity.lambda$onCreate$0`, invoke-static), launch renders
  `Greeting from clinit #42` / `Tap` (the value exists only because
  `<clinit>` ran, triggered by `onCreate`'s `sget-object` on a
  classes2.dex class), and clicking the button runs the lambda so
  the title becomes `Tapped: Greeting from clinit #42!`. A second
  new test merges two DexBuilder DEXes and runs both `main`s,
  proving the index remap independent of the APK, and
  `dex_file_number` gained unit coverage.
  Honest note on `--no-desugaring`: a default d8 run desugars
  lambdas/concat even at min-api 26 (into `$$ExternalSyntheticLambda`
  classes / `StringBuilder` chains — the shape most AGP APKs ship,
  already covered by the milestone-6/7 APKs). This example covers
  the other shape; the example README says so plainly.

### Next (milestone 9 candidates)

- `Intent` + a second Activity (`startActivity`, extras), and the
  framework surface around it (`Resources.getString`, real `Bundle`
  contents) — the next layer of ordinary-app behaviour.
- Interface default methods; array component-type tracking for
  `instance-of`/`check-cast`; `monitor-enter`/`exit`.
- `invoke-polymorphic` and `const-method-handle`/`const-method-type`
  execution, if a real APK ever demands them here.
- Layout geometry/hints if a visual renderer ever replaces the
  text one.

## Milestone 9 — multi-screen apps: Intent, Bundle, navigation, SharedPreferences

The next layer of ordinary-app behaviour: apps that have more than
one screen. Tests: `cargo test --lib` went from **216 → 220
passing**. Web build (`npm run build`) passes.

- **`const-class` (0x1c)**: was an unimplemented-opcode halt; now
  produces a real `java.lang.Class` object holding the type
  descriptor (a class literal does not trigger `<clinit>`, per the
  ART rule). This is the instruction every
  `new Intent(ctx, Foo.class)` starts with, so navigation was
  impossible without it. `Class.getName` / `getSimpleName` answer
  from the descriptor.
- **Real `android.os.Bundle`**: a new HLE object backed by a
  `BTreeMap<String, StoredValue>` (String/int/long/boolean).
  `putString`/`getString` (both overloads), `putInt`/`getInt`,
  `putLong`/`getLong`, `putBoolean`/`getBoolean`, `containsKey`,
  `remove`, `size`, `isEmpty`, and the copy constructor. Missing
  keys and type mismatches answer with the caller's default, as
  Android does; `putString(key, null)` removes the key. The
  `onCreate(Bundle)` argument is a real empty Bundle now, not a
  plain stub instance.
- **Real `android.content.Intent` + `ComponentName`**: constructors
  `()`, `(String)`, `(Context, Class)`, `(Intent)`; extras
  `putExtra` (fluent) / `getStringExtra` / `getIntExtra` /
  `getLongExtra` / `getBooleanExtra` / `hasExtra` / `getExtras` over
  a real extras map; `setClass` / `setComponent` / `getComponent` /
  `setAction` / `getAction`. `ComponentName` in its `(String,
  String)`, `(Context, Class)` and `(Context, String)` forms.
- **Activity navigation**: `startActivity` /
  `startActivityForResult` cannot run DEX code from inside the HLE,
  so the host records the intent (`HleHost::pending_start`) and
  `AppRuntime::drain_navigation` honours it after the caller's
  batch completes — the same point Android creates the target. The
  launcher path and navigation share `enter_activity`
  (instantiate → push stack record → `<init>` → `onCreate` with a
  real Bundle). The stack parks each covered activity's content
  view in its record; `Activity.finish()` (also drained) and the
  host-side `AppRuntime::back()` (wasm `hle_back`, a "Back" button
  in the demo) pop the top and restore the parked tree.
  `getIntent()` returns the intent an activity was started with,
  from a per-activity map in the host. The Context surface is
  dispatched by name on context-ish receivers — javac refs those
  methods through the *app* activity class (verified in the real
  DEX: `Lcom/nekodroid/realnav/MainActivity;->startActivity`) — with
  a receiver guard: navigation methods are only honoured on an
  activity that is on the runtime's stack (or when no stack exists,
  the bare-VM fixture case), so an app class defining its own
  `finish()` keeps its DEX semantics.
- **`Context`/`Resources` surface**: `getResources()` returns a
  Resources handle whose `getString(int)`/`getText(int)` resolve
  through the milestone-7 resource table; `Activity.getString(int)`
  / `getText(int)` resolve directly; `getPackageName()` returns the
  manifest package (the host learned it at load). An unresolvable
  string ID yields an empty string where real Android would throw
  `NotFoundException`.
- **`SharedPreferences`, in-memory**: handles carry only the file
  name; the store lives in the host (`prefs: name → key →
  StoredValue`), shared by every activity for the whole
  `AppRuntime` session and never persisted to disk. Getters take
  caller defaults; `edit()` returns an Editor that stages
  `put*`/`remove`/`clear` and applies them on `commit()` /
  `apply()`, so an uncommitted edit is invisible — as on Android.
- **Honest limits**: explicit intents only — an implicit
  (action-only) intent halts the VM with an
  `unsupported: implicit intent (action=…)` report, since there is
  no package manager to resolve it against. Standard launch mode
  only: every `startActivity` creates a new instance (`singleTop`,
  `CLEAR_TOP` and other flags unmodelled). No lifecycle callbacks
  beyond `onCreate`: a restored activity is not re-created and
  receives no `onResume` — its parked view tree simply becomes
  visible again. `startActivityForResult` starts the activity but
  results are not delivered (`onActivityResult` is never called).
  SharedPreferences are session-memory only.
- **The fourth real APK** (`examples/real-nav/` →
  `testdata/real-nav.apk`, 12,847 bytes): two activities, XML
  layouts for both, same aapt2 → javac → d8 → zipalign → apksigner
  pipeline, javac at `-source 8` (string concat is `StringBuilder`,
  the listener an anonymous class — stated in the example README;
  the invokedynamic shapes are real-modern's coverage). The new
  test `real_nav_apk_navigates_with_extras_and_prefs` asserts the
  arc step by step: launch renders `Pick a greeting` / `Go`; click
  Go → DetailActivity shows `Hello from MainActivity` (the extra,
  composed with `getString(R.string.sender_name)`) and `visits=1`;
  `back()` restores the main screen; click again → a new detail
  instance shows `visits=2` from the shared prefs store; `back()`
  at the root is refused. Three new HLE unit tests cover Bundle
  defaults/type mismatch, Intent component + extras, and Editor
  staging/commit visibility. The three existing real-APK tests pass
  unchanged.

## Milestone 10 — dispatch completeness + navigation fidelity + Toast

- **Interface default methods** (`Vm::resolve_dispatch`): virtual /
  interface dispatch now follows ART's selection order. A concrete
  class-chain implementation wins; when the chain yields nothing —
  or only an abstract declaration — the receiver's interface
  closure is searched for a concrete default method. Selection is
  the JVMS "maximally specific superinterface" rule: a candidate
  declared by interface I is shadowed by one declared by a
  subinterface of I; among unshadowed candidates the first in
  closure order (superclass chain upward, interfaces depth-first in
  declaration order) wins. This works for app-defined interfaces in
  the DEX — previously such calls fell through to stub-success and
  silently produced 0.
- **`monitor-enter` / `monitor-exit`** (0x1d / 0x1e, decoded as 11x):
  correct no-ops in this single-threaded VM, with the operand still
  validated (null raises a catchable NPE, as ART does for
  `synchronized (null)`). `synchronized` blocks and methods run.
- **Activity results**: `startActivityForResult(Intent, int)`
  records (caller, request code) on the new activity's stack
  record; `setResult(int[, Intent])` records the outcome on the
  host. When the callee finishes (`finish()` or the host Back
  button), the runtime delivers
  `onActivityResult(requestCode, resultCode, data)` to the caller
  through virtual dispatch — but only when the caller's class
  actually overrides it (`Vm::call_if_overridden`). No `setResult`
  means Android's default: `RESULT_CANCELED` (0), null data. A
  caller that has left the stack drops the result.
- **Lifecycle minimum**: on navigation the covered activity's
  `onPause` runs before the new activity's `onCreate`, and the new
  top's `onResume` after it; on return, the finishing activity's
  `onPause`, then the caller's `onActivityResult`, then its
  `onResume` — Android's order. Every callback dispatches only when
  the app class overrides it; `onStart` / `onStop` / `onDestroy`
  are not modelled. Framework `static final` constants read via
  `sget` (`Activity.RESULT_OK` = -1, `Toast.LENGTH_SHORT`,
  `View.VISIBLE`, …) are answered from a small table, since
  framework classes have no DEX storage here.
- **`android.widget.Toast`**: `makeText` (CharSequence and
  string-resource forms) builds a real Toast object; `show()`
  records the text on the host (`last_toast` / `toasts`), logs a
  `toast: …` line, and the web demo shows it as a banner
  (`hle_last_toast` export). `setText` / `setDuration` /
  `getDuration` mutate the object.
- **The fifth real APK** (`examples/real-flow/` →
  `testdata/real-flow.apk`, 12,847 bytes; default javac,
  `d8 --min-api 26 --no-desugaring`): `MainActivity` implements the
  app-defined `Greeter` interface without overriding its default
  `greeting` method, guards a SharedPreferences counter with a
  `synchronized` block, appends lifecycle tokens to a prefs "life"
  log, and `startActivityForResult`s `EditorActivity`, whose lambda
  Done button `setResult(RESULT_OK, data)` + `finish()`es. The test
  `real_flow_apk_runs_default_method_result_and_lifecycle` asserts:
  launch renders `Hello, World` / `opens=1` / `Edit` with life
  `create;resume;`; Edit → life `…pause;`, editor screen `Done`;
  type "Neko", Done → title `Hello, Neko`, toast `Saved: Neko`
  recorded, life `…result;resume;`, stack back to depth 1. A new
  HLE unit test covers Toast makeText/show/setText. The four
  existing real-APK tests pass unchanged.

Tests: `cargo test --lib` **220 → 222 passing**; `npm run build`
passes.

### Next (milestone 11 candidates)

- Array component-type tracking for `instance-of`/`check-cast`
  (arrays currently answer as `Object`/`Cloneable`/`Serializable`
  only).
- `invoke-polymorphic` and `const-method-handle`/`const-method-type`
  execution, if a real APK ever demands them here.
- A broader widget/framework surface as real APKs demand it
  (`AlertDialog`, menus, `getSystemService`, `ListView` adapters),
  and disk-persisted SharedPreferences if a session model ever
  wants it.
- `onStart`/`onStop`/`onDestroy` and launch modes (`singleTop`,
  `CLEAR_TOP`) if a real app needs the fidelity.
- Layout geometry/hints if a visual renderer ever replaces the
  text one.

## Milestone 11 — core Java library: collections, wrappers, Math, String breadth

Milestones 1–10 built the machine (opcodes, dispatch, navigation);
this one builds the library ordinary app code actually spends its
time in. Before it, every `ArrayList.add`, `Integer.parseInt` and
`String.format` fell through to stub-success and silently returned
0/null — a hello-world with a counter was already beyond the
runner.

- **Collections as real HLE objects** (`HleObject::ArrayList` /
  `HashMap` / `HashSet`), storing VM `Value`s so app-defined
  objects live in them unchanged. ArrayList: the full everyday
  surface (add/get/set/remove in both forms, addAll, contains,
  indexOf/lastIndexOf, size/isEmpty/clear, toArray, clone, the
  `(Collection)` copy constructor) with catchable
  `IndexOutOfBoundsException` on bad indexes. HashMap:
  insertion-ordered pairs (real HashMap order is unspecified;
  deterministic order is the LinkedHashMap shape), put/get/
  getOrDefault/putIfAbsent/containsKey/containsValue/remove/
  replace/putAll, and **live views** — `keySet` / `values` /
  `entrySet` delegate to the map, and entry-set iteration yields
  live `Map.Entry` handles whose `setValue` writes through.
  HashSet with content-based dedup. Dispatch is by receiver
  object, gated on collection reference classes, so calls through
  `List` / `Map` / `Collection` references (what javac emits)
  work, and app objects are never intercepted.
- **Iterators** over all of them: `hasNext` / `next` / `remove`
  against the live backing store; exhaustion raises a catchable
  `NoSuchElementException`, `remove` before `next` an
  `IllegalStateException`. The enhanced-for pattern javac emits
  is exactly this.
- **Equality, honestly**: strings compare by content, boxed
  values by wrapper class + value (`Integer(5)` ≠ `Long(5)`,
  `Double` by bits so NaN equals NaN and 0.0 ≠ -0.0), everything
  else by identity; collection `equals`/`hashCode` implement the
  real AbstractList/Map/Set contracts. **Limit**: an app class's
  DEX `equals()`/`compareTo()` override is not consulted — HLE
  methods cannot run DEX code synchronously — so app-defined
  element types match by identity. Documented in code and here.
- **Boxed primitives**: all eight wrappers as real objects
  (constructors, `valueOf`, `Number` accessors, `equals`,
  `hashCode`, `compareTo`, radix `toString` forms). The
  `parse*` statics implement the real grammars and raise
  catchable `NumberFormatException`s. `Double.toString` /
  `Float.toString` now produce Java notation (`1.0`, `1.0E7`,
  `5.0E-4`) — and `String.valueOf`, builder `append` and
  `println` for float/double use it too (they previously printed
  Rust's shape, e.g. `1` for 1.0).
- **`java.lang.Math`**: abs/max/min for all four types with
  Java's NaN-propagation and ±0 rules (Rust's `f64::max` differs
  on both), floor/ceil/rint, `round` by the floor(a+0.5) rule,
  sqrt, pow, toIntExact. `random()` is a deterministic splitmix64
  sequence — valid [0, 1) doubles, reproducible in tests;
  documented as such.
- **`String` breadth**: trim/strip family, contains, startsWith/
  endsWith, indexOf/lastIndexOf (char + String, UTF-16 units),
  compareTo/compareToIgnoreCase, case conversion, replace (both
  forms), repeat, toCharArray, `join` (varargs + Iterable), and
  `format` — the printf engine supports `%s %d %f %e %g %x %o %c
  %b %h %% %n`, argument indexes, the `<` flag, `- 0 + space ,`
  flags, width and precision, raising `IllegalFormatException`
  for the rest (`%a`, `%t*`, missing args). `java.util.Formatter`
  accumulates on the same engine. `split` / `replaceAll` /
  `replaceFirst` run on a documented **regex-lite** subset
  (literals, single chars, classes with `\d \w \s`, `.`, `+`/`*`
  quantifiers); richer patterns fall back to literal matching,
  never a silent partial match.
- **`java.util.Collections`**: natural-order `sort(List)` and
  `reverse`. The `Comparator` overloads still fall through to
  the stub (they need DEX dispatch).
- **Bug found and fixed — the 23x decode**: `aget`/`aput` were
  decoded as *three* code units with the array and index
  registers in separate units. The real 23x format is two units
  with both registers packed into the second. The hand-built
  fixtures (and one decode test) encoded the wrong form, so the
  bug survived ten milestones of green tests; the first real
  `aput-object` in d8 output (real-data's varargs array) exposed
  it as a `bad reg v1798`. Decoder, fixtures and test now use
  the true format — the same latent-bug family as milestone 3's
  field renumbering and milestone 4's `CMP_LONG`.
- **The sixth real APK** (`examples/real-data/` →
  `testdata/real-data.apk`, 12,780 bytes; javac `-source 8`): a
  word counter whose screen is built entirely from the new
  surface — ArrayList seeding with duplicates, HashMap counting
  with autoboxed Integers, `new ArrayList<>(counts.keySet())`,
  `Collections.sort`, `String.format` summary — plus a button
  that `trim()`s an EditText, `Integer.parseInt`s it and
  doubles it, catching `NumberFormatException` into a Toast.
  The test `real_data_apk_counts_words_and_doubles_numbers`
  asserts: launch → summary `ant:3 bee:2 cat:1`, content
  `ant:3 bee:2 cat:1\nDouble it`; type `21`, click → summary
  `21 x2 = 42`, no toast; type `abc`, click → toast
  `Not a number: abc`, summary unchanged, no halt. Six new HLE
  unit tests cover the collections, iterators, views, boxed
  parsing/equality, Math, split/format/join and Formatter. The
  five existing real-APK tests pass unchanged.

Tests: `cargo test --lib` **222 → 229 passing**; `npm run build`
passes (one overlapping background rerun failed inside
wasm-pack's metadata step while the first build was still
finishing; the clean rerun passes — noted for honesty).

### Next (milestone 12 candidates)

- `ListView` + `ArrayAdapter` with item-click delivery, and
  `AlertDialog` — the next framework layer list-shaped apps hit.
- Array component-type tracking for `instance-of`/`check-cast`.
- `java.util.LinkedList` / `TreeMap` / `TreeSet`,
  `StringBuilder` insert/delete/reverse, if a real APK demands
  them.
- `invoke-polymorphic` and `const-method-handle`/
  `const-method-type` execution, if a real APK ever demands
  them here.
- Implicit-intent resolution, launch modes, `onStart`/`onStop`/
  `onDestroy`, disk-persisted SharedPreferences, layout
  geometry — unchanged from the milestone-10 list.

## Milestone 12 — ListView + ArrayAdapter + AlertDialog

The list-shaped framework layer. Before this milestone a `ListView`
rendered nothing (its rows are not child views), an `ArrayAdapter`
fell through to stub-success, and `AlertDialog.Builder` chains
returned 0 — so the single most common Android screen shape, a
list with a confirmation dialog, was beyond the runner.

- **`ArrayAdapter` as a real HLE object** (`HleHost::try_invoke_adapter`):
  the `(Context, int)`, `(Context, int, int)`, `(Context, int, T[])`
  and `(Context, int, List)` constructors. Over a `List` the
  adapter keeps the live reference and **writes through** —
  `adapter.add(...)` is visible through the app's own list
  reference and vice versa, as in Android; over an array it owns a
  copy. The data surface (`add`/`addAll`/`insert`/`remove`/
  `clear`/`getCount`/`getItem`/`getItemId`/`getPosition`/
  `isEmpty`/`getContext`/`notifyDataSetChanged`) is real, with a
  catchable `IndexOutOfBoundsException` from `getItem`/`insert`
  out of range; `getView` materialises a `TextView` carrying the
  row text for the rare direct call. The row-layout resource
  argument (`android.R.layout.simple_list_item_1`) is accepted and
  ignored: rows render as text. Dispatch is by receiver kind, so
  `ListAdapter`/`BaseAdapter`/subclass references land here.
  Documented limits: an app `ArrayAdapter` subclass is converted
  to the HLE object by the superclass `<init>`, so its reported
  class is `ArrayAdapter` and its DEX overrides are not consulted;
  a purely DEX-implemented `BaseAdapter` renders no rows.
- **`ListView` rendering + item clicks**: the view object gained
  `adapter` and `on_item_click` fields; the hierarchy table now
  walks `ListView → AbsListView → AdapterView → ViewGroup`, so
  `setAdapter` (declared on `AbsListView`) resolves from any
  reference shape. The text renderer emits one line per adapter
  item at the list's tree position. Row text is the item's
  `toString()`: Strings and boxed values render natively; for
  app-defined items the **runtime** resolves a DEX `toString()`
  override between batches (`Vm::call_to_string` — HLE cannot run
  DEX synchronously) and caches it in `HleHost::row_texts`,
  invalidated per item by `notifyDataSetChanged`; no override →
  the default `Class@hash` shape; a throwing override degrades to
  the default instead of crashing the render. `AppRuntime::
  click_item(view_id, position)` (wasm `hle_click_item`) delivers
  `onItemClick(parent, view, position, id)` through virtual
  dispatch — the `view` is a lightweight `TextView` carrying the
  row text, `id` is the position-based `getItemId`.
- **`AlertDialog` + `AlertDialog$Builder`**: builder setters
  accumulate real `DialogData` and return the builder for
  chaining (`setTitle`/`setMessage` in CharSequence and
  string-resource forms; the three button setters with listeners,
  `null` listener included; `setItems(CharSequence[])`;
  `setCancelable`; cancel/dismiss/icon/view setters accepted and
  ignored). `create()` copies state into a dialog object;
  `show()` records it on the host (`HleHost::current_dialog`).
  While shown, the dialog renders as lines appended to the
  content text — `[dialog] <title>`, message, item rows,
  `[Label] [Label]` — and the demo shows a panel with real
  buttons (`hle_dialog` / `hle_click_dialog` exports).
  `AppRuntime::click_dialog(which)` dispatches
  `DialogInterface.OnClickListener.onClick(dialog, which)` into
  DEX (BUTTON_* codes −1/−2/−3, now also in the framework
  `sget` constant table, or an item index for items dialogs) and
  then dismisses — Android's order. Not modelled: `getButton`,
  `setItems(int)`, cancel/dismiss callbacks, overlay geometry.
  One latent bug fixed on the way: dialog/view listener
  arguments written by `const/4 0` arrive as `Value::Int(0)`, not
  `Obj(0)` — a shared `is_null_ref` now identifies both, where
  the milestone-12 code (and the view listener setters) compare
  for null.
- **The seventh real APK** (`examples/real-list/` →
  `testdata/real-list.apk`, 12,780 bytes; javac `-source 8`): a
  notes list — header + counter `TextView`s and a `ListView` in
  XML, an `ArrayAdapter` over the activity's own `ArrayList`,
  row taps opening the delete-confirmation dialog. The test
  `real_list_apk_lists_notes_and_deletes_via_dialog` asserts the
  full arc: launch → `Notes\nDeleted: 0\nBuy milk\nCall mom\nRead book`;
  tap row 1 → dialog lines appended; Cancel (-2,
  listener-less) → unchanged; tap row 1 → Delete (-1) → the note
  is removed from the backing list, rows re-render, counter
  `Deleted: 1`, dialog dismissed. Two new HLE unit tests cover
  the adapter data surface (write-through both directions, array
  copy semantics, the out-of-range raise) and builder/items
  dialog state; a new fixture (`build_note_dex`) proves the
  DEX-`toString` row path end to end (`Note: milk` composed in
  DEX). The six existing real-APK tests pass unchanged.

Tests: `cargo test --lib` **229 → 233 passing**; `npm run build`
passes (the demo gained the dialog panel and a Tap-row control).

### Next (milestone 13 candidates)

- Array component-type tracking for `instance-of`/`check-cast`.
- `invoke-polymorphic` and `const-method-handle`/
  `const-method-type` execution, if a real APK ever demands
  them here.
- A DEX-implemented `BaseAdapter` row path (getCount/getItem/
  getView driven through the VM between batches), if a real APK
  demands it.
- `java.util.LinkedList` / `TreeMap` / `TreeSet`,
  `StringBuilder` insert/delete/reverse, if a real APK demands
  them.
- Menus, `getSystemService`, dialog `getButton` — the next
  framework stubs real APKs ask for.
- Implicit-intent resolution, launch modes, `onStart`/`onStop`/
  `onDestroy`, disk-persisted SharedPreferences, layout
  geometry — unchanged from the milestone-11 list.

## Milestone 13 — array component types, DEX-implemented adapters, method handles

All three of the longest-standing correctness holes from the
milestone-12 list, closed in one milestone:

- **Array component types** (`hle.rs`, `interp.rs`):
  `HleObject::Array` gained a `component: Option<String>` — the
  component type descriptor recorded at creation. `new-array`
  and `filled-new-array(/range)` take it from the type operand;
  collection `toArray()` records `Object` (and the
  `toArray(T[])` too-small fallback reuses the argument array's
  component, as Java does); `String.split` records `String`;
  `toCharArray` records `char`. `Vm::value_is_instance` was
  rewritten around two helpers (`array_type_is_a`,
  `component_is_a`/`type_desc_is_a`) implementing the real
  rules: reference components are covariant through the class
  hierarchy (`String[]` instanceof `Object[]`,
  `CharSequence[]`), primitive components are invariant
  (`int[]` is not `long[]`, not `Object[]`), nested arrays
  recurse (`String[][]` is an `Object[]` and an `Object[][]`),
  and every array is still an `Object`/`Cloneable`/
  `Serializable`. `check-cast` shares the predicate and now
  renders the real array type in its message
  (`java.lang.String[] cannot be cast to
  java.lang.Integer[]`); `aput-object` into a tracked
  reference-component array performs the runtime store check
  and raises a catchable `ArrayStoreException` (also added to
  the builtin hierarchy and the throwable-`<init>` table).
  Arrays whose creation path records no component
  (host-internal arrays) keep the milestone-5 answers —
  documented, per-site coverage above.
- **DEX-implemented adapters** (`interp.rs`, `runtime.rs`,
  `hle.rs`): generalises the milestone-12 between-batches
  pattern. `Vm::call_adapter_snapshot` invokes an app adapter's
  real `getCount()` and `getItem(int)` through the VM (via a new
  shared `call_dex_method_result` helper modelled on
  `call_to_string`: resolve through the hierarchy, require a
  DEX body, run the batch, swallow faults so rendering can
  never take the app down), plus `getItemId(int)` when the
  adapter's hierarchy overrides it with a DEX body (positions
  otherwise — `BaseAdapter`'s default). `AppRuntime::refresh`
  rebuilds the snapshot into `HleHost::dex_adapter_items` /
  `dex_adapter_ids` on every refresh, before row-text
  resolution, so the existing renderer and `adapter_item` read
  a DEX adapter exactly like an `ArrayAdapter` — and a
  `notifyDataSetChanged()` is honoured by construction on the
  next render (no explicit interception needed, since snapshots
  are never trusted across a batch). `click_item` now delivers
  `HleHost::adapter_item_id` — the app's real id for DEX
  adapters. `getView` is deliberately *not* called by the
  renderer: rows are materialised as text from the item, the
  milestone-12 approximation, stated in the example README.
- **Method handles** (`decode.rs`, `dex.rs`, `hle.rs`,
  `interp.rs`): `const-method-handle` (0xfe) and
  `const-method-type` (0xff) — previously decode-only — now
  execute, allocating `HleObject::MethodHandle { kind,
  target_idx }` and `HleObject::MethodType(ProtoId)`.
  `invoke-polymorphic` (0xfa) and `/range` (0xfb) gained a real
  decode (45cc/4rcc, four units; the proto operand rides in a
  new `Insn.h`) and an executor, `Vm::exec_invoke_polymorphic`,
  reusing the milestone-8 handle machinery's conventions. For
  `MethodHandle.invoke`/`invokeExact` with a
  `const-method-handle` receiver, on the exact-signature path:
  invoke-static (with `<clinit>`), invoke-instance /
  invoke-interface (virtual resolution; exact for private
  targets), invoke-direct (exact), invoke-constructor (builds
  the instance, runs `<init>`, yields it via the frame return
  override), and the four field-access kinds served from the
  host field stores. Everything else halts with a report naming
  the shape — VarHandle targets, receivers not created by
  `const-method-handle` (`MethodHandles.Lookup` is not
  modelled), unknown handle kinds, and any call-site signature
  that does not exactly match the target (type adaptation:
  boxing/widening/varargs) — never a silent wrong result. The
  multidex merge now remaps the proto word (fourth unit) too;
  before the 4-unit decode existed, the merge walk would have
  misaligned on this instruction.
- **The eighth real APK** (`examples/real-custom/` →
  `testdata/real-custom.apk`, 12,780 bytes; javac `-source 8`):
  a task list whose adapter is the app's own `BaseAdapter`
  subclass over a `Task[]`, with array type checks in
  `onCreate`. The test
  `real_custom_apk_uses_dex_adapter_and_array_types` asserts:
  launch → status `checks: true,true,false,true,cast-caught`
  (String[]/Object[] covariance, exact-type and sibling
  instanceof, Cloneable, and the caught bad cast) and rows
  `[x] Buy milk` / `[ ] Call mom` / `[ ] Read book` from the
  DEX adapter; tap row 1 → status `tapped id=102` — the
  adapter's real `getItemId`, not the position. Five new VM
  unit tests cover the array `instance-of` matrix and the
  handle paths against a hand-built DEX (static invoke →
  `twice(21) = 42`, constructor handle → a Widget whose
  `<init>` set its field, method-type load, and the named halt
  on a signature mismatch).
- **Discovered, deliberately not fixed here**: the 23x binop
  decoder reads its two register operands as separate code
  units (a three-unit form) — the same upstream quirk
  milestone 11 fixed for `aget`/`aput`. The hand-built
  fixtures encode that form (e.g. `fixture.rs`'s
  `0x0090, 2, 3`), so fixing the decoder means re-encoding the
  fixtures; real d8 output has reached these operations only
  through the lit8/2addr forms in every app tested so far.
  Flagged for a future milestone rather than bundled into
  this one.

Tests: `cargo test --lib` **233 → 239 passing**; `npm run
build` passes.

### Next (milestone 14 candidates)

- The 23x binop decoder's three-unit fixture encoding (above):
  switch the decoder to the real packed form and re-encode the
  hand-built fixtures, so register-register arithmetic from
  real d8 output runs.
- `java.util.LinkedList` / `TreeMap` / `TreeSet`,
  `StringBuilder` insert/delete/reverse, if a real APK demands
  them.
- `MethodHandles.Lookup` (`findStatic` / `findVirtual` /
  `unreflect` …) producing handle objects the milestone-13
  executor can dispatch; method-handle type adaptation.
- Menus, `getSystemService`, dialog `getButton` — the next
  framework stubs real APKs ask for.
- Implicit-intent resolution, launch modes, `onStart`/`onStop`/
  `onDestroy`, disk-persisted SharedPreferences, layout
  geometry — unchanged from the milestone-12 list.

## Milestone 14 — instruction-format audit (23x/22s fixed), library depth

The milestone-13 report flagged the top correctness risk in the
fork: the 23x binop decoder read its two register operands as
separate code units (a three-unit form), while real Dalvik 23x
packs both source registers into ONE code unit (two units total).
Hand-built fixtures encoded the wrong form, so the bug survived;
real d8 output in the tested apps only reached binops via the
lit8//2addr forms. This milestone audited **every** format the
decoder handles against the Dalvik format table, verified the
contested packings against `dexdump` output from real d8 code,
and fixed what was wrong.

### Format audit (full table in docs/OPCODE_MVP.md)

Three defects found — all the same class (upstream decode shapes
that no real DEX uses, mirrored by the hand-built fixtures):

1. **23x binops + compare family (0x90–0xaf, 0x2d–0x31)**:
   decoded as 3 units; real form is 2 units with BB/CC packed
   into one unit. Fixed in `decode.rs`.
2. **22s lit16 family (0xd0–0xd7)**: decoded with an 8-bit dest,
   the source register in unit 2 and the literal in a third unit;
   real form is 2 units — B|A nibbles in unit 1, the signed
   literal in unit 2. Fixed.
3. **`const-wide/high16` (0x19, format 21h)**: not decoded at
   all — it fell into the unknown arm and halted the VM. d8 emits
   it for long/double constants whose low 48 bits are zero
   (`Long.MIN_VALUE`, the double `1.0`). Added end to end
   (opcode constant, decode arm producing the `<< 48` literal,
   interpreter arm alongside the other const-wide forms).

Everything else verified correct, including the two families the
audit was told to double-check (22x `move-wide/from16` — 8-bit
dest + 16-bit source; 32x `move/16` family — 3 units) and both
45cc shapes, whose sizes and opcode numbering were re-verified
empirically: dexdump shows `invoke-custom` at
`fc10 0000 0100` (3 units, next instruction at +3) in
real-modern, and a compiled `MethodHandle.invoke` sample shows
`invoke-polymorphic` at `fa20 0400 1000 0000` (4 units, HHHH =
proto). 22cs (`iget-quick` et al.) is odex-only — d8 never emits
it into a `.dex` — and remains an ordinary unknown-opcode halt.

### Fixtures re-encoded; no expected output changed

All wrong-form fixture sites were re-encoded to the true packed
forms (five `add-int` and two `div-int` in the exceptions
fixture; `add-long`/`mul-long`/`sub-long`/`add-int`/`add-double`
in the wide fixture; the one `mul-int/lit16` in the ops fixture),
and the `dalvik_lit_and_field_decode` decode test was corrected
and extended (true 23x, `cmp-long`, `const-wide/high16`). In
every case the fixture had been wrong in exactly the way the
decoder was wrong, so the two agreed — after fixing both, every
asserted output is byte-identical to before (the wide fixture
still prints `14999999921, 150, 7, 5000000007, beta, 2`).

### Proof: a ninth real APK built around true 23x binops

`examples/real-binop/` → `testdata/real-binop.apk`, same real
pipeline (javac `-source 8`). Its `compute` takes all inputs as
parameters (nothing constant-folds) and keeps every intermediate
live until the result string is composed (nothing collapses to
/2addr). dexdump evidence from the shipped DEX:

```
9000 1314  add-int v0, v19, v20
9101 1314  sub-int v1, v19, v20
9202 1314  mul-int v2, v19, v20
9303 1314  div-int v3, v19, v20
9404 1314  rem-int v4, v19, v20
9b05 1517  add-long v5, v21, v23
9d07 1517  mul-long v7, v21, v23
9c09 1517  sub-long v9, v21, v23
a60b 191a  add-float v11, v25, v26
a80c 191a  mul-float v12, v25, v26
ab0d 1b1d  add-double v13, v27, v29
ad0f 1b1d  mul-double v15, v27, v29
1911 f03f  const-wide/high16 v17, #3ff0   (the double 1.0)
310f 1517  cmp-long v15, v21, v23
```

The test `real_binop_apk_runs_true_23x_binops` asserts the
rendered text
`i=268 l=5123456796/617283945864197523/4876543218 f=3.75/3.375 d=3.75/3.375 cmp=1`,
with each number computed independently of the VM. Under the
pre-fix decoder the first `add-int` alone read register 0x1413
and a third unit as its operands — this string was unreachable.

### Library depth

- **`java.util.LinkedList`** — real HLE object on the M11
  collection machinery: the full list surface plus the `Deque`
  head/tail family, with the JDK's empty-deque split (peek/poll
  → null; get/remove/element/pop → `NoSuchElementException`),
  iterators (incl. `listIterator(int)` start index), `toArray`,
  list `equals`/`hashCode`/`toString` contracts.
- **`java.util.TreeMap`** — pair storage kept sorted by
  `natural_cmp`; lookups use comparator equality (the real
  TreeMap distinction from HashMap); `keySet`/`values`/
  `entrySet` views iterate sorted; `firstKey`/`lastKey`/
  `firstEntry`/`lastEntry`, `getOrDefault`, `putIfAbsent`.
  Honest limits: a `TreeMap(Comparator)` is accepted but the
  comparator is never consulted (natural ordering is used);
  navigable extras (`lowerKey`, `floorKey`, `headMap`,
  `tailMap`, `descendingMap`, `pollFirstEntry`/
  `pollLastEntry`) are not modelled.
- **`StringBuilder`/`StringBuffer`** — `insert` (all
  overloads), `delete`, `deleteCharAt`, `setCharAt`, `replace`,
  `reverse`, `substring`, `indexOf`/`lastIndexOf`, `setLength`,
  `capacity`/`ensureCapacity`/`trimToSize`. Offsets are UTF-16
  units converted through a new `utf16_byte_index` helper;
  bounds follow `AbstractStringBuilder` (delete/replace clamp
  the end; the rest throw `StringIndexOutOfBoundsException`).
- **`java.lang.Math`** — the transcendental family (`cbrt`,
  `exp`, `expm1`, `log`, `log10`, `log1p`, `sin`, `cos`, `tan`,
  `asin`, `acos`, `atan`, `atan2`, `sinh`, `cosh`, `tanh`,
  `hypot`) via Rust's f64 intrinsics, plus `signum`,
  `toRadians`/`toDegrees`, `copySign`, `floorDiv`/`floorMod`
  (int + long), and the overflow-checked `*Exact` family
  raising catchable `ArithmeticException`. Still stubbed:
  `ulp`, `nextUp`/`nextDown`/`nextAfter`, `getExponent`,
  `scalb`, `IEEEremainder`.

Four new HLE unit tests cover the LinkedList deque split, the
TreeMap's sorted iteration and overwrite semantics, the builder
range editors (incl. StringBuffer parity and the out-of-range
insert throw), and the Math additions. Tests: 239 → 244.

### Next (milestone 15 candidates)

- `java.util.TreeSet` on the TreeMap machinery (a sorted set is
  a thin wrapper), if a real APK demands it.
- `MethodHandles.Lookup` (`findStatic`/`findVirtual`/
  `unreflect`) and method-handle type adaptation — unchanged
  from the milestone-13 list.
- Menus, `getSystemService`, dialog `getButton`; implicit
  intents, launch modes, remaining lifecycle callbacks,
  disk-persisted SharedPreferences, layout geometry —
  unchanged from before.

## Milestone 15 — first third-party APK: Editor (F-Droid) launches, renders, counts words

Milestones 1–14 ran nine APKs built with the real toolchain but
written *for* this runtime. This milestone points the runner at
an app nobody wrote for it: a real-world F-Droid application,
chosen cold against fixed criteria and fixed only with generic
improvements.

### Target selection (verified from the artifact, not the listing)

**Editor 1.98** (versionCode 198) by Bill Farmer —
`org.billthefarmer.editor`, 269,122 bytes, downloaded from
`https://f-droid.org/repo/org.billthefarmer.editor_198.apk`.
Verified against the criteria from the APK itself: GPL-3.0
(license checked in the source repo — redistribution permitted,
so the binary is committed to `testdata/` with attribution in
`testdata/README.md`), a single `classes.dex` (272,892 bytes,
~208 classes), **zero** `.so` files, **zero** `Lkotlin/`
references in the dex, no Play Services / Firebase strings, one
launcher activity (`org.billthefarmer.editor.Editor`),
targetSdk 35.

Backup pick, verified against the same criteria but not
attempted: `org.billthefarmer.diary` 1.105 (238,619 bytes, also
GPL, also by Bill Farmer). Apps with native libraries, Kotlin
stdlib, or Play Services were excluded by the criteria up
front — the known example is whoo (`app.whoo`), which needs
both native code and Play Services and is out of reach for this
architecture regardless of effort here.

### Attempt log — every halt was generic

The probe harness lives on as `tests/thirdparty_probe.rs`
(`THIRDPARTY_APK=<path>` runs any APK through it). Editor's
`onCreate` produced eight successive halts; each fix is a
general capability, none is Editor-specific:

1. **Launch silently did nothing.** A `<clinit>` that completes
   on an empty VM stack leaves `halted=true` (benign, no reason)
   via `pop_frame`, so `enter_activity` abandoned the launch —
   and a subclass `<clinit>` could be skipped when its
   superclass had one. `ensure_initialized` now clears `halted`
   when there is no halt reason and the stack is back at the
   entry depth.
2. **NPE in `List.indexOf`** — `Resources.getStringArray(int)`
   was unimplemented and `java.util.Arrays.asList` missing.
   Both are real now: string arrays resolve through the arsc
   table, and `Arrays$ArrayList` is a live array-backed list
   (write-through `get`/`set`, `UnsupportedOperationException`
   on structural mutation, exactly like the JDK).
3. **NPE in `SharedPreferences.getBoolean`** —
   `PreferenceManager.getDefaultSharedPreferences(Context)`
   implemented (the `<package>_preferences` store, on the
   existing prefs machinery), plus `getStringSet`/`putStringSet`.
4. **Field read on null** — `Resources.getConfiguration()`
   returned null and the app read `Configuration.uiMode`. A
   shared Configuration object now exists, with honest field
   values (portrait, 360×640dp, densityDpi 320, fontScale 1.0,
   …) resolved by an IGET hook in the interpreter.
5. **NPE in `ActionBar.setSubtitle`** — a real `ActionBar`
   object: title/subtitle state, display-flag setters, and
   `setCustomView(int)` genuinely inflating the layout resource
   so the app can read its own custom view back. Same batch:
   `java.util.concurrent` executors — submitted runnables queue
   on the host and the runtime drains them between entry points
   (the single-threaded HLE's honest slice of a worker thread),
   with `Future` get/isDone/cancel semantics.
6. **NPE in `ViewTreeObserver.addOnGlobalLayoutListener`** —
   `View.getViewTreeObserver()` returns a real handle whose
   listener methods are no-ops (there is no layout pass to fire
   them) and whose `isAlive` is true.
7. **NPE in `Intent.getData`** — `getIntent()` was null for the
   launcher activity. `enter_activity` now synthesizes the
   system launch intent (component = the activity, action
   `MAIN`), `Intent` gained real `data`/`type` state, and a
   minimal `android.net.Uri` (parse/toString/scheme/host/path/
   lastPathSegment) exists.

   **With that, `onCreate` completes cleanly (halt reason
   `None`).** Editor's first screen is a genuinely blank editor
   — ScrollView → View → EditText (resource name `text`), empty
   text — so the runner renders exactly what the app shows.

8. **Interaction halt: NPE on `Pattern.matcher`** — typing into
   the EditText fires the app's `TextWatcher` chain (itself new
   this milestone: watchers are delivered `beforeTextChanged`/
   `onTextChanged`/`afterTextChanged` in Android order, with
   the live `Editable` an EditText's `getText()` now returns,
   plus `View.post`/`postDelayed` on the runnable queue). The
   watcher's word counter reads the static field
   `Editor.WORD_PATTERN` — null, because `Pattern.compile` was
   a stub. Every static `Pattern` in the app (word count,
   search, the whole syntax-highlight set) was null for the
   same reason.

### java.util.regex — a real engine

`src/android/regex.rs` (~1,000 lines with tests): a backtracking
engine over UTF-16 code units, so `Matcher.start()`/`end()`
return Java indices. Grammar: literals, `.`, character classes
(ranges, negation, embedded `\d\s\w`), the negated kinds,
`\b`/`\B`, `\A`/`\z`/`\Z`, `^`/`$` (MULTILINE-aware),
`\Q…\E`, hex/unicode/octal escapes, greedy and lazy
quantifiers (`*`, `+`, `?`, `{n}`, `{n,}`, `{n,m}`; possessive
parsed, treated as greedy), capturing groups, `(?:…)`,
alternation, backreferences `\1`–`\9`, and inline flags
`(?i)(?s)(?m)(?x)(?u)` including scoped `(?flags:…)`.
`Pattern.compile` **never fails**: a construct outside the
subset (lookahead/lookbehind, `\p{…}`, named/atomic groups,
`&&` class intersection, astral literals) compiles to a
never-matching pattern and logs a line, so a highlighter
pattern degrades silently instead of breaking a `<clinit>`.
HLE surface: `Pattern.compile`/`matcher`/`matches`/`split`
(JDK limit semantics, ported faithfully)/`pattern`/`flags`/
`quote`, the `Matcher` state machine (`find` with Java's
empty-match advance, `matches`, `lookingAt`, `start`/`end`/
`group` with real `IllegalStateException`/
`IndexOutOfBoundsException`, `groupCount`, `reset`,
`replaceAll`/`replaceFirst` with `$n` expansion), and
`String.matches`/`replaceAll`/`replaceFirst` routed through
the engine (falling back to the milestone-11 lite replacer for
out-of-subset patterns). Also fixed on the way: `TextView.
length()` (UTF-16 length of the current text).

### Result

`thirdparty_editor_apk_launches_and_counts_words`
(`src/android/runtime.rs`) asserts the whole arc: package and
launcher resolve; `onCreate` returns normally; the content tree
holds the editor EditText; typing `hello world from nekodroid`
runs the app's own watcher chain to completion and the
ActionBar's custom view — a TextView the app inflated and
updates with `String.format(Locale, "%d\n%d", words, length)` —
reads **`4\n26`**: 4 words by the app's own `\w+` pattern, 26
characters by its own `length()` call. Tests: 244 → 252 (7
regex-engine unit tests + the Editor test).

### Honest status — what of Editor still does not run

- **Menus.** `onCreateOptionsMenu` is not driven by the
  runner, so Editor's menu actions (open/save/find/settings)
  are unreachable; the first screen and typing are the
  exercised surface.
- **File open/save.** Editor's file flows go through implicit
  intents / the Storage Access Framework — implicit intents
  remain unsupported (milestone-9 boundary, unchanged).
- **Syntax highlighting** runs the same watcher path with much
  larger patterns (alternation, backreferences, lazy
  quantifiers, `(?s)`); they compile, and any pattern outside
  the engine subset degrades to never-matching rather than
  failing — highlighting fidelity is not asserted by the test.
- Rendering remains the text view-tree: no layout geometry, no
  scrolling, no canvas.

### Ranked remaining blockers for third-party apps generally

1. **Kotlin stdlib** — most modern F-Droid apps are Kotlin;
   `kotlin.*` runtime classes (collections, coroutines) are
   absent. The single biggest gate.
2. **Native `.so` libraries** — excluded by architecture (no
   JNI); a large share of real apps ship at least one.
3. **Menus + the options-menu lifecycle**, then the wider
   lifecycle (`onResume`/`onPause` are still not driven as
   Android drives them).
4. **Implicit intents / Storage Access Framework** — file
   pickers and share flows.
5. **SQLite / Room** — no database engine slice yet.
6. **Canvas/custom-view drawing and WebView** — whole
   subsystems, deliberately untouched.
7. `getSystemService` breadth, disk-persisted
   SharedPreferences, layout geometry — unchanged from the
   milestone-14 list.

### Next (milestone 16 candidates)

- Drive `onCreateOptionsMenu` + menu-item click delivery, and
  re-run Editor against it (its find/replace UI lives there).
- A second third-party app of a different shape (the verified
  backup, Diary, is the natural candidate) to find the next
  generic wall.
- `java.util.TreeSet`; `MethodHandles.Lookup` — unchanged from
  before.

## Milestone 16 — options menus + first Kotlin app (Coffee), and Diary

Two deliverables: the **options-menu lifecycle** (milestone
15's blocker #3 and the gate on Editor's find/settings UI),
and the **first Kotlin third-party attempt** (blocker #1),
with Diary — the verified Java backup — run as a third data
point. Tests: 252 → **258 passing** (`npm run build` passes).

### Options menus — a real Menu model, driven by the runtime

- **Model**: HLE `Menu` / `SubMenu` / `MenuItem` objects over
  a shared `MenuData` tree: items kept sorted by
  `orderInCategory`, group checkable behaviour from both XML
  (`android:checkableBehavior` = none/single/all) and
  `setGroupCheckable`, per-item `OnMenuItemClickListener`s,
  action-view materialisation from `actionViewClass`. One
  hard-won detail: **item IDs are not unique** — Editor adds
  30 typeface entries all with `R.id.typeface` — so item
  handles resolve through a host-unique uid, never the ID.
- **Creation**: XML inflation from the compiled menu resource
  (arsc + binxml: ids, `@string` titles, groups, submenus)
  *and* programmatic `Menu.add`, behind a real
  `MenuInflater` object. The runtime drives
  `onCreateOptionsMenu` then `onPrepareOptionsMenu` after
  onResume (and again on `invalidateOptionsMenu`), via a new
  fault-containing callback path (`call_callback` distinguishes
  *not overridden* from *faulted*, so a menu bug can't kill
  the session).
- **Selection**: host-side `menu_items()` (id, title, checked,
  submenu, depth) and `select_menu_item(id)` — per-item
  listener first, else the activity's
  `onOptionsItemSelected`, then the usual navigation/deferred
  drains. Wasm exports `hle_menu` / `hle_select_menu_item`
  and a demo menu panel mirror the dialog surface.

### Editor re-run — the menu works end-to-end

Editor's menu inflates 37 top-level entries; its own
`onPrepareOptionsMenu` then populates the charset submenu
(19 charsets + Detect, from a real
`Charset.availableCharsets()`) and the typeface submenu from
`getStringArray` — **85 entries**, with exactly the checked
states the app sets (Light theme, Medium text, monospace,
View files, Suggestions). Selecting **Highlight** flips its
checked state false → true → false across two selections,
both handled; **About** opens its dialog; **Search** runs
clean; **Find all** returns handled. (**Go to…** opens its
dialog, then the app divides by a view size that is 0 in the
unmeasured text view model — a contained
`ArithmeticException`, documented as a layout-geometry
fidelity limit, not a menu bug.) One honest-behaviour change
surfaced: with `Build.VERSION.SDK_INT` now reporting 35
(it read 0 before this milestone), Editor's first run shows
its "Access all files" rationale dialog, as it would on a
real Android 15 device; the test dismisses it with Cancel,
as a user would. The extended test asserts all of it.

### Kotlin target selection (verified from the artifacts)

Checked from the downloaded APKs, not the listings: Kotlin
present (`Lkotlin/` in the DEX), no `.so`, no GMS/Firebase,
single dex preferred.

- **Chosen: Coffee 2.27** (`com.github.muellerma.coffee`,
  GPL-3.0, 2,798,019 bytes, versionCode 47) — single dex, no
  native code, no GMS/Firebase strings; launcher
  `MainActivity` extends the AppCompat chain (no plain-
  `Activity` Kotlin app of any quality was found on F-Droid —
  see rejects).
- Rejects: `de.markusfisch.android.pielauncher` 1.29.0
  (336,500 bytes — zero Kotlin, it is Java);
  `com.serwylo.lexica` 3.13.1 (14.3 MB, heavy AppCompat);
  `de.markusfisch.android.binaryeye` 1.76.1 (7.5 MB, **12
  native libraries**); `org.fossasia.badgemagic` 1.18.15
  (54 MB, 6 `.so`); `org.ligi.passandroid` 3.7.3 and
  `com.github.muellerma.prepaidbalance` 2.11 (Kotlin, no
  `.so`, but AppCompat-heavy with no advantage over Coffee);
  `de.szalkowski.activitylauncher` 2.5.1 (3.6 MB, no `.so`,
  heavy Kotlin — but a Hilt + Material + AppCompat stack).

### Coffee attempt log — halts → generic fixes → progress

Twenty distinct halts, every fix generic (no Coffee-specific
code anywhere):

1. `kotlin.jvm.internal.Reflection.<clinit>` probes
   `Class.forName("kotlin.reflect…ReflectionFactoryImpl")` —
   **honest `Class.forName`/`loadClass`**: a class exists iff
   it is in the DEX or under a framework prefix, else a
   catchable `ClassNotFoundException`. Kotlin falls back
   correctly (the old stub returned a null-ish value and the
   fallback NPE'd uncaught).
2. `CollectionsKt.listOf` returned null — Kotlin
   `@JvmMultifileClass` facades declare no methods and
   *extend* the part class holding the statics:
   **invoke-static resolution now falls back to the
   superclass chain** (JVMS §5.4.3.3).
3. `MapsKt.mapOf` built a `LinkedHashMap` the HLE never
   converted, so `put` silently dropped entries:
   **`LinkedHashMap` is a first-class collection variant**
   (insertion-ordered, sharing the HashMap implementation).
4. `Looper.getMainLooper()` stubbed null →
   `DefaultTaskExecutor.isMainThread` NPE: **Looper/Thread
   main-thread identity** (singletons; `isCurrentThread`
   answers honestly).
5. `Enum.<init>` was swallowed, so enum name/ordinal were
   never stored and stubbed `compareTo` made every
   `Lifecycle.State.isAtLeast(...)` true: **enum identity is
   captured from `<init>`** and `name()`/`ordinal()`/
   `compareTo()` answered from it.
6. `ThreadLocalRandom.current()` stubbed null, and
   `Intrinsics.sanitizeStackTrace` NPE'd on a null
   `getStackTrace()`: **`java.util.Random`/`ThreadLocalRandom`**
   (SplitMix64) and **`Throwable.getStackTrace()` → empty
   array**.
7. `CopyOnWriteArraySet` (AndroidX's context-listener set)
   unconverted: **COW list/set variants** sharing the
   ArrayList/HashSet implementations.
8. "activity is not yet attached to the Application":
   **`getApplication`/`getApplicationContext`** over a host
   Application object.
9. "Local and anonymous classes can not be ViewModels":
   **`Class.getCanonicalName()`** (+ `isAnonymousClass` etc.).
10. `Object.getClass()` handled nowhere: **universal
    `getClass()` hook** (it is final; every object answers).
11. `Arrays.copyOf` stubbed: **real `copyOf`/`copyOfRange`**
    (component type kept, zero/null padding).
12. The Application object was rejected as a Context
    receiver: the context gate now accepts it.
13. `Configuration.locale` read null: **`Locale`/`LocaleList`
    model** (default en_US) wired into Configuration.
14. `Activity.getWindow()` unmodelled: a **`Window` handle**
    (callback starts as the activity, PhoneWindow-style;
    lazy decor view; `setContentView` routed through the
    host) + a **`TypedArray` that answers "no value"**.
15. `PackageManager.getActivityInfo()` null: a
    **`PackageManager` handle** returning plain info objects.
16. Framework `FragmentManager.findFragmentByTag()` null: a
    **per-activity framework FragmentManager** + fluent
    `FragmentTransaction`. Also **`Build.VERSION.SDK_INT`
    was 0** — now 35; every AndroidX/Kotlin version gate had
    silently taken legacy branches.
17. Enum `values()` is `$VALUES.clone()` and array `clone()`
    was stubbed: **`Object.clone()` hook** (arrays copy;
    instances shallow-copy).
18. `WeakReference.get()` stubbed: **`Reference` model** —
    nothing is GC'd in this runtime, so references never
    clear spontaneously.
19. `Handler.getLooper()` comparisons in FragmentManager: a
    **`Handler` model** (ctor captures its Looper; post/
    sendMessage accepted and dropped — there is no message
    loop).
20. The app casts `getApplication()` to its own
    `CoffeeApplication`: **manifest `<application>` support**
    — parsed, instantiated before the activity, `onCreate`
    dispatched (ART order).

**Where Coffee stops**: `CoffeeApplication` is created (its
own `onCreate` faults, contained, on an
`XmlResourceParser.close()` over an unmodelled XML pull
parser — app-internal setup, not the launch path).
`MainActivity.<clinit>`/`<init>` complete; `onCreate` runs
through ComponentActivity → FragmentActivity →
AppCompatActivity, LifecycleRegistry + ViewModelStore, the
AppCompat delegate's construction and `onCreate`,
FragmentManager `dispatchCreate`, and **ViewBinding
inflation of `activity_main`** — then
`getSupportActionBar()` → `AppCompatDelegateImpl.
createSubDecor` throws `IllegalStateException: You need to
use a Theme.AppCompat theme (or descendant) with this
activity.` That check reads the activity theme's styled
attributes: answering it honestly requires **theme/style
resolution** (arsc style bags + parent chains), and behind
it stands AppCompat's own sub-decor inflation over an
`XmlPullParser`. Two stacked subsystems — a genuine
architectural wall, pinned by the regression test
`thirdparty_coffee_kotlin_apk_reaches_appcompat_theme_wall`.

### Diary — the fallback, run anyway

Diary 1.105 (`org.billthefarmer.diary`, GPL-3.0, 238,619
bytes) got much further than its milestone-15 scouting
suggested, on the back of generic fixes its launch path
forced:

- **The null-Bundle contract**: Diary gates its *entire*
  date initialisation on `savedInstanceState == null`; the
  runtime passed an empty Bundle, so `today()` never ran and
  `onResume` NPE'd on the unset field. `onCreate` now
  receives null on fresh launches (ART semantics).
- **`java.util.Calendar`/`GregorianCalendar`/`Date` +
  `java.text.DateFormat`** (new `hle_calendar` module:
  civil-date math in UTC, a `SimpleDateFormat` pattern
  subset) — Diary's title date now formats for real.
- **`java.io.File`** path model + **`Uri.fromFile`** (its
  WebView base URL) and the **WebView/WebSettings**
  configuration surface (its `MarkdownView` is an app
  subclass — dispatch keys on the `getSettings` signature).

Diary's first screen inflates fully (ViewSwitchers, the
entry EditText, the MarkdownView, buttons) and `onCreate`
proceeds through preferences, theme selection, settings and
date setup into `load()` — stopping inside the bundled
**flexmark** markdown engine on `linkTypes must not be
null`: flexmark discovers its extensions via
`java.util.ServiceLoader` (`META-INF/services`), which the
runtime does not model. Pinned by
`thirdparty_diary_apk_launches_to_markdown_wall`.

### Honest status

- **Menus: done and proven** on a real app (Editor),
  including XML + programmatic creation, prepare-time
  mutation, checked-state fidelity and dialog interplay.
- **Kotlin: the stdlib is no longer the wall.** A real
  Kotlin app's runtime initialises completely and its
  activity runs deep into AndroidX; the wall moved to
  **AppCompat theme resolution**, an Android-resource
  subsystem, not a language one. Plain-`Activity` Kotlin
  apps (if one is found) would very likely launch today.
- Diary shows the Java side is now limited by *library*
  machinery (ServiceLoader, file streams) more than by the
  framework surface.

### Ranked remaining blockers for third-party apps generally

1. **AppCompat theme resolution** — arsc style bags, parent
   chains, styled attributes; gates essentially every
   AppCompat app (Coffee's wall). Behind it: AppCompat's
   XmlPullParser-based sub-decor inflation.
2. **Native `.so` libraries** — excluded by architecture
   (no JNI); unchanged.
3. **ServiceLoader + file byte streams** — library
   discovery (`META-INF/services`) and `java.io` stream I/O
   over a file store; gates Diary's markdown and most
   persistence (a small in-memory FS + ServiceLoader slice
   is the natural next step).
4. **Implicit intents / Storage Access Framework** — file
   pickers and share flows (Editor's open/save).
5. **SQLite / Room** — no database engine slice yet.
6. **Canvas/custom-view drawing and the WebView engine** —
   whole subsystems, deliberately untouched.
7. Layout geometry (measured sizes are 0 — Editor's Go to…
   divide), disk-persisted SharedPreferences, wider
   lifecycle (onPause/onStop/onDestroy) — fidelity items.

### Next (milestone 17 candidates)

- Theme resolution slice: parse arsc style (bag) entries +
  parent chains far enough for AppCompat's
  `windowActionBar`-family checks, and re-run Coffee.
- `java.util.ServiceLoader` over the APK's
  `META-INF/services` + an in-memory file store behind
  `java.io` streams, and re-run Diary.
- `java.util.TreeSet`; `MethodHandles.Lookup` — unchanged
  from before.

## Milestone 17 — AppCompat theme resolution; Coffee renders, Diary renders

Both milestone-16 walls fell. **Coffee** (Kotlin/AppCompat)
now launches to completion and renders its real first screen;
**Diary** (Java) launches to completion and renders its
bundled help through its real markdown engine. Tests: 258 →
**258 passing** (the two third-party regression tests were
renamed and re-pinned at the new furthest points; the suite
grew no net count because both replaced their predecessors),
`npm run build` passes.

### Theme resolution — what's modelled

- **arsc style bags**: the resource table's complex entries
  are read as style bags (parent reference + attribute →
  typed value map). Style ancestry resolves the declared
  parent first, then the dotted-name implicit parent
  (`Theme.AppCompat.Light` → `Theme.AppCompat`), cycle-safe.
- **Manifest themes**: the binary manifest's
  `application@android:theme`, per-activity themes and
  `uses-sdk@targetSdkVersion` are extracted at load and seed
  the host.
- **`Resources.Theme` objects** with an applied-style list;
  `Context.getTheme()` returns the context's theme (the
  application/activity theme applied), `setTheme` and
  `ContextThemeWrapper` (both constructor forms, `getTheme`,
  `setTheme`, `getBaseContext`) follow the platform contract:
  a wrapper's theme is its base context's theme plus its own
  style.
- **`obtainStyledAttributes`** returns a `TypedArray` backed
  by real resolution, in Android's precedence order: the
  attribute set's own values → the set's `style` reference →
  the `defStyleAttr` theme style → the `defStyleRes` style →
  the theme. `?attr/…` references chase through the theme
  (last-applied style wins); references keep their resource
  ID; strings materialise from the pool. All `TypedArray`
  getters (boolean/int/float/color/dimension — dp scaled by
  the emulated 2.0 density — resource ID, string, drawable,
  fraction, value-into-`TypedValue`) read the resolved values.
- **`TypedValue` field reads** are served from the value a
  `getValue` call filled; **`ApplicationInfo`** fields
  (`targetSdkVersion` from the manifest, package/process
  names, dirs) are served likewise — AppCompat's
  `ActionBarPolicy` branches on the real targetSdk (34).
- **`Resources.getDrawable`** returns platform-class drawable
  handles: the class is chosen from the resource itself
  (vector XML → `android.graphics.drawable.VectorDrawable`,
  shape → `GradientDrawable`, selector → `StateListDrawable`,
  colour → `ColorDrawable`, raster → `BitmapDrawable`, …).
  On API ≥ 24 (this host reports 35) AppCompat registers no
  vector delegate and expects exactly this platform
  inflation; its `checkVectorDrawableSetup` accepts the
  result.

### Theme resolution — what's NOT modelled

- **Configuration-qualified variants** (night mode, locales,
  densities): the table's default entry always wins.
- **Framework `android:` styles** are not in the APK's table,
  so ancestry chains end at framework IDs (`0x0103…`). This
  does not affect AppCompat checks: AppCompat's themes are
  the app's own resources.
- `Theme.applyStyle`'s force flag is simplified (styles
  append; later styles win per attribute, which is the
  observable part for resolution).
- Attribute *defaults from the framework* (e.g. a platform
  theme's `colorPrimary`) do not exist here; an attribute no
  style in the chain defines resolves as absent, as it would
  for an app theme that never sets it.

### The machinery the theme path turned out to need

Getting `createSubDecor` to *finish* (not just pass the
theme check) required a slice of the real window/view
system, all generic:

- **Inflation constructors**: layouts queue every view whose
  class is not a framework class; the interpreter runs its
  DEX constructor (LayoutInflater's selection order:
  `(Context, AttributeSet)`, then the 3-arg form, then
  `(Context)`) synchronously after the inflating call —
  AppCompat's widgets initialise their helpers there, and
  MaterialButton's constructor reads its styled attributes
  from the queued `AttributeSet` (an XmlParser over the
  element). A drain bug that clobbered the caller's
  `move-result` was found and fixed (results are saved and
  restored around drains).
- **A side field store** for host-modelled objects: a DEX
  widget subclass converted by its framework superclass
  constructor (AppCompatTextView & friends) keeps its fields
  in `extra_fields` instead of losing them.
- **PhoneWindow's decor model**: `getDecorView` materialises
  the decor with its `android.R.id.content` parent, tracked
  per window (AppCompat retires that ID to −1, so it cannot
  be found by search later); `Window.setContentView` installs
  into the tracked parent. `Window.findViewById` searches the
  decor.
- **DEX-first dispatch for `Activity.setContentView` /
  `findViewById`**: AppCompatActivity overrides both; the
  host's generic Activity shortcut used to claim the call, so
  the delegate never saw it and the content view never
  reached the sub-decor's ContentFrameLayout.
- **`LayoutInflater.inflate` claims only its own class** —
  it previously answered *any* `inflate` whose first argument
  was the inflater, including the static
  `ActivityMainBinding.inflate(inflater, …)`, and returned a
  bare FrameLayout as the "binding".
- **View inflation fidelity**: a fully-qualified tag *is* the
  class (Toolbar inflated as the framework Toolbar before,
  and AppCompat rightly rejected it); `<include>` splices the
  referenced layout in place; the framework view hierarchy
  table was completed (without `ScrollView → FrameLayout`,
  `instanceof ViewGroup` failed on a ScrollView root and
  ViewBinding's child search treated it as a leaf).
- **`WindowInsets`**: the `CONSUMED` static, the `Builder`,
  and zero-inset getters — AndroidX reads them in class
  initialisers. **`View.getContext`** (top activity, else the
  Application), **`View.getResources`**,
  **`Resources.getResourceName`**, compound-drawable arrays,
  **`getSystemService(Class)`** through the platform registry
  names (the returned handle carries the requested class, so
  check-casts pass), **`Collections`** singleton/empty/
  unmodifiable factories, **`ShortcutInfo.Builder`**,
  fluent **`Intent.addFlags`/`setFlags`**, and a small
  **reflection slice** (`Class.getMethod` for the framework
  methods libraries probe — currently
  `View.makeOptionalFitsSystemWindows` — plus `Method.invoke`
  for it; unknown methods still answer null, and supertypes
  are not walked).

### Coffee — the first screen renders

Launch completes with **no uncaught exception**. The
rendered content view text is the app's real main screen:

```
Turned off
This app provides a tile in the quick settings (the place
that holds the toggles for e.g. Wi-Fi and Bluetooth) that
allows you to keep the display awake without having to
change the device settings.
Coffee can be stopped by clicking on the tile or the
notification or when the screen is turned off manually.
Toggle Coffee
Add toggle to home screen
Add tile
Settings
```

The **Toggle Coffee** button's own click listener accepts a
click without faulting; the state flip itself is driven by
`CoffeeService`, which this runtime does not execute yet
(services are a ranked blocker below). One contained fault
remains from `CoffeeApplication.onCreate`:
`PreferenceManager.setDefaultValues` faults inside
`PreferenceInflater.createItem` (an NPE wrapped as an
InflateException) — the runtime contains it and the launch
proceeds, but preference-screen inflation is not yet
diagnosed.

### Diary — a diagnosis correction, then a full launch

Milestone 16 reported Diary's wall as "flexmark on a
ServiceLoader-discovered option". That was wrong on both
counts, and milestone 17's evidence corrects it:

- Diary's markdown engine is **commonmark-java + autolink**
  (`org.commonmark` / `org.nibor.autolink`), not flexmark.
- The APK contains **no `META-INF/services` entries and no
  `ServiceLoader` references at all**. The null was
  `AutolinkPostProcessor`'s constructor argument:
  `EnumSet.of(LinkType.URL, LinkType.EMAIL)` — and
  `java.util.EnumSet` was an unmodelled stub returning null.

What Diary actually needed, all generic: **`EnumSet`** (the
universe of an enum class is discovered by scanning for its
constant instances; `allOf` before `<clinit>` re-scans
lazily), **`Class.getEnumConstants`**, **`LinkedHashSet`**,
the `Collections` factories above, the **exception
hierarchy** completed (`FileNotFoundException → IOException`
— without it, Diary's own `catch (Exception)` around a
missing entry file could not match and the exception escaped
as uncaught), a **`TextView.getLayout()`** model
(`android.text.Layout` over hard lines — no measured width
exists here, so no soft wrapping; Diary's cursor scrolling
uses `getLineForOffset`/`getLineBaseline`), and the
**in-memory `java.io` layer** below.

With those, Diary's launch completes with **no uncaught
exception**: onCreate and onResume run, the options menu is
created (18 items), the missing-entry `FileNotFoundException`
is caught by the app itself, and the first screen renders
the app's bundled **help file** (`assets/help.md`, read
through `AssetManager` → `InputStreamReader` →
`BufferedReader.readLine`) parsed by the real commonmark
engine — the rendered text begins `# Diary` /
`## Android personal diary.` and runs to the full help
document.

### ServiceLoader + the in-memory file layer

- **`java.util.ServiceLoader`**: providers come from the
  APK's `META-INF/services/<interface>` entries (extracted at
  load, comments/blank lines stripped). Iteration allocates
  each provider instance and queues its no-arg constructor;
  the interpreter runs queued constructors synchronously
  before the caller continues (ServiceLoader's contract).
  Diary's launch does not exercise it (see the correction
  above); it is implemented for the apps that do.
- **`java.io`**: `FileInputStream`/`FileOutputStream`
  (truncate-on-open, append seeds the buffer),
  `ByteArrayInputStream`/`ByteArrayOutputStream`,
  `BufferedInputStream` (snapshots the wrapped stream's
  remaining bytes), `BufferedOutputStream` (forwards on
  flush/close), `InputStreamReader`/`OutputStreamWriter`,
  `FileReader`/`FileWriter`, `BufferedReader` (with
  `readLine`), `BufferedWriter`, `StringReader`/
  `StringWriter` — over a host **file store**
  (`path → bytes`) that `File.exists/isFile/length/
  createNewFile/delete` also consult. Charsets are always
  UTF-8. **`Context.getAssets()`** returns the shared
  `AssetManager`; `open` serves the APK's `assets/` bytes
  (missing names raise a catchable `FileNotFoundException`),
  `list` names an asset directory's children.

### Updated ranked blockers

1. **Services** — `startService`/`startForegroundService`
   targets are not executed (Coffee's toggle state is
   service-driven; many apps' cores are services).
2. **Preference screens** — `PreferenceInflater` item
   creation faults (Coffee's contained InflateException);
   the preference framework is only partially modelled.
3. **Native `.so` libraries** — excluded by architecture
   (no JNI); unchanged.
4. **Implicit intents / Storage Access Framework** — file
   pickers and share flows (Editor's open/save).
5. **SQLite / Room** — no database engine slice yet.
6. **Canvas/custom-view drawing and the WebView engine** —
   whole subsystems, deliberately untouched (Diary's
   MarkdownView renders text here because the app falls back
   to its text path; its HTML/WebView path is not modelled).
7. Layout geometry (measured sizes are 0; no soft text
   wrapping), disk-persisted SharedPreferences, wider
   lifecycle — fidelity items.

### Next (milestone 18 candidates)

- A service execution slice: instantiate the service class,
  run `onCreate`/`onStartCommand` on `startService`, so
  Coffee's toggle flips its state end-to-end.
- Diagnose the `PreferenceInflater.createItem` fault and
  drive Coffee's Settings screen.
- `java.util.TreeSet`; `MethodHandles.Lookup` — unchanged
  from before.

## Milestone 18 — services execute; Coffee toggles and its Settings render

Both milestone-17 leftovers fell. **Services run**: Coffee's
Toggle Coffee button drives the real `ForegroundService`
through `startForegroundService` → `onCreate` →
`onStartCommand`, and the activity's status text flips
"Turned off" → "Turned on" and back. **Preference screens
run**: the contained `InflateException` in
`PreferenceManager.setDefaultValues` is diagnosed and fixed
(five stacked generic gaps, below), `CoffeeApplication.
onCreate()` now completes, and Coffee's Settings screen
opens and renders its real preference rows — with a working
switch toggle that persists to SharedPreferences. Tests:
258 → **259 passing** (one new unit test for the
`WeakHashMap` model; the Coffee regression test was extended
in place to pin the whole arc), `npm run build` passes.

### Service model — what's modelled

- **Manifest**: the binary (and text) manifest parsers now
  collect `<service android:name>` declarations into
  `LoadedApk.services`; the runtime seeds them into the host.
- **Registry**: running services live host-side in
  `running_services`, keyed by component class descriptor,
  each with its instance, last startId, started/foreground
  flags and connection bindings. Context calls
  (`startService`, `startForegroundService`, `stopService`,
  `bindService`, `unbindService`, `Service.stopSelf` /
  `stopSelfResult`) only *record* ops into a queue — nothing
  runs DEX re-entrantly from inside a running batch.
- **Drain**: queued service ops and broadcasts drain at the
  same batch boundaries as navigation (after launch, clicks,
  menu selection, back, result delivery), alternating with
  broadcast delivery, bounded per drain.
- **Lifecycle**: an explicit-component start instantiates the
  app's Service subclass (verified against the DEX class
  hierarchy — the class must reach `android.app.Service`),
  registers the record *before* `<init>`/`onCreate` so the
  service is itself a working context, runs `onCreate` once,
  then `onStartCommand(intent, flags=0, startId)` per start;
  the returned start mode is logged by name
  (START_STICKY etc.). `stopService` dispatches `onDestroy`
  (deferred while bindings exist — it only clears the
  started flag); `stopSelfResult` honours the startId check.
  `bindService` creates the service without `onStartCommand`,
  delivers `onBind`, and calls the connection's
  `onServiceConnected`; `unbindService` deliberately does
  **not** deliver `onServiceDisconnected`, per Android.
- **Foreground**: `startForeground(id, notification)`
  records the (id, notification) pair and marks the record
  foreground — logged, not rendered.
- **Broadcast slice**: `registerReceiver` (all overloads;
  the null-receiver sticky-query form answers null),
  `unregisterReceiver`, `sendBroadcast` /
  `sendOrderedBroadcast` queue intents; delivery matches the
  intent's action against registered receivers' `IntentFilter`
  actions and dispatches `onReceive` by virtual dispatch
  between batches. `IntentFilter` is a real host object
  (actions recorded; categories/data/priority accepted and
  ignored).
- **Not modelled** (documented in the runtime): implicit
  service intents (logged, answered null); binder IPC beyond
  the `onBind` object itself; process separation; sticky
  service restart after death; broadcast priorities and
  ordered-broadcast results; alarms / JobScheduler execution;
  quick-settings TileService driving.

### Coffee toggle — end-to-end evidence

Clicking Toggle Coffee runs
`ForegroundService.Companion.changeState`, whose real code
reads the last status and calls
`ContextCompat.startForegroundService`. The drain then logs
`service: created …ForegroundService`,
`service: startForeground(id=1)`, `onCreate()`, and
`onStartCommand(startId=1, foreground=true) -> START_STICKY`;
the app shows its "Turned on" toast and the status text
flips to **"Turned on"** (the flip channel is
`CoffeeApplication`'s observer list — plain DEX). A second
click runs `stopService` → `onDestroy`, the registry
empties, and the status returns to **"Turned off"**. The
regression test asserts all of it, including the service's
presence in `running_services` between the clicks.

### PreferenceInflater — the diagnosis (five stacked causes)

The contained `InflateException` was an NPE inside
`androidx.preference.PreferenceInflater.createItem` at the
`Constructor.setAccessible` call. Fixing that exposed four
further gaps behind `findPreference` returning null; all
five are generic:

1. **No `java.lang.reflect.Constructor` model** —
   `Class.getConstructor` fell through to the generic stub
   and answered null, so AndroidX NPE'd on `setAccessible`.
   Fixed with reflection over the DEX: `Vm::new` indexes
   every class's declared constructors; `getConstructor` /
   `getDeclaredConstructor` return real Constructor objects
   (a miss raises a catchable `NoSuchMethodException`, never
   null), and `newInstance` allocates the instance and runs
   the real DEX `<init>` (queued through the synchronous
   constructor drain, selected by exact parameter match).
2. **Document string-pool bug in TypedArray materialisation**
   — literal strings in a compiled XML document are indices
   into the *document's* string pool, but materialisation
   resolved them against the *resources.arsc* pool, so
   `android:key="allow_dimming"` materialised as an unrelated
   table string. (Reference-typed attributes were unaffected,
   which is why layouts rendered fine.) `attr_set_of` now
   carries each attribute's literal string through to
   `obtain_styled`, which prefers it for TYPE_STRING slots.
3. **Host dispatch hijacked DEX statics** — the HLE is
   consulted before DEX dispatch for every invoke kind, and
   receiver-kind handlers key on the first argument's object
   kind, so the DEX static `TypedArrayUtils.getString(
   TypedArray, int, int)` was answered as if it were
   `TypedArray.getString(int)`, silently dropping the
   two-index fallback logic AndroidX relies on. Now an
   invoke-static on a non-boot-classpath class with an exact
   DEX definition executes in the VM first (mirroring the
   existing `<init>` precedent).
4. **`TextUtils` unmodelled** — `PreferenceGroup.
   findPreference` compares keys via the framework static
   `TextUtils.equals`, which stubbed to constant false, so
   no key could ever match. `equals`, `isEmpty`,
   `isDigitsOnly`, `nullIfEmpty`, `getTrimmedLength`,
   `concat` and `join` are now answered exactly.
5. **`java.util.WeakHashMap` unmodelled** —
   `SafeIterableMap`'s iterator registry is a WeakHashMap
   whose `keySet()` stubbed to null. Modelled with
   **identity** key comparison (the class's defining trait);
   entries are strongly held (no GC expunging — documented
   simplification), with the standard Map surface and views.

Supporting fixes on the same path: **class-object identity**
(`alloc_class` canonicalises through a cache, and
`Object.equals`/`hashCode` on non-Instance host objects
answer identity semantics — `InitializerViewModelFactory`
compares Class objects); **InnerClass annotation parsing**
(the DEX `dalvik.annotation.InnerClass` accessFlags now feed
`Class.getModifiers`, with real `Modifier` statics —
AndroidX's fragment-recreation check rejected every fragment
without them); **framework static objects** (`Boolean.TRUE`/
`FALSE` singletons, primitive `TYPE` Class objects);
**snapshot iterators** for DEX lists inheriting a framework
iterator (Kotlin's `ArrayDeque` extends `AbstractList`, whose
`iterator()` has no DEX body — `size()`/`get(int)` are called
synchronously and copied into a host snapshot); a
**`java.util.UUID` model** (`Fragment.<init>` stringifies a
random UUID); the AndroidX `PreferenceManager.
getDefaultSharedPreferences` arm; `Notification$Builder` +
`PendingIntent` (the foreground-service notification path);
and AOSP `TypedValue.coerceToString` semantics in
`TypedArray.getString` (an int-typed `defaultValue` now
reads back as `"0"`, so the `timeout` ListPreference default
persists).

### Lifecycle completion + view-creation support

Fragment views never appeared because the runtime never
dispatched **`Activity.onStart`** — `FragmentActivity.
onStart` is what advances the FragmentManager to
VIEW_CREATED. The lifecycle is now complete and in Android's
order: entry runs onCreate → onStart → onResume and then the
covered activity's onStop; returns run onPause → onRestart →
onStart → onActivityResult → onResume → the finished
activity's onStop/onDestroy. Callbacks still dispatch only
when the app class overrides them, so the milestone-10
pinned sequences are unchanged. Along the fragment
view-creation path: `LayoutInflater.cloneInContext` returns
the (stateless) host inflater instead of null, a
**`ViewConfiguration`** model answers AOSP's scaled values
at the emulated density, **`DisplayMetrics`** fields are
served (1080×1920 @ 320 dpi), the **accessibility** system
service reports its real class (RecyclerView's constructor
casts it), and `android.database.Observable.mObservers`
answers field reads with a live empty list (the framework
class's own constructor never runs for DEX subclasses, and
its register/notify methods are stubbed no-ops, so the list
is always empty in practice).

### Preference screens — how far Settings gets

`PreferenceActivity` enters, `MainSettingsFragment` is
added by the real FragmentManager code, its RecyclerView is
created, and `PreferenceGroupAdapter` binds over the
inflated `xml/pref_main` screen. The runtime snapshots
DEX-implemented RecyclerView adapters the same way it
snapshots ListView adapters (via `getItemCount`/`getItem`),
and a Preference item renders as `Title: summary` with a
`[x]`/`[ ]` prefix for two-state preferences. Coffee's
Settings renders exactly:

```
Stop Coffee automatically: Not set
[ ] Allow screen dimming: Screen will be dimmed based on the system screen timeout
[ ] Alternate mode: Turn on alternate mode only if Coffee doesn't keep the screen on; other features may not work. The alternate mode will temporarily increase the system screen timeout.
About Coffee
```

The stretch goal works: `AppRuntime::click_preference(key)`
finds the snapshotted Preference by key and runs its real
`performClick()` — toggling "Allow screen dimming" persists
`allow_dimming = true` in the
`com.github.muellerma.coffee_preferences` store and the row
re-renders as `[x] Allow screen dimming`. Not modelled:
the ListPreference/EditTextPreference *dialog* editors
(the rows render and the values persist; the chooser
dialogs don't open yet), and PreferenceCategory headers
render as blank rows.

### Updated ranked blockers

1. **Native `.so` libraries** — excluded by architecture
   (no JNI); unchanged.
2. **Implicit intents / Storage Access Framework** — file
   pickers and share flows (Editor's open/save).
3. **SQLite / Room** — no database engine slice yet.
4. **Canvas/custom-view drawing and the WebView engine** —
   whole subsystems, deliberately untouched.
5. **Service fidelity** — binder IPC beyond the `onBind`
   object, process separation, sticky restart, ordered
   broadcasts, TileService driving.
6. **Preference dialogs** — ListPreference/EditTextPreference
   chooser dialogs; category headers as blank rows.
7. Layout geometry (measured sizes are 0), disk-persisted
   SharedPreferences — fidelity items.

### Next (milestone 19 candidates)

- Preference chooser dialogs (ListPreference first — it
  reuses the AlertDialog item machinery).
- `java.util.TreeSet`; `MethodHandles.Lookup` — unchanged
  from before.
- A third-party app that leans on SQLite, to scope the
  database slice honestly.

## Milestone 19 — a real SQLite slice; uhabits (Loop Habit Tracker) runs on it

The top generic blocker from milestone 18 was "no SQLite".
This milestone builds the database layer as three honest
pieces — a real SQL engine, the Android database API surface
over it, and a real third-party app that exercises both —
plus the long tail of generic gaps that app (Kotlin, Dagger,
AppCompat, kotlinx-coroutines, reflection-heavy) exposed.

### The SQL engine (`src/android/sqlite.rs`)

A hand-written tokenizer + recursive-descent parser +
executor over in-memory tables — not string matching.
Stores are per database name and live for the `AppRuntime`
session (no disk persistence; the browser build has no
filesystem to persist to, and the store API is shaped so a
backing store could be added later). Values are
`INTEGER`/`REAL`/`TEXT`/`BLOB`/`NULL` with simple column
affinity (INTEGER/REAL/TEXT/NONE by declared type), rowids
with `INTEGER PRIMARY KEY [AUTOINCREMENT]` as a rowid alias,
and SQLite-worded constraint errors (`UNIQUE constraint
failed: Habits.name (code 1555)`).

| Area | Real | Unsupported (fails loudly, naming the query) |
|---|---|---|
| DDL | `CREATE TABLE` (types, PK incl. table-level, `NOT NULL`, `UNIQUE`, literal `DEFAULT`s incl. `CURRENT_TIMESTAMP`), `DROP TABLE`, `CREATE INDEX` (parsed, registered, no-op), `DROP INDEX`, `ALTER TABLE … ADD COLUMN` / `RENAME TO` / `RENAME COLUMN` | `CREATE VIEW`/`TRIGGER`, `ALTER … DROP COLUMN` |
| DML | `INSERT`/`REPLACE` (column lists, multi-row `VALUES`, `INSERT INTO … SELECT`, `OR REPLACE`/`OR IGNORE`), `UPDATE … SET … [WHERE]`, `DELETE … [WHERE]`, both with affected counts | — |
| SELECT | projection (`*`, aliases, `DISTINCT`), `WHERE` (`=`,`!=`,`<`,`>`,`<=`,`>=`, `IS [NOT] NULL`, `LIKE`, `IN` list/subquery, `BETWEEN`, `AND`/`OR`/`NOT`, arithmetic, `||`), scalar subqueries, `EXISTS`, `GROUP BY` + `COUNT`/`SUM`/`AVG`/`MIN`/`MAX`/`TOTAL`/`GROUP_CONCAT`, `HAVING`, `ORDER BY`, `LIMIT`/`OFFSET` | JOINs, `WITH`/CTEs, `CASE`, `CAST`, correlated subqueries |
| Functions | `length`, `lower`, `upper`, `substr`, `instr`, trim family, `replace`, `coalesce`, `ifnull`, `nullif`, `abs`, `round`, `typeof`, `hex`, `randomblob`, `zeroblob` | the rest |
| Other | `PRAGMA user_version` (read/write), `PRAGMA table_info`, `BEGIN`/`COMMIT`/`ROLLBACK` | other pragmas |

Transactions are honest: `BEGIN` pushes a deep snapshot of
the store; `ROLLBACK` (or `endTransaction` without
`setTransactionSuccessful`) restores it. Anything outside
the table above raises `SQLiteException` (or
`SQLiteConstraintException` for constraint failures) with
the offending SQL in the message — never silently wrong
rows. Two engine bugs were found by the new tests and fixed
generically: `UPDATE` consumed `?` binds WHERE-before-SET
(Android's `update()` shape silently matched zero rows), and
unaliased aggregate columns are now labelled with their
call text (`count(*)`), as SQLite does.

### The Android API surface (`src/android/hle_db.rs`)

- `SQLiteOpenHelper`: construction records (context, name,
  version); `getWritableDatabase`/`getReadableDatabase` run
  Android's callback order — `onConfigure` → `onCreate` /
  `onUpgrade` / `onDowngrade` → `onOpen` — through real DEX
  dispatch. The version stamp lands only **after** the
  version callback returns, as on Android (uhabits' opener
  `setVersion(8)`s a base version inside `onCreate`, then
  migrates upward itself; stamping early corrupted that).
- `SQLiteDatabase`: `execSQL` (both forms), `rawQuery` /
  `query` (full overload family, `selectionArgs` binding),
  `insert`/`insertOrThrow`/`replace`/`insertWithOnConflict`,
  `update`/`delete` with where-args, `compileStatement` +
  `SQLiteStatement` (bind*/execute/executeInsert/
  executeUpdateDelete/simpleQueryForLong/String),
  transactions, `getVersion`/`setVersion`, WAL toggles as
  accepted no-ops.
- `Cursor`: a snapshot-backed real object — `moveToFirst`/
  `moveToNext`/`moveToPosition`, `getCount`,
  `getColumnIndex[OrThrow]`, typed getters with
  `AbstractCursor`-style conversions and
  `CursorIndexOutOfBoundsException`.
- `ContentValues` as a real map object; `Context.
  getDatabasePath` / `openOrCreateDatabase` /
  `deleteDatabase` / `databaseList` share the same stores.

### The target app: uhabits 2.3.2

Loop Habit Tracker (`org.isoron.uhabits`, versionCode
20302, Apache-2.0, 10,757,869 bytes from F-Droid; single
`classes.dex`, zero native libraries, no Play Services) —
chosen because `HabitsDatabaseOpener` extends
`SQLiteOpenHelper` directly (helper version 25), not Room.
Three Room-based F-Droid candidates were rejected first
(Secuso's Notes / To-Do List / Activity Tracker). The APK
is committed as `testdata/uhabits.apk` under its Apache-2.0
redistribution terms (see `testdata/README.md`) and pinned
by `thirdparty_uhabits_apk_runs_on_sqlite`.

Verified end-to-end (the regression test asserts each):

- `HabitsApplication.onCreate()` completes — Dagger graph,
  coroutines (`Dispatchers.Main` resolves), and the full
  database lifecycle: the app loads its migration scripts
  as **classpath resources** (`/migrations/09.sql` …
  `25.sql`) and the engine replays the whole v9→25 chain
  (DQS string literals, subqueries, `ALTER TABLE`, index
  DDL) ending at tables `Habits`, `Events`, `Repetitions`,
  store version 25.
- First screen: `ListHabitsActivity` (reached through a
  launcher **activity-alias**, now resolved to its
  `targetActivity`) runs onCreate/onStart/onResume, builds
  its options menu, and — first run — navigates to the
  AppIntro intro, whose full layout inflates and attaches.
- Skipping the intro returns to the habit list, which
  renders its **DB-driven empty state** ("You have no
  active habits") from `Repository.findAll` over the
  migrated store, with the real menu ("Add habit",
  "Settings", …).
- The add-habit write flow stops one step later:
  "Add habit" dispatches correctly
  (`ListHabitsMenuBehavior.onCreateHabit`), but the habit-
  type chooser is a **DialogFragment**, and fragment
  transactions enqueued through `FragmentManager` never
  execute in the current fragment model — the fragment is
  instantiated, its dialog never materialises. That is a
  fragment-subsystem gap, not a database one; the write
  path itself is covered at the API level by the
  `hle_db` roundtrip tests (insert/update/delete/cursor/
  transaction rollback).

### Generic gaps the app forced (all fixed generically)

- **Field + method reflection completed**: DEX field
  definitions and field annotations are parsed
  (`Class.getDeclaredFields`/`getField(s)`), `Field.get/set`
  + typed accessors run over the same storage as
  `iget`/`iput`; annotation instances answer element values
  with **`AnnotationDefault` fallbacks** and class-level
  annotations are parsed (`getAnnotations`/`getAnnotation`)
  — uhabits' `Repository` reads its table/column mapping
  reflectively. `Method.invoke` now executes (DEX targets
  through a bounded interpreter drain; framework targets
  re-dispatched), and `getMethod(s)`/`getDeclaredMethod(s)`
  consult the DEX method table.
- **`java.util.stream` + `Optional`**: host pipelines
  (`Stream.of`/filter/map/flatMap/skip/limit/distinct/
  sorted, `Collectors` factories) evaluate eagerly;
  function-carrying pipelines run their lambdas through
  the interpreter; foreign collectors are driven through
  the real supplier/accumulator/finisher protocol.
- **Atomic family** (`AtomicInteger`/`Long`/`Boolean`/
  `Reference` + the field updaters) with real CAS
  semantics; **`Enum.valueOf(Class, String)`** over the
  live enum universe; **`java.util.TimeZone`** (UTC model);
  **`java.lang.Runtime`** singleton + memory constants;
  **classpath resources** (`Class.getResourceAsStream` over
  non-asset APK entries); **Context directory getters**
  returning real `File` objects; `TimeUnit` as a builtin
  enum; `Typeface` factories; `Animator` factories
  (accepted, never ticked); `WindowInsetsController`.
- **`class_is_a` interface walk ungated**: interface checks
  now walk the whole superclass chain unconditionally
  (fixes an AppCompat `Window$Callback` cast reached via a
  DEX interface).
- **LayoutInflater**: `inflate(res, parent)` (2-arg) now
  actually attaches the inflated root to the parent.

Tests: 259 → 276 (`cargo test --lib`), full `cargo test`
green. New: 12 engine tests (incl. a replay of the
constructs in uhabits' migration chain), 4 HLE
database-surface tests, the uhabits end-to-end test.

### Updated ranked blockers

1. **Native `.so` libraries / JNI** — architectural,
   unchanged; still the hard wall for most Play-store apps.
2. **Fragment transaction execution** — `DialogFragment`
   dialogs (uhabits' add-habit chooser) and other
   asynchronously-committed fragment work never execute;
   fragments render when driven synchronously by the
   activity lifecycle, but the `FragmentManager` pending-
   action queue is not drained.
3. **Implicit intents / Storage Access Framework** —
   file pickers and share flows (Editor's open/save).
4. **Room** — the codegen+reflection surface over this
   milestone's engine is now a smaller, separate project.
5. **Canvas/custom-view drawing and the WebView engine** —
   whole subsystems, deliberately untouched.
6. **Service fidelity** — binder IPC beyond the `onBind`
   object, process separation, sticky restart, ordered
   broadcasts, TileService driving.
7. **Preference dialogs** — ListPreference/
   EditTextPreference chooser dialogs; category headers
   as blank rows.
8. Fidelity items: layout geometry (measured sizes are
   0), disk-persisted SharedPreferences and databases,
   `IntStream`/Spliterator plumbing, animator playback,
   real time zones (all zones modelled as UTC).

### Next (milestone 20 candidates)

- Drain `FragmentManager` pending transactions (unlocks
  DialogFragment dialogs across apps).
- Preference chooser dialogs (ListPreference first).
- A Room-based app on top of the milestone-19 engine.

## Milestone 20 — FragmentManager transactions + DialogFragment; uhabits' add-habit flow completes

Milestone 19's stop point was precise: "Add habit" dispatched,
but the habit-type chooser is a `DialogFragment` whose
`FragmentManager` transaction never executed. This milestone
builds the missing machinery — pending transactions, the
fragment lifecycle, plain-dialog materialisation, `AsyncTask`
— and the four generic bugs the flow exposed on the way
(`Handler.post` dropping runnables, `Collections.
synchronizedMap` stubbed to null, `Object.equals` on
strings answering by identity, and the wasm stack
overflowing on a third-party launch). The uhabits add-habit
flow now runs end to end, and the demo gained a built-in
APK list so the real APKs are one tap away.

### Transaction execution (`src/android/hle.rs`, `runtime.rs`)

- **Framework `FragmentManager` as host state**: `getSupportFragmentManager`
  / `getFragmentManager` return manager objects recorded
  against their activity; `FragmentTransaction` records
  ops (`add`, `replace`, `remove`, `show`/`hide`,
  `detach`/`attach`, `runOnCommit`) and `addToBackStack`
  names. `commit()` / `commitAllowingStateLoss()` /
  `commitNow()` enqueue a `PendingFragmentTransaction`
  in commit order; the runtime executes them at batch
  boundaries in `drain_deferred` — the drain pattern used
  for navigation and services (documented divergence:
  `commitNow` is not synchronous inside the call, because
  HLE methods cannot run DEX code).
- **Lifecycle in Android's order**: added fragments run
  `onAttach → onCreate → onCreateView` (the returned view
  is inflated into the container in the host view tree) `→
  onViewCreated → onStart → onResume`, aligned with the
  host activity's state; removal reverses (`onPause →
  onStop → onDestroyView → onDestroy → onDetach`).
  `findFragmentById` / `findFragmentByTag` consult the
  live registry; `Replace` expands to remove+add at
  execution; inverse ops are recorded for the back stack.
  Faults inside a fragment callback are contained and
  logged, not fatal to the runtime.
- **Back**: `AppRuntime::back` dismisses a showing
  cancelable dialog first; then the AndroidX back stack
  (the top activity's `getBackStackEntryCount()` > 0 →
  dispatch its `onBackPressed` chain, which pops in DEX);
  then the framework back stack (`pop_framework_back_stack`);
  then the existing activity-finish path.
- **Dialogs are modal for clicks and text**: `click`,
  `set_view_text` and `view_text` search a showing plain
  dialog's tree before the activity's content view; new
  host APIs `dialog_rows()` and `click_dialog_row(label)`
  expose the dialog's tappable rows by their rendered
  first line (what a user sees as the chooser's options).

### DialogFragment materialisation

- **AndroidX path is real DEX**: `DialogFragment.show`
  runs the AndroidX fragment transaction machinery
  (its `scheduleCommit` posts `mExecCommit` to the host
  handler); the dialog's `AppCompatDialog` (a DEX class
  extending `android.app.Dialog`) is materialised by
  `fragment_dialog_setup`/`fragment_dialog_show`, with
  `onCreateDialog` honoured when overridden and
  `onCreateView` content installed as the dialog's content
  otherwise. `dismiss()` removes the fragment and its
  transaction. `getDialog()` answers the materialised
  dialog.
- **Plain `android.app.Dialog` model** (`PlainDialogState`):
  content, title, owner activity, cancelable flag,
  `OnShow`/`OnCancel`/`OnDismiss` listener deliveries
  queued as `pending_dialog_events` and drained with the
  rest of the main-looper work. `dialog_lines` renders a
  showing dialog's title + content lines into the canvas
  text, so a chooser's rows are visible and clickable.

### Handler messages + AsyncTask — the looper grows up

The fragment work forced the main looper to become real:

- **`Handler.post`/`postDelayed`/`sendMessage`/`sendEmptyMessage`**
  now queue instead of dropping: `pending_messages` /
  `pending_empty_messages` drain in `drain_deferred`,
  delivering `Runnable` callbacks or the handler's own
  `handleMessage` (DEX-subclassed handlers resolve; a
  plain `Handler`'s messages are dropped, as a real looper
  would deliver them to the base no-op). `removeCallbacks`
  dequeues; `hasCallbacks`/`hasMessages` answer from the
  queues. The pre-existing `View.post` already queued;
  `Handler.post` dropping was the milestone-19 stop point's
  root cause — `FragmentManager.scheduleCommit` posts
  `mExecCommit` and it vanished.
- **`AsyncTask` lifecycle** (`pending_async_tasks`):
  `execute` / `executeOnExecutor` queue the task; the
  drain runs `onPreExecute → doInBackground(params) →
  onPostExecute(result)` (or `onCancelled` when cancelled
  first), with faults contained — on a real device an
  exception in `doInBackground` is captured by the task's
  future and surfaces only through `get()`. `isCancelled`
  / `cancel` are modelled; `get()` is not (blocking on a
  result the drain has not produced has no honest
  single-threaded meaning, and apps that call it on the UI
  thread deadlock on a real device too).

### Generic bugs the flow exposed (all fixed generically)

1. **`Collections.synchronizedMap/Set/List/...` stubbed to
   null** — AndroidX's `FragmentManager` constructor stores
   `Collections.synchronizedMap(new HashMap<>())` for its
   back-stack/result maps; the stubbed null made the first
   fragment destroy throw `NullPointerException:
   Map.values() on a null receiver`. The wrappers now
   return the delegate (single-threaded interpreter: the
   mutex is transparent), alongside the existing
   `unmodifiable*` leniency.
2. **`Object.equals` on strings answered by identity** —
   `Intrinsics.areEqual` calls `Object.equals`, whose
   method reference names `Object`, so the String handler
   (keyed on the declaring class) never claimed it and the
   generic handler compared object identity. Two distinct
   `"id"` strings compared unequal, so uhabits'
   `Repository.getIdField` threw `RuntimeException: Field
   not found: id` even though every field and its `@Column`
   annotation were present. `try_invoke_string` now also
   answers `Object`-declared `equals`/`hashCode`/`toString`
   when the receiver is a host string; non-string receivers
   fall through unchanged.
3. **`SystemTime::now()` panics on wasm** — uhabits' launch
   trapped with `RuntimeError: unreachable` in the
   Node/browser wasm (while the same code passes natively,
   release, in 8 s). A dev wasm build with named functions
   showed the trap is a Rust panic in
   `std::time::SystemTime::now`, called from
   `hle_calendar::now_millis` — std has no OS clock on
   wasm32-unknown-unknown, and the `unwrap_or(0)`
   fallbacks never run because the call panics instead of
   returning `Err`. All wall-clock reads now route
   through `now_millis()` / `now_nanos()` in
   `hle_calendar.rs`, which read `Date.now()` through
   js_sys on wasm (new `js-sys` dependency) and
   `SystemTime` elsewhere; the same fix covers the
   `randomblob`/`CURRENT_TIMESTAMP` seeds in `sqlite.rs`
   and the `UUID.randomUUID` seed in `hle.rs`. A first
   suspect — the wasm32 default 1 MiB stack vs the
   interpreter's deep DEX-dispatch recursion — was ruled
   out by the named trap, but `.cargo/config.toml` still
   raises the wasm stack to 8 MiB (`-z
   stack-size=8388608`, matching the native thread stack)
   as headroom for those call chains; CI picks it up from
   the repo.

### The uhabits flow, step by step (verified)

`thirdparty_uhabits_apk_runs_on_sqlite` (extended) asserts
each step; the earlier probe `tests/uhabits_probe.rs` was
removed once the regression test covered it:

- Menu → "Add habit" dispatches; the chooser
  `DialogFragment` materialises with rows **"Yes or No"**
  (e.g. "Did you wake up early today? …") and
  **"Measurable"** (e.g. "How many miles did you run
  today? …").
- Choosing "Measurable" opens `EditHabitActivity`, which
  renders the full form (Save / Name / Color / Question /
  Frequency / Every day / Unit / Target / Target Type /
  At least / Reminder / Off / Notes).
- Typing name "Morning run" and target "10" (a measurable
  habit's `validate()` rejects an empty target — the first
  save attempt correctly did nothing), then Save: the
  app's `CreateHabitCommand` runs on an `AsyncTask`, the
  editor finishes, and `SELECT name FROM Habits` returns
  `Text("Morning run")` in `uhabits.db`.
- One honest gap remains in the flow: the list's own
  refresh after the save does not re-render the new row in
  the canvas (its refresh task fails on the pre-existing
  `AutoBackup` NPE — `Context.getFilesDir()` returns
  null — and the adapter's rows are not rebuilt from the
  new data). The database row is the assertion; the
  re-render is milestone-21 work, not a silent pass.

### Demo: built-in APK list (no file picker)

The live demo had only "Load APK" (file picker) + "Run
APK (HLE)" — the real APKs could not be tried directly.
Now the APK player section lists 13 built-in APKs as
buttons (name + size + a tooltip blurb); tapping one
fetches it and opens it through the same `openApk()`
the file picker uses.

- **Hosting choice: bundle in the Pages site.** The APKs
  are already in the repo under `testdata/` (13 files,
  ~14 MB total; uhabits alone is 10.7 MB). A build step
  (`scripts/copy-apks.mjs`, run by `npm run build:apks`
  and by the Pages workflow before `vite build`) copies
  them into `public/apks/`, which Vite ships verbatim to
  `dist/apks/`; the list fetches them same-origin as
  `apks/<file>.apk`. No extra hosting, no CORS, no
  raw.githubusercontent dependency — and `testdata/`
  stays the single source of truth (`public/apks/` is
  generated and gitignored). Fetching from raw GitHub
  was considered and rejected: same-origin is simpler and
  the site is already the deployment.
- **Verification**: `scripts/verify-demo.mjs` serves
  `dist/` over HTTP and checks the page, the list in the
  bundle, every APK fetchable at its list path with the
  exact `testdata` byte size, then launches APKs through
  the built wasm on the HTTP-fetched bytes. Real-hello
  launches ("Real APK: sum=14999999921 caught=/ by zero"),
  real-layout launches ("Enter your name / Greet"),
  Editor launches, and uhabits launches (see the wasm
  stack fix above).

Tests: `cargo test --lib` 276 passing (the uhabits test
grew the full flow; count unchanged — one test extended,
none added). `npm run build` passes; `node
scripts/verify-demo.mjs dist real-hello real-layout editor
uhabits` passes end to end.

### What's real vs not (fragment model)

- Real: framework + AndroidX fragment transactions at
  drain points, full lifecycle order, `DialogFragment`
  show/dismiss, back-stack pops via `back()`, plain-dialog
  modality, `AsyncTask` lifecycle, `Handler` message
  queues.
- Not modelled: child fragment managers (a fragment's own
  `getChildFragmentManager`), fragment results
  (`setFragmentResult` / listeners), shared-element
  transitions, `FragmentFactory` / instantiation by class
  name for fragments the host has never seen, `AsyncTask.
  get()`, `commitNow` synchrony, `View.post` on detached
  views, the list's post-save adapter re-render (see
  above), and `Context.getFilesDir()` (returns null —
  the `AutoBackup` NPE it causes is caught by the app's
  task runner and logged as "TaskRunner failed").

### Updated ranked blockers

1. **Native `.so` libraries / JNI** — architectural,
   unchanged; still the hard wall for most Play-store apps.
2. **Implicit intents / Storage Access Framework** —
   file pickers and share flows (Editor's open/save).
3. **Room** — the codegen+reflection surface over the
   milestone-19 engine is now a smaller, separate project.
4. **Canvas/custom-view drawing and the WebView engine** —
   whole subsystems, deliberately untouched.
5. **Service fidelity** — binder IPC beyond the `onBind`
   object, process separation, sticky restart, ordered
   broadcasts, TileService driving.
6. **Preference dialogs** — ListPreference/
   EditTextPreference chooser dialogs; category headers
   as blank rows.
7. **The habit list's post-save refresh** — the new row is
   in the database but the list does not re-render it
   (adapter refresh + the `getFilesDir` null behind the
   `AutoBackup` failure).
8. Fidelity items: layout geometry (measured sizes are
   0), disk-persisted SharedPreferences and databases,
   `IntStream`/Spliterator plumbing, animator playback,
   real time zones (all zones modelled as UTC).

### Next (milestone 21 candidates)

- List adapter refresh after a data change (uhabits'
  post-save re-render) + `Context.getFilesDir()`.
- Preference chooser dialogs (ListPreference first).
- A Room-based app on top of the milestone-19 engine.
