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
- [x] **Virtual dispatch**: `invoke-virtual` / `invoke-interface` (and `/range` forms) resolve against the receiver's runtime class, walking the superclass chain matching name + prototype — overrides win, and methods defined only on a base class are found on subclass instances. A null receiver raises `NullPointerException`. `invoke-super` starts resolution at the superclass of the calling class (anchored on the executing frame's method class — the resolved defining class when the method was itself dispatched, otherwise the reference class; documented approximation). `invoke-direct` / `invoke-static` keep exact method-idx resolution. HLE dispatch for `java`/`android` stub classes still runs first. Interface *default* methods are resolved since milestone 10 (see the milestone-10 section below).
- [x] `instance-of` (0x20, 22c): real implementation on the hierarchy — null → 0; arrays are instances of `Object`/`Cloneable`/`Serializable`, and since milestone 13 of the array types their component types make them instances of (see the milestone-13 section below).
- [x] `check-cast` (0x1f) is no longer a soft no-op: a failed check raises a catchable `ClassCastException` ("<src> cannot be cast to <dst>") through the milestone-4 machinery.
- [x] **Binary AXML**: `AndroidManifest.xml` is parsed for real (string pool — UTF-16 and UTF-8 — plus a start/end-element chunk walk): package name, and the activity carrying a MAIN/LAUNCHER intent-filter, resolved to a DEX descriptor. The text-manifest fixture format still works.
- [x] **Activity launch path**: when the manifest's launcher activity is an `android.app.Activity` subclass in the DEX, `AppRuntime::launch` instantiates it and calls `onCreate(android.os.Bundle)` (a stub Bundle object) through the new virtual dispatch, logging logcat-style lines (package, activity, onCreate). Minimal real view surface in the HLE host (`HleObject::View`): `TextView.setText`/`getText`, `ViewGroup.addView`, `getChildCount`/`getChildAt` keep real state; `Activity.setContentView(View)` stores the view tree and renders its text (depth-first) to the canvas/VRAM text path. Stubbed at milestone 5: `setContentView(int)` (no XML layout inflation), `setOnClickListener` (listener recorded, never invoked — no event loop), `Bundle` getters, cosmetic view setters (`setOrientation`, `setVisibility`, …) as no-ops. The `setContentView(int)` / `findViewById` / click-delivery stubs were implemented for real in milestone 7 (below).

Covered end-to-end by the `activity` fixture (`build_activity_dex` / `build_activity_apk`, whose manifest is real binary AXML written by a fixture builder): `MainActivity extends BaseActivity extends Activity` overrides `onCreate` and `title()`; onCreate composes a StringBuilder string from the override (`main-title`) and a base-only method (`from-base`), sets it on a TextView inside a LinearLayout, and calls `setContentView` — the rendered canvas text is `Activity: main-title / from-base`. A `CastChecks.main` in the same DEX prints instance-of results `1, 1, 0, 1, 1, 0` (including a DEX-declared interface match and the null case) and catches the `ClassCastException` from a bad check-cast, printing `cast-caught, done`. The DexBuilder now emits true virtual methods, interface type lists, and class access flags.

Fork milestone 6 additions (a real Android-SDK-built APK, end to end):

- [x] **Real-toolchain proof**: `testdata/real-hello.apk` is compiled from Java sources (`examples/real-hello/`) with Temurin JDK 21 + Android SDK build-tools 35.0.0 (aapt2 → javac → d8 → zipalign → apksigner) and runs through the launch path in the Rust test `real_sdk_apk_launches_and_renders`: binary-AXML manifest → launcher `MainActivity` → constructor → `onCreate` → `setContentView`, rendering `Real APK: sum=14999999921 caught=/ by zero` and `Tap me`.
- [x] **DEX constructors execute (bug fix)**: the HLE host stubs every `<init>`, and that stub ran *before* DEX resolution, so constructors of classes defined in the APK (app classes, bundled libraries) never executed — field initializers silently did not run. An `invoke-direct`/`invoke-direct/range` `<init>` with an exact DEX hit now runs in the VM; framework constructors (never present in an app DEX) keep hitting the HLE stub. The real APK proves it: its `long` field initializer lives in `<init>`, and the expected sum only appears when the constructor runs.
- [x] **Activity instantiation runs `<init>`**: `AppRuntime`'s launch path now executes the activity class's own no-arg `<init>` to completion before dispatching `onCreate`, as Android does; a constructor fault stops the launch instead of being papered over.
- [x] **Web UI wiring**: new wasm exports (`hle_load_apk`, `hle_launch_apk`, `hle_apk_info`, `hle_logs`, `hle_content_text`) drive the fork's `AppRuntime` from the page: loading an APK prefers the HLE launch path and shows the logcat-style launch log plus the rendered content-view text in the phone stage; the upstream apkrt player remains the fallback (and the only path when the HLE loader rejects the APK).

Fork milestone 7 additions (resources, layout inflation, click delivery):

- [x] **resources.arsc reader**: the APK loader now extracts `resources.arsc` and the compiled `res/**.xml` files and parses the table with the crate's existing `apkrt::arsc::ResTable` (the HLE runner reuses the apkrt player's parsers instead of duplicating them; `src/android/res.rs` is the scoped wrapper). It resolves resource ID → (type name, entry name), ID → string value following `@string` reference chains, and ID → layout file path. Configuration picking is the parser's "default phone" scoring.
- [x] **Binary layout inflation**: `Activity.setContentView(int)` resolves the layout ID to its compiled AXML (`apkrt::binxml::parse_axml`) and builds a real view tree. Tags real: `LinearLayout`, `FrameLayout`, `RelativeLayout`, `ScrollView`, `ListView`, `View`, `ViewGroup`, `TextView`, `Button`, `EditText`, `ImageView`, plus fully-qualified custom view class names (kept as their real descriptor). Attributes real: `android:id` (the reference value is the resource ID) and `android:text` (literal / pool string / `@string/…` reference). Parsed but intentionally not modelled (text-only renderer, no layout engine): `layout_width`/`layout_height`/`layout_weight`/`layout_margin*`, `orientation`, `hint`, `gravity`, padding, backgrounds. A TextView-family view with no `android:text` gets the real Android default text `""`, never null.
- [x] **findViewById**: views carry their resource ID (`HleObject::View.id`; `View.setId`/`getId` are real too). `Activity.findViewById(int)` and `View.findViewById(int)` depth-first search the content tree / subtree and return the actual view object (null when absent). Matching is integer equality: the `R.id.…` constant javac inlines and the `android:id` reference value in the compiled layout are the same integer from the same aapt2 link.
- [x] **Click delivery**: `AppRuntime::click(view_id)` finds the view (exact ID match; ID -1 / `View.NO_ID` falls back to the first view with a listener, since programmatic views are otherwise unclickable) and dispatches the recorded listener's `onClick(View)` through the VM's virtual dispatch into DEX code, runs the VM to completion, and re-renders the content text. Exposed to the web UI as `hle_click` (+ a "Tap button" control in the demo) and `hle_set_text` (simulated typing into an `EditText`).
- [x] **String-content dispatch on the receiver's runtime type**: `toString`/`length`/`charAt`/`subSequence` now also answer when the method reference names a static type the class-exact branches miss but the receiver is a string-content object — the case real code hits with `editText.getText().toString()`, which javac compiles to `Ljava/lang/Object;.toString` on the string the HLE `getText` produced.
- [x] **Second real-toolchain proof**: `testdata/real-layout.apk` (sources in `examples/real-layout/`, same aapt2 → javac → d8 → zipalign → apksigner pipeline) declares its UI in `res/layout/main.xml` (LinearLayout + TextView/EditText/Button with `@+id/…` and `@string/…`), calls `setContentView(R.layout.main)` and `findViewById` for all three views, and greets on click. The Rust test `real_layout_apk_inflates_and_greets` asserts the full arc: launch renders `Enter your name` / `Greet`, simulated typing puts `Neko` in the EditText, click makes the title `Hello, Neko!`. The milestone-6 test was extended in place: real-hello's programmatic Button now receives `click(-1)` and its TextView becomes `Tapped!`.

Milestone 8 adds: `invoke-custom` / `invoke-custom/range` for the
`LambdaMetafactory.metafactory` and
`StringConcatFactory.makeConcatWithConstants` / `makeConcat`
bootstraps (call-site and method-handle tables parsed via the DEX
map list; other bootstraps halt with a report naming them),
`<clinit>` execution on first active use (with `static_values`
applied first), and multidex (`classesN.dex` merged into one
index-remapped table space).

Fork milestone 9 additions (multi-screen apps: Intent, Bundle,
navigation, SharedPreferences):

- [x] **`const-class` (0x1c)**: produces a real `java.lang.Class`
  object holding the type descriptor. (It previously fell into the
  unimplemented-opcode halt — and it is the instruction every
  `new Intent(ctx, Foo.class)` starts with.) A class literal does
  not trigger `<clinit>`, per the ART rule. `Class.getName` /
  `getSimpleName` answer from the descriptor.
- [x] **Real `android.os.Bundle`**: backed by a key→value map
  (`StoredValue`: String/int/long/boolean). `putString` / `getString`
  (both overloads), `putInt` / `getInt`, `putLong` / `getLong`,
  `putBoolean` / `getBoolean`, `containsKey`, `remove`, `size`,
  `isEmpty`, plus the copy constructor. Missing keys and type
  mismatches answer with the caller's default, as Android does. The
  `onCreate` argument is a real empty Bundle since this milestone.
- [x] **Real `android.content.Intent` + `ComponentName`**: `<init>`
  in the `()`, `(String)`, `(Context, Class)` and `(Intent)` forms;
  `putExtra` / `getStringExtra` / `getIntExtra` / `getLongExtra` /
  `getBooleanExtra` / `hasExtra` / `getExtras` over a real extras
  map (String/int/long/boolean extras); `setClass` / `setComponent`
  / `getComponent` / `setAction` / `getAction`. `ComponentName`
  constructors in the `(String, String)`, `(Context, Class)` and
  `(Context, String)` forms.
- [x] **Activity navigation**: `Activity.startActivity` /
  `startActivityForResult` record the intent in the HLE host (HLE
  methods cannot run DEX code); `AppRuntime` drains the request
  after the caller's batch completes — the same point Android
  creates the target — and enters it through the normal
  instantiate → `<init>` → `onCreate` path. An activity stack parks
  each covered activity's content view; `Activity.finish()` and the
  host-side `AppRuntime::back()` (wasm `hle_back`, "Back" button in
  the demo) pop it and restore the parked tree. `getIntent()`
  returns the intent the activity was started with. **Honest
  limits**: explicit intents only (an implicit intent halts the VM
  with an `unsupported: implicit intent` report — there is no
  package manager to resolve it); standard launch mode only (every
  start creates a new instance; `singleTop` / flags unmodelled); no
  lifecycle callbacks beyond `onCreate` (a restored activity is not
  re-created and gets no `onResume` — its parked view tree simply
  becomes visible again); `startActivityForResult` results are not
  delivered (`onActivityResult` is not called).
- [x] **`Context`/`Resources` surface**: `Context.getResources()`
  returns a Resources handle whose `getString(int)` / `getText(int)`
  resolve through the milestone-7 resource table;
  `Activity.getString(int)` / `getText(int)` do the same directly;
  `getPackageName()` returns the manifest package. An unresolvable
  string ID yields an empty string (real Android throws
  `NotFoundException`).
- [x] **`SharedPreferences`, in-memory**: `getSharedPreferences`
  returns a handle whose store lives in the HLE host, keyed by file
  name and shared by every activity for the whole `AppRuntime`
  session (never persisted to disk). `getString` / `getInt` /
  `getLong` / `getBoolean` / `contains` with caller defaults;
  `edit()` returns an Editor that stages `put*` / `remove` /
  `clear` and applies them on `commit()` / `apply()`.
- [x] **Fourth real-toolchain proof**: `testdata/real-nav.apk`
  (sources in `examples/real-nav/`, same aapt2 → javac → d8 →
  zipalign → apksigner pipeline; javac at `-source 8`, stated in
  its README). Two activities: `MainActivity`'s button composes
  `"Hello from " + getString(R.string.sender_name)`, puts it in an
  explicit intent and starts `DetailActivity`, which displays the
  extra and a `SharedPreferences` visit counter. The Rust test
  `real_nav_apk_navigates_with_extras_and_prefs` asserts the arc:
  launch renders `Pick a greeting` / `Go`; click → detail shows
  `Hello from MainActivity` and `visits=1`; Back restores the main
  screen; click again → `visits=2`; Back at the root is refused.

## Milestone 10 — dispatch completeness, results, lifecycle, Toast

- [x] **Interface default methods**: `invoke-virtual` /
  `invoke-interface` (and `/range` forms) use
  `Vm::resolve_dispatch`. A concrete class-chain implementation
  wins; otherwise the receiver's interface closure is searched for
  a concrete default method declared by an interface in the DEX
  (app-defined interfaces included). Selection follows the JVMS
  maximally-specific-superinterface rule: a candidate from
  interface I is shadowed by one from a subinterface of I; ties
  (impossible in javac-accepted code) break by closure order —
  superclass chain upward, interfaces depth-first in declaration
  order. The default body runs as ordinary DEX code with the
  receiver as `this`.
- [x] **`monitor-enter` / `monitor-exit`** (0x1d / 0x1e, 11x):
  no-ops in the single-threaded VM, with null-operand validation
  (catchable `NullPointerException`, as ART). `synchronized`
  blocks and methods run.
- [x] **Activity results**: `startActivityForResult(Intent, int)`
  records (caller, request code); `setResult(int[, Intent])`
  records the outcome; on `finish()` / host Back the runtime
  delivers `onActivityResult(requestCode, resultCode, data)` to
  the caller through virtual dispatch when the caller's class
  overrides it. Default when `setResult` was never called:
  `RESULT_CANCELED` (0), null data.
- [x] **Lifecycle minimum**: `onPause` / `onResume` dispatched on
  navigation in Android's order (covered `onPause` → new
  `onCreate` → new `onResume`; finishing `onPause` →
  `onActivityResult` → restored `onResume`), only when the app
  class overrides the callback (`Vm::call_if_overridden`).
  `onStart` / `onStop` / `onDestroy` are not modelled.
- [x] **Framework constants via `sget`**: `Activity.RESULT_OK`
  (-1), `RESULT_CANCELED`, `RESULT_FIRST_USER`,
  `Toast.LENGTH_SHORT` / `LENGTH_LONG`, `Context.MODE_PRIVATE`,
  `View.VISIBLE` / `INVISIBLE` / `GONE` / `NO_ID` answer from a
  table — framework classes have no DEX field storage here.
- [x] **`android.widget.Toast`**: `makeText` (CharSequence and
  string-resource forms), `show()` (records the text on the host —
  `last_toast` / `toasts` — and logs `toast: …`), `setText`,
  `setDuration`, `getDuration`. No visual overlay; the web demo
  shows the latest toast as a banner (`hle_last_toast`).
- [x] **Fifth real-toolchain proof**: `testdata/real-flow.apk`
  (sources in `examples/real-flow/`, default javac,
  `d8 --min-api 26 --no-desugaring`). `MainActivity` implements
  the app-defined `Greeter` interface without overriding its
  default `greeting` method, guards a prefs counter with a
  `synchronized` block, logs lifecycle tokens to SharedPreferences,
  and `startActivityForResult`s `EditorActivity`, whose lambda
  Done button `setResult(RESULT_OK, data)` + `finish()`es. The
  Rust test `real_flow_apk_runs_default_method_result_and_lifecycle`
  asserts: launch renders `Hello, World` / `opens=1` / `Edit`,
  life log `create;resume;`; Edit → `…pause;`, editor screen;
  type `Neko`, Done → title `Hello, Neko`, toast `Saved: Neko`,
  life log `…result;resume;`.

## Milestone 11 — core Java library: collections, wrappers, Math, String breadth

Not opcode work but the library surface ordinary DEX code calls
constantly; previously all of it fell through to stub-success
(silently returning 0/null).

- [x] **`java.util.ArrayList`**: real element storage (VM
  `Value`s, so app objects live in lists). `<init>` in the `()`,
  `(int)` and `(Collection)` forms; `add` (both forms), `addAll`
  (both forms), `get`, `set`, `remove` (index and Object forms),
  `clear`, `size`, `isEmpty`, `contains`, `indexOf`,
  `lastIndexOf`, `iterator`, `listIterator` (returns the plain
  iterator), `toArray` (both forms), `clone`,
  `ensureCapacity`/`trimToSize` (no-ops). Out-of-range access
  raises a catchable `IndexOutOfBoundsException`. Dispatch works
  through `List` / `Collection` / `Iterable` references, which is
  what javac emits for interface-typed variables.
- [x] **`java.util.HashMap`**: insertion-ordered pair storage
  (real `HashMap` order is unspecified; this is the
  `LinkedHashMap` shape and keeps iteration deterministic).
  `put`, `get`, `getOrDefault`, `putIfAbsent`, `containsKey`,
  `containsValue`, `remove` (both forms), `replace`, `putAll`,
  `clear`, `size`, `isEmpty`, `clone`, and the live views:
  `keySet` / `values` / `entrySet` answer `size` / `isEmpty` /
  `contains` / `iterator` / `toArray` / `clear` / `remove` by
  delegating to the map, and entry-set iteration yields live
  `Map.Entry` handles (`getKey` / `getValue` / `setValue` write
  through). `<init>` in the `()`, `(int)`, `(int, float)` and
  `(Map)` forms.
- [x] **`java.util.HashSet`**: `add` (false on duplicate),
  `contains`, `remove`, `clear`, `size`, `isEmpty`, `iterator`,
  `toArray`, `clone`; `<init>` in the `()`, `(int)`, `(int, float)`
  and `(Collection)` forms.
- [x] **`java.util.Iterator`** over all of the above: `hasNext`,
  `next` (exhaustion raises a catchable
  `NoSuchElementException`), `remove` (deletes the last returned
  element; before any `next` it raises `IllegalStateException`).
  Iteration observes the live backing store; no
  concurrent-modification check is modelled.
- [x] **Element equality** (`HleHost::values_equal`): identity,
  plus `String` content equality, plus boxed equality by wrapper
  class *and* value (`Integer(5)` ≠ `Long(5)`; `Double`/`Float`
  by bit pattern, so `NaN` equals `NaN` and `0.0` ≠ `-0.0`).
  Collection `equals`/`hashCode` implement the real
  `AbstractList` / `AbstractMap` / `AbstractSet` contracts.
  **Documented limit**: an app class's DEX `equals()` /
  `compareTo()` overrides are *not* consulted (HLE cannot run DEX
  synchronously); app-defined element types match by identity.
- [x] **Boxed primitives**: `Integer`, `Long`, `Double`, `Float`,
  `Boolean`, `Character`, `Byte`, `Short` as real objects —
  constructors, `valueOf` (primitive and String forms), the
  `Number` accessors (`intValue` … `doubleValue`, `byteValue`,
  `shortValue`, `charValue`, `booleanValue`), `equals`,
  `hashCode` (real wrapper hashes), `compareTo` (including
  `Double.compare`'s NaN/±0 rules), instance and static
  `toString` (with radix forms and `toHexString` /
  `toOctalString` / `toBinaryString`). `Double.toString` /
  `Float.toString` produce the Java notation (`1.0`, `1.0E7`,
  `5.0E-4`), and `String.valueOf(float/double)` /
  `StringBuilder.append(float/double)` / `println(float/double)`
  now use it too.
- [x] **Parsing**: `Integer.parseInt`, `Long.parseLong`,
  `Double.parseDouble`, `Float.parseFloat`, `Boolean.parseBoolean`,
  `Byte.parseByte`, `Short.parseShort` (radix forms included)
  with real grammars and catchable `NumberFormatException`
  (`For input string: "…"`). `Double.parseDouble` trims and
  accepts `NaN` / `Infinity` / a trailing `f`/`d` suffix;
  hexadecimal float literals are rejected (documented).
- [x] **`java.lang.Math`**: `abs` / `max` / `min` (all four types,
  with Java's NaN-propagation and ±0 rules, not Rust's), `floor`,
  `ceil`, `rint`, `round` (Java's floor(a+0.5) rule), `sqrt`,
  `pow`, `toIntExact`, and `random()` — a deterministic splitmix64
  sequence (valid [0, 1) doubles, reproducible across runs;
  documented, since a browser HLE has no entropy contract to
  honour here).
- [x] **`String` breadth**: `trim`, `strip` / `stripLeading` /
  `stripTrailing`, `isBlank`, `contains`, `startsWith` (both
  forms), `endsWith`, `indexOf` / `lastIndexOf` (char and String
  forms, with fromIndex), `compareTo` / `compareToIgnoreCase`
  (UTF-16 unit order), `toLowerCase` / `toUpperCase`,
  `replace` (char and CharSequence forms), `repeat`, `intern`,
  `toCharArray`, `subSequence`, plus the statics `format` and
  `join` (varargs and `Iterable` forms). Case mapping uses Rust's
  Unicode mapping (Java's is locale-sensitive; the ROOT-locale
  result agrees except for special-casing like Turkish i —
  documented).
- [x] **`String.format` / `java.util.Formatter`**: conversions
  `%s %d %f %e %g %x %o %c %b %h %% %n`, argument indexes
  (`%2$s`), the `<` reuse flag, `- 0 + space ,` flags, width and
  precision; unsupported conversions (`%a`, `%t*`) and missing
  arguments raise `IllegalFormatException`. `%f` rounds through
  Rust's formatter (round-half-even on the exact binary value;
  Java rounds half-up on the decimal digits — they can differ in
  the last printed digit for exact halfway cases; documented).
  `Formatter` materialises the `()` and `(Locale)` constructors
  and accumulates `format(...)` output for `toString()`.
- [x] **`String.split` / `replaceAll` / `replaceFirst`** over a
  documented **regex-lite** subset: literal strings, single
  characters, character classes with ranges and the `\d \w \s`
  families (and negations), `.`, each optionally quantified with
  `+` / `*` (`*` is clamped to consume at least one char; `?`
  counts as exactly-one). Anything richer (groups, alternation,
  backreferences) falls back to matching the pattern *literally*
  — never a silent partial match. Split honours the Java limit
  rules (limit 0 drops trailing empties). Replacements are
  literal (no group references; `\\` and `\$` unescape).
- [x] **`java.util.Collections` statics**: `sort(List)` with
  natural ordering (strings lexicographic, boxed by `compareTo`,
  numbers numeric, other objects by identity) and `reverse`.
  The `Comparator` overloads are not handled (they need DEX
  dispatch) and fall through to the stub.
- [x] **Bug fix — 23x decode**: the `aget`/`aput` family was
  decoded as three code units (array and index in separate
  units, size 3). The real format 23x is two units with both
  registers packed in the second (`BB` low, `CC` high). The
  hand-built fixtures (and one decode test) matched the wrong
  form, so only real d8 output — `aput-object` in
  `real-data`'s varargs array — exposed it. Decoder, fixtures
  and the decode test now all use the true format. Same family
  of latent upstream bug as the milestone-3 field renumbering
  and the milestone-4 `CMP_LONG` correction.
- [x] **Sixth real-toolchain proof**: `testdata/real-data.apk`
  (sources in `examples/real-data/`, javac at `-source 8`). A
  word counter: `onCreate` seeds an `ArrayList` with duplicates,
  counts into a `HashMap` with autoboxed `Integer`s, builds
  `new ArrayList<>(counts.keySet())`, `Collections.sort`s it and
  renders `String.format("%s:%d", …)` pieces into the summary —
  `ant:3 bee:2 cat:1`. The button `trim()`s the EditText,
  `Integer.parseInt`s it and doubles it; bad input is caught by
  the app's own `catch (NumberFormatException)` and shown as a
  Toast. The Rust test `real_data_apk_counts_words_and_doubles_numbers`
  asserts: launch → summary `ant:3 bee:2 cat:1`, content
  `ant:3 bee:2 cat:1\nDouble it`; type `21`, click → summary
  `21 x2 = 42`, no toast; type `abc`, click → toast
  `Not a number: abc`, summary unchanged, no halt.

## Milestone 12 — ListView + ArrayAdapter + AlertDialog

Not opcode work either: the list-shaped framework layer ordinary
apps reach for after the core library.

- [x] **`android.widget.ArrayAdapter`** as a real object:
  constructors `(Context, int)`, `(Context, int, int)`,
  `(Context, int, T[])` and `(Context, int, List)` (plus the
  4-arg text-view-resource forms). Constructed over a `List`, the
  adapter **writes through** to the list's live storage, exactly
  like Android's reference-keeping adapter; over an array it owns
  a copy. Methods: `add`, `addAll` (Collection and varargs-array
  forms), `insert`, `remove`, `clear`, `getCount`, `getItem`
  (out-of-range raises a catchable `IndexOutOfBoundsException`),
  `getItemId` (position-based, as Android's), `getPosition`,
  `isEmpty`, `getContext`, `notifyDataSetChanged` /
  `notifyDataSetInvalidated`, `setNotifyOnChange` (no-op),
  `getView` / `getDropDownView` (materialise a `TextView` carrying
  the row text), `getItemViewType` / `getViewTypeCount` /
  `hasStableIds`. The layout/text-view resource arguments are
  accepted and ignored — there is no row-layout inflation; rows
  render as text. Dispatch is by receiver kind, so calls
  referenced through `ListAdapter` / `BaseAdapter` / an app
  subclass land here. **Documented limit**: an app subclass of
  `ArrayAdapter` is converted to the HLE adapter object by
  ArrayAdapter's `<init>`, so the object's reported class is
  `ArrayAdapter` and DEX overrides on the subclass (a custom
  `getView`, say) are not consulted — rendering never calls
  `getView`. A purely DEX-implemented adapter (an app
  `BaseAdapter` subclass) is not rendered as rows at all.
- [x] **`android.widget.ListView`**: `AbsListView.setAdapter` /
  `getAdapter` bind an adapter object to the view (the hierarchy
  table now walks `ListView → AbsListView → AdapterView →
  ViewGroup`). Rendering: one line per adapter item, in order,
  at the list's position in the view tree. A row's text is the
  item's `toString()`: `String` items render as themselves, boxed
  values as their digits, and for app-defined items the runtime
  resolves a DEX `toString()` override between batches
  (`Vm::call_to_string`, cached in `HleHost::row_texts` and
  invalidated per-item by `notifyDataSetChanged`); without an
  override the default `Class@hash` shape renders. Null items
  render as an empty row.
- [x] **Item clicks**: `AdapterView.setOnItemClickListener` is
  stored on the view; the host's `AppRuntime::click_item(view_id,
  position)` (wasm: `hle_click_item`) dispatches
  `onItemClick(parent, view, position, id)` through virtual
  dispatch into DEX code — lambdas included — with a lightweight
  `TextView` carrying the row text as the `view` argument and the
  adapter's `getItemId` as `id`. Navigation and dialog requests
  the handler makes are honoured before the re-render.
- [x] **`android.app.AlertDialog` + `AlertDialog$Builder`**: the
  builder's fluent setters accumulate real state and return the
  builder (`setTitle` / `setMessage` in `CharSequence` and
  string-resource forms, `setPositiveButton` /
  `setNegativeButton` / `setNeutralButton` with listeners —
  a `null` listener is legal and only dismisses — `setItems`
  in the `CharSequence[]` form, `setCancelable`;
  `setOnCancelListener` / `setOnDismissListener` / `setIcon` /
  `setView` are accepted and ignored). `create()` copies the
  state into a dialog object; `show()` on either class records
  the dialog on the host. Post-create `setTitle` / `setMessage`,
  `dismiss` / `cancel`, `isShowing` are real. **Rendering**: while
  shown, the dialog's lines are appended to the content text —
  `[dialog] <title>`, the message, any item rows, and one
  `[Label] [Label]` button line; the demo shows the same as a
  panel with clickable buttons (`hle_dialog` / `hle_click_dialog`
  wasm exports). **Delivery**: `AppRuntime::click_dialog(which)`
  dispatches the target's
  `DialogInterface.OnClickListener.onClick(dialog, which)` —
  `which` is the `BUTTON_*` code (-1/-2/-3, also answered by
  `sget` from the framework constant table) or, for an items
  dialog, the item index — then dismisses, Android's order.
  **Not modelled**: `getButton` (no live Button view is handed
  back), `setItems(int)` (no string-array resource reader),
  cancel/dismiss listener callbacks, and any overlay geometry.

- [x] **Seventh real-toolchain proof**: `testdata/real-list.apk`
  (sources in `examples/real-list/`, javac at `-source 8`). A
  notes list: the XML layout's `ListView` is bound to an
  `ArrayAdapter` over the activity's own `ArrayList`; tapping a
  row opens the confirmation dialog. The Rust test
  `real_list_apk_lists_notes_and_deletes_via_dialog` asserts:
  launch → `Notes\nDeleted: 0\nBuy milk\nCall mom\nRead book`;
  tap row 1 → dialog lines appended (`[dialog] Delete note` /
  `Delete this note?` / `[Delete] [Cancel]`); Cancel (-2) →
  unchanged; tap row 1 again, Delete (-1) → `Notes\nDeleted: 1\n
  Buy milk\nRead book`, dialog dismissed. Two HLE unit tests
  cover the adapter data surface (write-through both ways, array
  copy semantics, the out-of-range raise) and the builder/items
  dialog state, and a fixture test proves the DEX-`toString` row
  path (`Lcom/nekodroid/Note;` composes `Note: milk` in DEX).

Fork milestone 13 additions (array component types, DEX-implemented
adapters, method handles):

- [x] **Array component-type tracking**: array objects record the
  component type descriptor of their creation site
  (`HleObject::Array.component`): `new-array` and
  `filled-new-array(/range)` take it from the type operand,
  collection `toArray()` records `Object` (the `toArray(T[])`
  fallback reuses the argument array's component, as Java does),
  `String.split` records `String`, `toCharArray` records `char`.
  `instance-of` now answers by the real rules for tracked arrays:
  `String[]` is an instance of `Object[]` and `CharSequence[]`
  (covariance through the component's hierarchy), `int[]` only of
  `int[]` (primitive components are invariant), nested arrays
  recurse (`String[][]` is an `Object[]` and an `Object[][]`), and
  every array remains an instance of `Object` / `Cloneable` /
  `Serializable`. `check-cast` uses the same predicate and renders
  the real array type in its message (`java.lang.String[] cannot
  be cast to java.lang.Integer[]`); `aput-object` into a tracked
  reference-component array performs the runtime store check and
  raises a catchable `ArrayStoreException`. Untracked arrays
  (creation paths that record no component — host-internal arrays)
  keep the milestone-5 answers. Multi-dimension arrays created by
  successive `new-array` are tracked per level (each level's
  component is the next array type); there is no `new-array`
  variant that builds several levels at once in DEX, so nothing
  else is needed.
- [x] **DEX-implemented `BaseAdapter`**: a `ListView` adapter that
  is not the HLE `ArrayAdapter` is resolved by the runtime between
  batches (`Vm::call_adapter_snapshot`, driven from
  `AppRuntime::refresh`): the adapter's real `getCount()` and
  `getItem(int)` are invoked through the VM and the items cached
  on the host (`HleHost::dex_adapter_items`), where the renderer
  reads them exactly like an `ArrayAdapter`'s; row text still
  comes from the item's DEX `toString()` (milestone-12 path).
  `getItemId(int)` is invoked the same way when the adapter's
  hierarchy overrides it with a DEX body, and `click_item`
  delivers that real id (positions otherwise — `BaseAdapter`'s
  default). The snapshot is rebuilt on every refresh, so
  `notifyDataSetChanged()` is honoured by construction on the
  next render. **Not modelled**: `getView` is never called by the
  renderer — rows are materialised as text from the item, the
  milestone-12 approximation (an app's own `getView` still runs
  if the app calls it, through ordinary dispatch, but its result
  is not what the list renders).
- [x] **`const-method-handle` (0xfe) / `const-method-type` (0xff)**
  execute: they allocate real `java.lang.invoke.MethodHandle` /
  `MethodType` objects recording the DEX handle (kind + field/
  method index) and the resolved proto respectively.
  **`invoke-polymorphic` (0xfa) / `invoke-polymorphic/range`
  (0xfb)** execute for `MethodHandle.invoke` / `invokeExact` when
  the receiver is such a handle object, on the exact-signature
  path: invoke-static / invoke-instance / invoke-interface /
  invoke-direct handles dispatch like the corresponding ordinary
  invokes (virtual resolution for instance handles, exact for
  direct and private ones, `<clinit>` triggered for statics),
  invoke-constructor handles build the instance and yield it,
  and the four field-access handle kinds (static/instance
  get/put) are served from the host field stores. Anything else —
  a non-`MethodHandle` signature-polymorphic target (VarHandle
  operations), a receiver not created by `const-method-handle`
  (e.g. a `MethodHandles.Lookup` result, which is not modelled),
  an unknown handle kind, or a call-site signature that does not
  exactly match the handle's target (the type-adaptation cases:
  boxing, widening, varargs spreading) — halts the VM with a
  report naming the shape, never a silent wrong result. The
  multidex merge now also remaps the instruction's proto operand
  (fourth code unit), which the new 4-unit decode made visible.
- [x] **Eighth real-toolchain proof**: `testdata/real-custom.apk`
  (sources in `examples/real-custom/`, javac at `-source 8`). A
  task list whose adapter is the app's own `BaseAdapter` subclass
  over a `Task[]`, plus array type checks in `onCreate`. The Rust
  test `real_custom_apk_uses_dex_adapter_and_array_types` asserts:
  launch → status `checks: true,true,false,true,cast-caught` and
  rows `[x] Buy milk` / `[ ] Call mom` / `[ ] Read book` rendered
  from the DEX adapter; tap row 1 → the listener receives the
  adapter's real `getItemId` and the status reads
  `tapped id=102`. Five new VM unit tests cover the array
  `instance-of` matrix and the handle paths (static invoke,
  constructor invoke, method-type load, and the named halt on a
  signature mismatch) against a hand-built DEX.

Still missing (milestone 15 candidates):
`java.util.TreeSet`, layout geometry (the inflater is
text-only), implicit-intent resolution, launch modes
(`singleTop`, `CLEAR_TOP`), `onStart`/`onStop`/`onDestroy`,
persistent (disk-backed) SharedPreferences, dialog `getButton`,
menus and `getSystemService`, `MethodHandles.Lookup` /
`VarHandle` / method-handle type adaptation.

Unimplemented opcodes log op+pc and halt the VM cleanly.

## Milestone 14 — instruction-format audit, 23x/22s decoder fixes, library depth

- [x] **Full instruction-format audit of the decoder** against
  the Dalvik format table, with the two register-operand packings
  verified against `dexdump` output from real d8 code (the
  `invoke-custom` line `fc10 0000 0100` in real-modern and the
  `invoke-polymorphic` line `fa20 0400 1000 0000` from a compiled
  `MethodHandle.invoke` sample settle the 45cc sizes and the
  fa/fc opcode numbering empirically). Per-format verdicts:

  | Format | Used by | Verdict |
  |---|---|---|
  | 10x | `nop`, `return-void` | correct |
  | 12x | `move`/`move-wide`/`move-object`, `array-length`, unary ops + conversions (0x7b–0x8f), binop/2addr (0xb0–0xcf) | correct (B\|A nibbles) |
  | 11n | `const/4` | correct (4-bit literal sign-extended) |
  | 11x | `move-result*`, `move-exception`, `return*`, `monitor-*`, `throw` | correct |
  | 10t | `goto` | correct (i8 offset) |
  | 20t | `goto/16` | correct (interpreter sign-extends via i16) |
  | 22x | `move/from16`, `move-wide/from16`, `move-object/from16` | correct (8-bit dest, 16-bit source, 2 units) |
  | 21t | `if-*z` | correct |
  | 21s | `const/16`, `const-wide/16` | correct (interpreter sign-extends) |
  | 21h | `const/high16` | correct (interpreter shifts << 16) |
  | 21h | `const-wide/high16` (0x19) | **was missing entirely** — fell into the unknown arm and halted; now decoded (literal << 48) and executed. d8 emits it for e.g. the double literal `1.0` (proven in the APK below) |
  | 21c | `const-string`, `const-class`, `check-cast`, `new-instance`, `sget`/`sput` family, `const-method-handle`/`const-method-type` | correct |
  | 23x | binops 0x90–0xaf + compare family 0x2d–0x31 | **was wrong** — read as three code units with the sources in separate units; real form is two units, second unit packing BB (low byte) and CC (high byte). Fixed |
  | 23x | `aget`/`aput` family | correct (fixed in milestone 11) |
  | 22b | `*/lit8` family | correct |
  | 22t | `if-eq`…`if-le` | correct |
  | 22s | `*/lit16` family | **was wrong** — read an 8-bit dest, the source register from unit 2 and the literal from a third unit; real form is two units: B\|A nibbles in unit 1, the signed literal in unit 2. Fixed |
  | 22c | `instance-of`, `new-array`, `iget`/`iput` family | correct |
  | 22cs | `iget-quick`/`iput-quick` (odex-only) | not applicable — never emitted by d8 into a `.dex`; the decoder halts on them like any unknown opcode |
  | 30t | `goto/32` | correct |
  | 32x | `move/16`, `move-wide/16`, `move-object/16` | correct (3 units) |
  | 31i | `const`, `const-wide/32` | correct |
  | 31t | `fill-array-data`, `packed-switch`, `sparse-switch` | correct |
  | 31c | `const-string/jumbo` | correct |
  | 35c | `invoke-*` (0x6e–0x72), `filled-new-array` | correct |
  | 3rc | `invoke-*/range`, `filled-new-array/range` | correct |
  | 45cc | `invoke-polymorphic` (0xfa, 4 units incl. HHHH proto) | correct (milestone 13; numbering + size re-verified this milestone) |
  | 45cc-shaped | `invoke-custom` (0xfc, **3 units** — no HHHH; the proto comes from the call site) | correct (milestone 8; re-verified against dexdump address deltas this milestone) |
  | 4rcc | `invoke-polymorphic/range` (0xfb, 4 units), `invoke-custom/range` (0xfd, 3 units) | correct |
  | 51l | `const-wide` | correct |

- [x] **Fixtures re-encoded to the true formats.** Every
  hand-built fixture that used the wrong forms was rewritten:
  the 23x sites in `build_ops_dex`'s neighbours — five `add-int`
  + two `div-int` in `build_exceptions_dex`, `add-long`/
  `mul-long`/`sub-long`/`add-int`/`add-double` in
  `build_wide_dex` — and the one 22s site (`mul-int/lit16` in
  `build_ops_dex`), plus the `dalvik_lit_and_field_decode` unit
  test (extended with true 23x, `cmp-long`, and
  `const-wide/high16` assertions). **No fixture's expected output
  changed**: in every case the fixture and the decoder had the
  same wrong encoding, so they agreed; fixing both preserves the
  asserted results exactly (wide fixture still prints
  `14999999921, 150, 7, 5000000007, beta, 2`; exceptions fixture
  still prints `/ by zero, 200, 700, 3.75, 21, 55`).
- [x] **Ninth real-toolchain proof**: `testdata/real-binop.apk`
  (sources in `examples/real-binop/`, javac at `-source 8`). A
  calculator whose inputs are method parameters (no constant
  folding) with every intermediate live to the end (no /2addr
  collapse). `dexdump` of its `compute` method shows genuine 23x
  forms — `9000 1314` `add-int v0, v19, v20`,
  `9d07 1517` `mul-long v7, v21, v23`,
  `a60b 191a` `add-float v11, v25, v26`,
  `ab0d 1b1d` `add-double v13, v27, v29`,
  `310f 1517` `cmp-long v15, v21, v23` — plus
  `1911 f03f` `const-wide/high16 v17` for the double `1.0`. The
  Rust test `real_binop_apk_runs_true_23x_binops` asserts the
  rendered text
  `i=268 l=5123456796/617283945864197523/4876543218 f=3.75/3.375 d=3.75/3.375 cmp=1`,
  with every number computed independently of the VM.
- [x] **Library depth**: `java.util.LinkedList` (the `List`
  surface plus the `Deque` head/tail family — `addFirst`/
  `addLast`/`getFirst`/`getLast`/`peek*`/`poll*`/`removeFirst`/
  `removeLast`/`push`/`pop`/`element`, with the JDK's empty-deque
  split: peek/poll answer null, the rest throw
  `NoSuchElementException`) and `java.util.TreeMap` (pair storage
  kept sorted by `natural_cmp`; lookups compare by the comparator
  contract, not `equals`; `keySet`/`values`/`entrySet` views,
  `firstKey`/`lastKey`/`firstEntry`/`lastEntry`; a
  `TreeMap(Comparator)` constructor is accepted but the
  comparator is not consulted — natural ordering is used, and
  the navigable extras `lowerKey`/`headMap`/`poll*Entry` are
  not modelled). `StringBuilder`/`StringBuffer` gained
  `insert` (all overloads), `delete`, `deleteCharAt`,
  `setCharAt`, `replace`, `reverse`, `substring`, `indexOf`/
  `lastIndexOf`, `setLength`, and the capacity no-ops — all
  addressed in UTF-16 units with `AbstractStringBuilder` bounds
  semantics. `java.lang.Math` gained the transcendental family
  (`cbrt`, `exp`, `expm1`, `log`, `log10`, `log1p`, `sin`,
  `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `sinh`,
  `cosh`, `tanh`, `hypot`), `signum`, `toRadians`/`toDegrees`,
  `copySign`, `floorDiv`/`floorMod` (int + long), and the
  `*Exact` overflow-checked family (`addExact`, `subtractExact`,
  `multiplyExact`, `negateExact`, `incrementExact`,
  `decrementExact` — raising catchable `ArithmeticException` on
  overflow). Still stubbed in `Math`: `ulp`, `nextUp`/
  `nextDown`/`nextAfter`, `getExponent`, `scalb`, `IEEEremainder`.

## Milestone 15 — first third-party APK (Editor from F-Droid), java.util.regex

No opcode changes this milestone; the work is the generic HLE
surface a real-world app touches before its first frame, plus a
real regex engine. Proof: `testdata/editor.apk` — **Editor
1.98** by Bill Farmer (`org.billthefarmer.editor`, GPL-3.0,
269,122 bytes, single dex, no `.so`, no Kotlin, no Play
Services), committed under its GPL redistribution terms. The
test `thirdparty_editor_apk_launches_and_counts_words` asserts:
package/launcher resolve, `onCreate` returns normally, the
blank-editor first screen (ScrollView → EditText) renders, and
typing `hello world from nekodroid` drives the app's own
TextWatcher → regex word count so its ActionBar custom view
reads `4\n26` (4 words, 26 chars).

- [x] **Launch-path fixes**: a `<clinit>` completing on an empty
  stack no longer leaves the VM `halted` into `enter_activity`
  (and a superclass `<clinit>` no longer suppresses a subclass
  one); the launcher activity receives a synthesized system
  launch `Intent` (component + `MAIN`), so `getIntent()` is
  never null; `Intent` data/type state and a minimal
  `android.net.Uri` (parse/toString/scheme/host/path/
  lastPathSegment).
- [x] **Resources/preferences/configuration**: `Resources.
  getStringArray`/`getTextArray` through the arsc table;
  `java.util.Arrays.asList` as a live array-backed list
  (structural mutators throw `UnsupportedOperationException`);
  `PreferenceManager.getDefaultSharedPreferences` (the
  `<package>_preferences` store) and `getStringSet`/`putStringSet`;
  a shared `Resources.getConfiguration()` object with field
  reads (uiMode, orientation, densityDpi, dp sizes, fontScale)
  resolved by an interpreter IGET hook.
- [x] **ActionBar + concurrency + view plumbing**: a real
  `android.app.ActionBar` (title/subtitle, display flags,
  `setCustomView(int)` inflating the layout for real);
  `java.util.concurrent` executors queueing submitted runnables
  on the host queue the runtime drains between entry points,
  with `Future` semantics; `View.getViewTreeObserver()` as a
  no-op-listener handle; `View.post`/`postDelayed`/
  `removeCallbacks` on the same queue; `TextView.length()`.
- [x] **TextWatcher delivery**: `EditText.getText()` returns a
  live `Editable` handle on the view; `set_view_text` (the one
  text-mutation choke point) queues a change only when the text
  actually changed, and the runtime delivers
  `beforeTextChanged`/`onTextChanged`/`afterTextChanged` in
  Android order with whole-text-replacement arguments.
- [x] **`java.util.regex` engine** (`src/android/regex.rs`):
  backtracking matcher over UTF-16 units (Java indices);
  classes, `\d\s\w` kinds and negations, `\b`/`\B`, anchors
  (`\A \z \Z`, MULTILINE `^`/`$`), `\Q…\E`, hex/unicode/octal
  escapes, greedy/lazy quantifiers incl. `{n,m}` (possessive
  treated as greedy), groups, alternation, backreferences,
  inline + scoped flags. `Pattern.compile` never fails —
  out-of-subset constructs (lookahead/behind, `\p{…}`, named
  groups, `&&`, astral literals) compile to never-matching and
  log. Full `Pattern`/`Matcher` HLE incl. `split` with JDK
  limit semantics and `replaceAll`/`replaceFirst` with `$n`
  expansion; `String.matches`/`replaceAll`/`replaceFirst`
  routed through the engine (lite fallback for out-of-subset
  patterns). 7 engine unit tests.
- [ ] **Not yet**: menus (`onCreateOptionsMenu` undriven),
  implicit intents / SAF, SQLite, canvas/WebView, Kotlin
  stdlib — the ranked third-party blockers in MILESTONE.md.

## Milestone 16 — options menus, first Kotlin app (Coffee), Diary

One opcode-adjacent fix (invoke-static resolution) and a large
generic HLE expansion, driven by two new third-party APKs (see
`testdata/README.md`): **Coffee 2.27** (Kotlin + AppCompat) and
**Diary 1.105** (Java), plus Editor's newly-driven menu.

- [x] **invoke-static falls back to the superclass chain**
  (JVMS §5.4.3.3): Kotlin `@JvmMultifileClass` facades declare
  no methods and *extend* the part class holding the statics;
  exact-only lookup made `CollectionsKt.listOf` return null.
- [x] **Options menus**: a real HLE `Menu`/`SubMenu`/`MenuItem`
  model (order-sorted, group checkable behaviour incl.
  exclusive groups, host-unique item uids because item IDs are
  not unique — Editor adds 30 typeface items under one ID);
  menu XML inflation from arsc/binxml (groups, submenus,
  checkableBehavior, `actionViewClass` materialisation) and
  programmatic `Menu.add`; `MenuInflater` as a host object;
  the runtime drives `onCreateOptionsMenu` →
  `onPrepareOptionsMenu` after onResume, `invalidateOptionsMenu`
  re-drives it, and `select_menu_item(id)` dispatches a
  per-item listener or `onOptionsItemSelected` into DEX.
  Wasm exports `hle_menu` / `hle_select_menu_item` + a demo
  menu panel.
- [x] **Application class**: the manifest's
  `<application android:name>` is parsed (binary + text
  manifests), instantiated before the launcher activity,
  registered for `getApplication()`/`getApplicationContext()`,
  and its `onCreate` dispatched — apps cast the Application to
  their own subclass.
- [x] **Fresh-launch Bundle contract**: `onCreate` receives a
  **null** saved-state Bundle (ART semantics; Diary gates its
  whole date initialisation on `savedInstanceState == null`).
- [x] **Kotlin/AndroidX survival kit** (all found by Coffee's
  launch path): honest `Class.forName`/`loadClass` (a class
  exists iff it is in the DEX or a framework prefix, else a
  catchable `ClassNotFoundException`); `java.lang.Enum`
  name/ordinal/compareTo captured from `<init>` (every
  `Lifecycle.State.isAtLeast` depended on it); `Looper`/`Thread`
  main-thread identity; `LinkedHashMap` and
  `CopyOnWriteArrayList`/`CopyOnWriteArraySet` as first-class
  collection variants; `WeakReference`/`SoftReference` (never
  clear — nothing is GC'd); `Handler` bound to a looper with
  post-and-drop semantics; `Object.getClass()` and
  `Object.clone()` (arrays + shallow instance copies) as
  universal final hooks; `Arrays.copyOf`/`copyOfRange`;
  `Class.getCanonicalName`/`getPackage`/`isAnonymousClass`;
  `java.util.Random`/`ThreadLocalRandom` (SplitMix64);
  `Throwable.getStackTrace()` → empty array.
- [x] **Framework handles AndroidX probes at startup**:
  `Window` (callback = the activity, lazy decor view),
  `TypedArray` answering "no value", `PackageManager` info
  objects, framework `FragmentManager`/`FragmentTransaction`,
  `Activity.getWindow`/`getLayoutInflater`/`getPackageManager`/
  `getFragmentManager`, `Build.VERSION.SDK_INT` = 35 (was 0 —
  every version gate in AndroidX/Kotlin took legacy branches),
  `Locale`/`LocaleList` + `Configuration.locale(s)`.
- [x] **java.util.Calendar / Date / java.text.DateFormat**:
  a real instant model in UTC (`src/android/hle_calendar.rs`:
  Hinnant civil-date math, a `SimpleDateFormat` pattern subset);
  Calendar field get/set/add with month/year carry, Date
  ctors/accessors, style factories resolving to patterns.
- [x] **java.io.File + Uri.fromFile**: a path model with
  fresh-install existence semantics (only `mkdirs`/
  `createNewFile` paths exist; listings empty) — byte streams
  over file contents remain the wall behind it.
- [x] **WebView configuration surface**: `WebSettings` handle
  (Diary's `MarkdownView` subclass included — dispatch keys on
  the `getSettings` signature), navigation calls accepted and
  dropped; there is still no web engine.
- [x] **java.nio.charset.Charset**: `availableCharsets()` (19
  canonical charsets as a real sorted map), `forName` with a
  catchable `UnsupportedCharsetException`, `defaultCharset`.
  `AlertDialog.Builder` keeps its constructor Context
  (`getContext()`), `Builder.setView` is stored and
  `AlertDialog.findViewById` searches it; the layout tag →
  widget class table gained the android.widget family
  (SeekBar, Switch, Spinner, ViewSwitcher, WebView, …).
- [ ] **Walls hit, honestly**: AppCompat **theme resolution**
  (Coffee stops at `createSubDecor`'s Theme.AppCompat check —
  needs style-bag parsing + parent chains, then AppCompat's
  own XmlPullParser sub-decor inflation); **flexmark**
  ServiceLoader discovery (Diary's MarkdownView:
  `linkTypes must not be null`); file **byte streams**;
  WebView's engine. Ranked list in MILESTONE.md.

## Milestone 17 — AppCompat theme resolution, EnumSet/ServiceLoader, java.io

No opcode changes; a large generic HLE expansion that takes
both milestone-16 third-party apps to rendered first screens
(see MILESTONE.md for the full attempt log).

- [x] **Theme resolution**: arsc style bags with parent
  chains (declared + dotted-name implicit parents);
  manifest `android:theme` (application + per-activity) and
  `targetSdkVersion` extraction; `Resources.Theme` objects,
  `Context.getTheme`/`setTheme`, `ContextThemeWrapper`;
  `obtainStyledAttributes` with Android's precedence order
  and `?attr` chasing, returning value-backed `TypedArray`s;
  `TypedValue` and `ApplicationInfo` field serving;
  `Resources.getDrawable` returning platform-class drawables
  (VectorDrawable/GradientDrawable/StateListDrawable/…)
  as API ≥ 24 expects.
- [x] **Window/view machinery the AppCompat path needs**:
  PhoneWindow decor + tracked content parent;
  `Window.findViewById`; DEX-first dispatch for
  `Activity.setContentView`/`findViewById` (AppCompatActivity
  overrides must run); `LayoutInflater.inflate` restricted
  to its own class; inflation constructors for DEX widget
  classes (queued at inflation, run synchronously);
  `extra_fields` side store so host-converted widget
  subclasses keep their fields; `<include>` splicing;
  fully-qualified layout tags are the class; the framework
  view hierarchy table completed; `WindowInsets`
  (`CONSUMED`, `Builder`, zero insets); `View.getContext`,
  `View.getResources`, `View.getLayout` (hard-line
  `android.text.Layout`); compound-drawable arrays;
  `getSystemService(Class)` registry names;
  `Collections` singleton/empty/unmodifiable factories;
  `ShortcutInfo.Builder`; fluent `Intent` flag setters;
  a `Class.getMethod` reflection slice.
- [x] **`java.util.EnumSet`** (universe scanned from the
  enum classes' constant instances; lazy `allOf`),
  **`Class.getEnumConstants`**, **`LinkedHashSet`**, and
  the exception hierarchy completed
  (`FileNotFoundException → IOException`, so app
  `catch (Exception)` blocks match).
- [x] **`java.util.ServiceLoader`** over the APK's
  `META-INF/services` entries, with provider constructors
  run synchronously by the interpreter at iteration time.
- [x] **`java.io` byte/char streams** over an in-memory
  file store: FileInputStream/FileOutputStream,
  ByteArray streams, buffered streams/readers/writers,
  InputStreamReader/OutputStreamWriter, FileReader/
  FileWriter, StringReader/StringWriter; `File` queries
  consult the store; `Context.getAssets()` +
  `AssetManager.open/list` over the APK's `assets/`.
- [ ] **Walls hit, honestly**: **services** are not executed
  (Coffee's toggle state is service-driven);
  **PreferenceInflater** item creation faults inside
  Coffee's `setDefaultValues` (contained); native `.so`,
  implicit intents/SAF, SQLite/Room, canvas/WebView engines
  remain. Ranked list in MILESTONE.md.

## Milestone 18 — service execution, preference screens, lifecycle completion

No opcode changes; a generic HLE + runtime expansion that
runs Coffee's service-driven toggle end-to-end and renders
its Settings screen (see MILESTONE.md for the full log).

- [x] **Service execution slice**: manifest `<service>`
  parsing; a host-side registry keyed by component; context
  start/stop/bind calls record ops drained at the navigation
  batch boundaries; real `<init>`/`onCreate`/
  `onStartCommand` (start mode logged)/`onDestroy`;
  `stopSelf`/`stopSelfResult`; `bindService` delivering
  `onBind` + `onServiceConnected`; `startForeground`
  recorded (id + notification), not rendered. A minimal
  **broadcast slice**: `IntentFilter` host objects,
  `registerReceiver`/`unregisterReceiver`, queued
  `sendBroadcast` delivered to matching receivers between
  batches. Not modelled: implicit service intents, binder
  IPC beyond the `onBind` object, process separation,
  sticky restart, ordered-broadcast results, alarms.
- [x] **Reflection `Constructor` model**: DEX-indexed
  declared constructors; `getConstructor`/
  `getDeclaredConstructor` (miss → catchable
  `NoSuchMethodException`), `getConstructors`,
  `setAccessible`, and `newInstance` running the real DEX
  `<init>` through the synchronous constructor drain.
- [x] **Preference screens**: the `PreferenceInflater`
  chain fixed generically — Constructor model (above);
  literal strings in compiled XML carried from the
  document's own string pool into TypedArray
  materialisation; invoke-static on non-boot classes with
  an exact DEX definition now executes in the VM instead
  of being hijacked by receiver-kind host handlers
  (`TypedArrayUtils.getString`); real `TextUtils` statics;
  identity-keyed `WeakHashMap`; AOSP `coerceToString` in
  `TypedArray.getString`. RecyclerView adapters snapshot
  through `getItemCount`/`getItem` like ListView adapters;
  Preference rows render as `Title: summary` with
  `[x]`/`[ ]` two-state prefixes; `click_preference(key)`
  runs the real `performClick()` and the value persists.
- [x] **Lifecycle completion**: `onStart` dispatched
  between onCreate and onResume (FragmentActivity advances
  its fragments there), covered activity's `onStop` after
  entry, and `onRestart`/`onStart` → result → `onResume` →
  finished activity's `onStop`/`onDestroy` on returns —
  Android's order, override-only dispatch.
- [x] **Supporting models**: canonical Class objects +
  identity `Object.equals`/`hashCode` for host objects;
  InnerClass annotation parsing → `Class.getModifiers` +
  `Modifier` statics; `Boolean.TRUE`/`FALSE` and primitive
  `TYPE` statics; snapshot iterators for DEX lists with
  framework iterators (Kotlin `ArrayDeque`); `java.util.
  UUID`; AndroidX `PreferenceManager.
  getDefaultSharedPreferences`; `Notification$Builder` +
  `PendingIntent`; `LayoutInflater.cloneInContext`;
  `ViewConfiguration` scaled values; `DisplayMetrics`
  fields; the accessibility service's real class;
  `Observable.mObservers` field reads.
- [ ] **Walls hit, honestly**: native `.so` libraries
  (architectural); implicit intents / Storage Access
  Framework; SQLite / Room; canvas/custom-view drawing and
  WebView; service fidelity (binder IPC, processes,
  TileService); ListPreference/EditTextPreference chooser
  dialogs. Ranked list in MILESTONE.md.

## Milestone 19 — SQLite engine + database API; uhabits runs

No opcode changes; a new host subsystem plus the generic
reflection/stream gaps a database-backed Kotlin app forced
(see MILESTONE.md for the full log and SQL coverage table).

- [x] **SQL engine** (`src/android/sqlite.rs`): tokenizer +
  recursive-descent parser + executor over per-name
  in-memory stores. CREATE/DROP TABLE, INSERT/REPLACE
  (incl. `INSERT INTO … SELECT`), SELECT (WHERE/LIKE/IN/
  BETWEEN/subqueries/GROUP BY + aggregates/HAVING/ORDER
  BY/LIMIT), UPDATE/DELETE with counts, ALTER TABLE
  ADD/RENAME, CREATE INDEX (registered no-op), PRAGMA
  user_version/table_info, snapshot transactions.
  Unsupported constructs (JOIN, WITH, CASE, CAST, views,
  triggers, correlated subqueries) raise SQLiteException
  naming the query. UPDATE binds consume in textual
  (SET-then-WHERE) order.
- [x] **Database API** (`src/android/hle_db.rs`):
  SQLiteOpenHelper lifecycle through DEX dispatch
  (onConfigure/onCreate/onUpgrade/onDowngrade/onOpen;
  version stamped after the callback, as on Android),
  SQLiteDatabase (execSQL, query/rawQuery with
  selectionArgs, insert/update/delete, compileStatement),
  snapshot Cursor, ContentValues as a real map, Context
  database methods over the same stores.
- [x] **Reflection completed**: DEX field defs + field
  annotations (`getDeclaredFields`, `Field` get/set),
  annotation element defaults (`AnnotationDefault`),
  class-level annotations, `Method.invoke` (DEX +
  framework targets), `getMethods`/`getDeclaredMethods`.
- [x] **Streams/Optional, atomics, misc**: host
  `java.util.stream` pipelines with interpreter-driven
  lambdas and the collector protocol; Atomic* with real
  CAS + field updaters; `Enum.valueOf(Class, String)`;
  TimeZone (UTC); Runtime; classpath resources
  (`getResourceAsStream`); Context directory getters;
  TimeUnit enum; Typeface/Animator factories;
  WindowInsetsController; activity-alias targets;
  LayoutInflater 2-arg attach; ungated interface walk in
  `class_is_a`.
- [x] **uhabits 2.3.2** (Loop Habit Tracker, Apache-2.0,
  SQLiteOpenHelper directly, no Room): the migration
  chain v9→25 replays in-app, the habit list renders its
  DB-driven empty state behind the intro. Pinned by
  `thirdparty_uhabits_apk_runs_on_sqlite`.
- [x] **uhabits add-habit flow** (milestone 20): FragmentManager
  pending transactions execute at batch boundaries (add/
  replace/remove/show/hide/detach/attach, back stack,
  `commit`/`commitNow`), `DialogFragment.show` materialises
  the dialog, and the measurable editor saves through an
  `AsyncTask` into the real SQLite store. Pinned by the
  extended `thirdparty_uhabits_apk_runs_on_sqlite`.
- [ ] **Walls hit, honestly**: native `.so` libraries
  (architectural); implicit intents / SAF; Room;
  canvas/WebView engines; service fidelity; preference
  dialogs; the habit list's post-save refresh does not
  re-render the new row yet. Ranked list in MILESTONE.md.
