# Supported APKs

NekoDroid's browser APK path is a constrained HLE Dalvik runner. It is not full Android.

## Supported now (Milestone 19)

| APK | Notes |
|-----|-------|
| `testdata/editor.apk` | Editor 1.98 (milestone 15) gains its **options menu** in milestone 16: the runner now drives `onCreateOptionsMenu` + `onPrepareOptionsMenu` (37 XML-inflated entries; prepare populates the charset/typeface submenus to 85 entries and checks the current settings), and menu selection dispatches `onOptionsItemSelected` — Highlight toggles its checked state across two selections, About opens its dialog. With `Build.VERSION.SDK_INT` now honestly 35, the first run also shows Editor's "Access all files" rationale dialog (dismissed with Cancel in the test). Still unreachable: file open/save flows (implicit intents / Storage Access Framework). Verified by the extended Rust test `thirdparty_editor_apk_launches_and_counts_words` |
| `testdata/coffee.apk` | **The first third-party Kotlin APK**: **Coffee 2.27** by Mueller Matthias (`com.github.muellerma.coffee`, GPL-3.0, 2,798,019 bytes from F-Droid; single `classes.dex`, no native libraries, no Play Services; Kotlin stdlib + AndroidX AppCompat in the DEX). Milestone 16 stopped at AppCompat's Theme.AppCompat check; milestone 17 models theme resolution for real (arsc style bags, parent chains, `?attr` resolution, value-backed TypedArrays, platform drawable classes), and the launch **completes with no uncaught exception**: the AppCompat sub-decor inflates (Toolbar included), ViewBinding binds `activity_main`, and the first screen renders ("Turned off", "Toggle Coffee", "Add tile", "Settings", …). Milestone 18 executes **services**: the Toggle Coffee button drives the real `ForegroundService` (`startForegroundService` → `onCreate` → `onStartCommand` → `startForeground`), the status text flips to "Turned on", and a second click stops the service (`onDestroy`) and flips it back. `CoffeeApplication.onCreate` also completes now — the milestone-17 contained fault in `PreferenceManager.setDefaultValues` was five stacked generic gaps (no `Constructor` reflection model, a document string-pool bug in TypedArray materialisation, host dispatch hijacking DEX statics, unmodelled `TextUtils`, unmodelled `WeakHashMap`), all fixed; the preference defaults (`timeout="0"`, `allow_dimming=false`, `alternate_mode=false`) persist. **Settings renders**: PreferenceActivity + fragment + RecyclerView bind the real preference rows ("Stop Coffee automatically: Not set", "[ ] Allow screen dimming: …", "[ ] Alternate mode: …", "About Coffee"), and clicking the dimming switch persists `allow_dimming=true` and re-renders it checked. Not yet: the ListPreference/EditTextPreference chooser dialogs. Verified by the extended Rust test `thirdparty_coffee_kotlin_apk_renders_first_screen` |
| `testdata/diary.apk` | **A third third-party APK**: **Diary 1.105** by Bill Farmer (`org.billthefarmer.diary`, GPL-3.0, 238,619 bytes from F-Droid; single `classes.dex`, no native libraries). Milestone 17 corrects the milestone-16 diagnosis: the markdown engine is **commonmark-java + autolink** (not flexmark), the APK has no `META-INF/services`/ServiceLoader usage at all, and the wall was an unmodelled `java.util.EnumSet`. With EnumSet, LinkedHashSet, ServiceLoader, the in-memory `java.io` layer and AssetManager in place, the launch **completes with no uncaught exception**: onCreate/onResume run, the options menu is created (18 items), the missing-entry `FileNotFoundException` is caught by the app itself, and the first screen renders the bundled `assets/help.md` parsed by the real commonmark engine. Verified by the Rust test `thirdparty_diary_apk_launches_and_renders_help` |
| `testdata/uhabits.apk` | **The first database-backed third-party APK**: **uhabits (Loop Habit Tracker) 2.3.2** by Álinson S Xavier (`org.isoron.uhabits`, Apache-2.0, 10,757,869 bytes from F-Droid; single `classes.dex`, no native libraries, no Play Services; Kotlin + Dagger + AppCompat + kotlinx-coroutines). Milestone 19's target: `HabitsDatabaseOpener` extends `SQLiteOpenHelper` directly (version 25), and the launch runs the whole new stack — the app loads its bundled migration scripts as classpath resources and the milestone's real SQL engine replays the v9→25 chain (ending at tables `Habits`/`Events`/`Repetitions`, version 25), the helper lifecycle dispatches through DEX, and `Repository` reads the habit list through completed field/method/annotation reflection. `HabitsApplication.onCreate()` completes; the launcher activity-alias resolves to `ListHabitsActivity`, which renders behind the first-run AppIntro intro; skipping the intro shows the habit list's **DB-driven empty state** ("You have no active habits") with the real options menu. Milestone 20 completes the add-habit flow end to end: "Add habit" → the habit-type chooser `DialogFragment` materialises (FragmentManager transactions now execute) → "Measurable" → the editor opens → name "Morning run" + target 10 → Save runs the app's `CreateHabitCommand` on an `AsyncTask` and the row lands in `uhabits.db` (the list's own refresh still does not re-render the new row — see the milestone-20 notes). Verified by the extended Rust test `thirdparty_uhabits_apk_runs_on_sqlite` |

Milestone 19 adds **a real SQLite slice and the database
API**: a hand-written SQL engine (CREATE/INSERT/SELECT with
WHERE/GROUP BY/aggregates/subqueries, UPDATE/DELETE,
ALTER, snapshot transactions; unsupported constructs fail
loudly) behind `SQLiteOpenHelper` (DEX-dispatched
onCreate/onUpgrade/onOpen), `SQLiteDatabase`,
snapshot `Cursor`s and `ContentValues`, plus completed
field/method/annotation reflection, `java.util.stream`,
and the atomic family. uhabits — a Kotlin app that uses
SQLiteOpenHelper directly — migrates its real database
in-app and renders its query-backed first screen. The
SQL coverage table and ranked remaining blockers
(native libraries, fragment transactions, implicit
intents/SAF, Room, canvas/WebView, service fidelity,
preference dialogs) are in MILESTONE.md.

Milestone 18 adds **service execution and preference
screens**: manifest `<service>` declarations feed a host-side
service registry; `startService`/`startForegroundService`/
`stopService`/`bindService` record ops that drain at the
navigation batch boundaries, running the service's real
`<init>`/`onCreate`/`onStartCommand`/`onDestroy` (plus a
minimal registerReceiver/sendBroadcast slice); the activity
lifecycle is completed (onStart/onStop/onRestart/onDestroy),
which unblocks AndroidX fragment view creation; and
preference screens inflate for real (reflection
`Constructor` model, `TextUtils`, `WeakHashMap`,
`ViewConfiguration`, `DisplayMetrics`), render as rows
through the RecyclerView adapter snapshot path, and accept
host-side clicks that persist to SharedPreferences. The
ranked remaining blockers (native libraries, implicit
intents/SAF, SQLite, canvas/WebView engines, service
fidelity, preference dialogs) are in MILESTONE.md.

Milestone 17 adds **AppCompat theme resolution and the
`java.io`/ServiceLoader layer**: arsc style bags + parent
chains behind value-backed `obtainStyledAttributes`;
PhoneWindow's decor model; DEX widget inflation
constructors; `EnumSet`/`LinkedHashSet`; `ServiceLoader`
over `META-INF/services` with synchronous provider
construction; an in-memory file store behind the
`java.io` stream/reader/writer family; and `AssetManager`
over the APK's assets. Coffee and Diary both launch to
rendered first screens (see their rows above).

Milestone 16 adds **options menus and the Kotlin launch
path**: a real HLE Menu/MenuItem model (XML inflation +
programmatic add, group checkable behaviour, per-item click
listeners) driven by the runtime after onResume, with
`select_menu_item` dispatch and demo/wasm surface; manifest
`<application>` instantiation; the null saved-state Bundle
contract; and the generic surface a Kotlin/AppCompat launch
touches (honest `Class.forName`, Enum identity, main-Looper
identity, LinkedHashMap/COW collections, WeakReference,
Handler, `getClass`/`clone` hooks, `Arrays.copyOf`, Random,
Window/PackageManager/FragmentManager handles, SDK_INT 35),
plus `java.util.Calendar`/`Date`/`java.text.DateFormat`,
`java.io.File` paths and `java.nio.charset.Charset`. The
ranked remaining blockers (AppCompat theme resolution,
native libraries, implicit intents/SAF, SQLite, canvas/WebView
engines, file byte streams) are in MILESTONE.md.

## Supported before (Milestone 15)

| APK | Notes |
|-----|-------|
| `testdata/editor.apk` | **The first third-party real-world APK** (milestone 15): **Editor 1.98** by Bill Farmer (`org.billthefarmer.editor`, GPL-3.0, 269,122 bytes from F-Droid; single `classes.dex`, no native libraries, no Kotlin, no Play Services; committed under the GPL's redistribution terms — see `testdata/README.md`). Not written for this runtime: its `onCreate` walks the default SharedPreferences, the Configuration, a real ActionBar with an inflated custom view, an executor, a ViewTreeObserver and the launch Intent. Launch completes `onCreate` and renders its (genuinely blank) editor screen — ScrollView → EditText. Typing `hello world from nekodroid` fires the app's own TextWatcher chain: its static `java.util.regex.Pattern` (`\w+`) counts 4 words and `EditText.length()` reports 26, formatted into the ActionBar custom view as `4\n26`. Verified by the Rust test `thirdparty_editor_apk_launches_and_counts_words`. Not yet reachable in Editor: its options menu (the runner does not drive `onCreateOptionsMenu`) and its file open/save flows (implicit intents / Storage Access Framework) |
| `testdata/real-binop.apk` | **A ninth real APK built with the Android SDK toolchain** (sources in `examples/real-binop/`; javac at `-source 8`, stated in its README). A calculator built for one purpose: making d8 emit genuine three-register (format 23x) binops — the decoder form milestone 14's format audit fixed — plus `cmp-long` and a `const-wide/high16`. All inputs are method parameters (no constant folding) and every intermediate stays live (no /2addr collapse); dexdump of the shipped DEX shows `add-int v0, v19, v20`, `mul-long v7, v21, v23`, `add-float`, `add-double`, `cmp-long`, and `const-wide/high16` for the double `1.0`. Launch renders `i=268 l=5123456796/617283945864197523/4876543218 f=3.75/3.375 d=3.75/3.375 cmp=1`, every number computed independently of the VM. Verified by the Rust test `real_binop_apk_runs_true_23x_binops` |
| `testdata/real-custom.apk` | **An eighth real APK built with the Android SDK toolchain** (sources in `examples/real-custom/`; javac at `-source 8`, stated in its README). A task list whose adapter is the app's own `BaseAdapter` subclass over a `Task[]` — not the framework `ArrayAdapter`. The runtime resolves the rows by invoking the adapter's real `getCount()` / `getItem(int)` / `getItemId(int)` in the VM between render passes; row text comes from `Task.toString()`, composed in DEX. `onCreate` also runs array type checks (array component types are tracked since this milestone): launch renders the status `checks: true,true,false,true,cast-caught` above the rows `[x] Buy milk` / `[ ] Call mom` / `[ ] Read book`. Tapping row 1 delivers the adapter's real item id and the status reads `tapped id=102`. Verified by the Rust test `real_custom_apk_uses_dex_adapter_and_array_types` |
| `testdata/real-list.apk` | **A seventh real APK built with the Android SDK toolchain** (sources in `examples/real-list/`; javac at `-source 8`, stated in its README). A notes list: the XML layout's `ListView` is bound to an `ArrayAdapter` constructed over the activity's own `ArrayList` (the adapter writes through to that list). Launch renders `Notes` / `Deleted: 0` / one line per note. Tapping row 1 delivers `onItemClick` and opens an `AlertDialog` built with the fluent `Builder` — rendered as appended text lines (`[dialog] Delete note` / `Delete this note?` / `[Delete] [Cancel]`). Cancel (listener-less negative button) leaves everything unchanged; Delete removes the note from the backing list, the rows re-render and the counter reads `Deleted: 1`. Verified by the Rust test `real_list_apk_lists_notes_and_deletes_via_dialog` |

Milestone 15 adds **the first third-party app and a real
regex engine**: Editor (F-Droid, GPL) launches end-to-end after
eight generic fixes on the launch path (a benign-`<clinit>`
halt bug, `getStringArray` + `Arrays.asList`, the default
SharedPreferences, a real Configuration, a real ActionBar,
executor queueing, ViewTreeObserver, and the synthesized
launch Intent with `Uri`), a TextWatcher delivery system with
live `Editable`s, and `java.util.regex` — a backtracking
engine over UTF-16 units behind `Pattern`/`Matcher` (compile
never fails; out-of-subset patterns degrade to never-matching)
with `String.matches`/`replaceAll`/`replaceFirst` routed
through it. The ranked remaining blockers for third-party apps
generally (Kotlin stdlib, native libraries, menus, implicit
intents/SAF, SQLite, canvas/WebView) are in MILESTONE.md.

Milestone 14 adds **decoder correctness and library depth**: a
full instruction-format audit of the Dalvik decoder found and
fixed the 23x binop family (three-unit misread of a two-unit
packed form) and the 22s `*/lit16` family (same class of bug),
and implemented `const-wide/high16`, which d8 emits for
constants like the double `1.0`; every other audited format
verified correct (the full table is in `docs/OPCODE_MVP.md`).
The hand-built fixtures were re-encoded to the true formats
with no change to any expected output. On the library side,
`java.util.LinkedList` and `java.util.TreeMap` are real,
`StringBuilder`/`StringBuffer` gained the range-editing family
(insert/delete/replace/reverse/…), and `java.lang.Math` gained
the transcendental and overflow-checked families.

Milestone 13 adds **type correctness and app-implemented
adapters**: array objects record their component type, so
`instance-of` / `check-cast` answer for array types by the real
rules (covariant reference components, invariant primitives,
nested arrays) and `aput-object` performs the runtime store
check (`ArrayStoreException`); a `ListView` adapter implemented
in the app's own DEX code (a `BaseAdapter` subclass) renders its
real rows and reports its real `getItemId` values on taps (its
`getView` is not called by the text renderer — rows are
materialised from the item, as in milestone 12); and
`const-method-handle` / `const-method-type` /
`invoke-polymorphic` execute for `MethodHandle.invoke` /
`invokeExact` on the exact-signature path (method and field
handles created by `const-method-handle`), with named halts —
never silent wrong results — for adaptation shapes,
`Lookup`-produced handles, and VarHandle operations.

Milestone 12 adds the **list-shaped framework layer**:
`android.widget.ArrayAdapter` as a real object (constructors over
a `List` — with write-through to the list's live storage — over
an array, or empty; `add`/`addAll`/`insert`/`remove`/`clear`/
`getCount`/`getItem`/`getItemId`/`getPosition`/
`notifyDataSetChanged`), `ListView` row rendering (one text line
per item; an app item's DEX `toString()` override is resolved by
the runtime between batches and cached), item-click delivery
(`AppRuntime::click_item` → `onItemClick(parent, view, position,
id)` in DEX), and `AlertDialog`/`AlertDialog$Builder` with real
builder state, text-line rendering while shown, and button/item
click delivery (`click_dialog(which)`, `BUTTON_*` codes or item
index) followed by dismissal. Honest limits: row rendering is
text/`toString()`-based — the adapter's row layout resource is
accepted but never inflated, and a purely DEX-implemented
`BaseAdapter` subclass does not render rows (an `ArrayAdapter`
subclass works for the data surface, but its DEX overrides are
not consulted and its reported class is `ArrayAdapter`); dialog
`getButton` is not modelled, `setItems` supports the
`CharSequence[]` form only, and dialogs render as appended text
lines, not an overlay.

## Supported before (Milestone 11)

| APK | Notes |
|-----|-------|
| `testdata/real-data.apk` | **A sixth real APK built with the Android SDK toolchain** (sources in `examples/real-data/`; javac at `-source 8`, stated in its README). A word counter whose screen is built entirely from core-library calls: `ArrayList` seeded with duplicates and walked with the enhanced-for iterator pattern, `HashMap<String, Integer>` counting with autoboxed `Integer`s, `new ArrayList<>(counts.keySet())`, `Collections.sort`, and a `String.format("%s:%d", …)` summary. The button `trim()`s an EditText, runs `Integer.parseInt` and doubles the value; bad input is caught by the app's own `catch (NumberFormatException)` and shown as a Toast. Launch renders `ant:3 bee:2 cat:1` / `Double it`; type `21`, click → `21 x2 = 42`; type `abc`, click → Toast `Not a number: abc`, summary unchanged. Verified by the Rust test `real_data_apk_counts_words_and_doubles_numbers` |

Milestone 11 adds the **core Java library** the earlier milestones
stubbed out: `java.util.ArrayList` / `HashMap` / `HashSet` as real
objects with live `keySet`/`values`/`entrySet` views and
`Iterator`s (catchable `NoSuchElementException` on exhaustion);
all eight boxed wrappers with real `valueOf`/`parse*` (catchable
`NumberFormatException`), `equals`/`hashCode`/`compareTo` and
Java-shaped `Double.toString` (`1.0`, `1.0E7`); `java.lang.Math`
(abs/max/min with Java NaN rules, floor/ceil/round/sqrt/pow, and a
deterministic `random()`); a broad `String` surface (trim,
contains, indexOf, compareTo, replace, `format`, `join`, `split`);
and `Collections.sort`/`reverse`. Honest limits: element
equality is identity + String content + boxed value — an app
class's own DEX `equals()` override is *not* consulted (HLE
cannot run DEX synchronously); `split`/`replaceAll` run on a
documented regex-lite subset (literals, single chars, character
classes, `\d \w \s`, `.`, `+`/`*`) with literal fallback for
richer patterns; the `Comparator` overloads of
`Collections.sort` still fall through to the stub; `HashMap`
iteration is insertion-ordered. Building this APK also exposed
and fixed a latent **23x decode bug**: `aget`/`aput` were decoded
as three code units instead of the real two-unit packed form —
the hand-built fixtures matched the wrong form, so only real d8
output caught it.

## Supported before (Milestone 10)

| APK | Notes |
|-----|--------|
| `testdata/real-flow.apk` | **A fifth real APK built with the Android SDK toolchain** (sources in `examples/real-flow/`; default javac, `d8 --min-api 26 --no-desugaring`). `MainActivity` implements the app-defined `Greeter` interface **without overriding its default method** — the title is the default body's output, reached by both `invoke-interface` and `invoke-virtual` — guards a SharedPreferences counter with a **`synchronized`** block, and `startActivityForResult`s `EditorActivity`, whose **lambda** Done button `setResult(RESULT_OK, data)` + `finish()`es. Launch renders `Hello, World` / `opens=1` / `Edit`; Edit → editor; type `Neko`, Done → title `Hello, Neko`, **Toast** `Saved: Neko` recorded, lifecycle log `create;resume;pause;result;resume;`. Verified by the Rust test `real_flow_apk_runs_default_method_result_and_lifecycle` |

Milestone 10 completes the dispatch and navigation layers:
**interface default methods** resolve through the receiver's
interface closure (JVMS maximally-specific-superinterface rule)
when the class chain has no concrete implementation;
**`monitor-enter`/`exit`** are validated no-ops, so `synchronized`
runs; **`startActivityForResult` results are delivered** —
`setResult` is recorded and the caller's `onActivityResult` runs
through virtual dispatch when overridden (default
`RESULT_CANCELED` when `setResult` was never called); the
**lifecycle minimum** dispatches `onPause`/`onResume` around
navigation in Android's order (covered `onPause` → new `onCreate`
→ new `onResume`; finishing `onPause` → `onActivityResult` →
restored `onResume`), only for callbacks the app class overrides;
framework `static final` constants (`RESULT_OK`, `LENGTH_SHORT`, …)
answer `sget` from a table; and **`Toast`** is real at the HLE
level (`makeText`/`show`/`setText` — the shown text is recorded on
the host and logged). Honest limits: standard launch mode only,
`onStart`/`onStop`/`onDestroy` unmodelled, preferences never
persisted to disk, toasts have no visual overlay (text record +
demo banner only).

## Supported before (Milestone 9)

| APK | Notes |
|-----|--------|
| `testdata/real-nav.apk` | **A fourth real APK built with the Android SDK toolchain** (sources in `examples/real-nav/`; javac at `-source 8`, stated in its README). The first **two-activity** app: `MainActivity`'s button composes `"Hello from " + getString(R.string.sender_name)`, puts it into an explicit `Intent` (`const-class` → `Intent.<init>(Context, Class)`) and calls `startActivity`; `DetailActivity` shows the extra via `getIntent().getStringExtra(...)` and a **SharedPreferences** visit counter. Launch renders `Pick a greeting` / `Go`; click → `Hello from MainActivity` / `visits=1`; Back restores the main screen; click again → `visits=2`. Verified by the Rust test `real_nav_apk_navigates_with_extras_and_prefs` |

Milestone 9 adds the multi-screen layer: `const-class` (previously
an unimplemented-opcode halt) producing real `java.lang.Class`
objects; a real `android.os.Bundle` (typed put/get with Android's
default semantics — also the `onCreate` argument now); real
`Intent` extras and `ComponentName`; an activity stack with
`startActivity` (explicit intents only — implicit intents halt with
an `unsupported` report), `finish()`, host-side Back, and parked
content views for covered activities; `Context.getResources()` /
`getString(int)` resolving through the resource table; and
in-memory `SharedPreferences` (per-name stores shared across
activities for the session, staged `Editor` mutations applied on
`commit()`/`apply()`). Honest limits (at the time): standard launch
mode only, no lifecycle callbacks beyond `onCreate`, no
`onActivityResult` delivery, preferences never persisted to disk.
Result delivery and the lifecycle minimum arrived in milestone 10.

## Supported before (Milestone 8)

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
real in milestone 7, and `Bundle` contents in milestone 9 (top of
this page). Still stubbed: cosmetic view setters. Interface default
methods are not modelled.

## Requirements for a fixture APK

- Single- or multi-dex (`classes.dex` + `classesN.dex`, merged by the loader since milestone 8)
- No JNI / `.so` libraries
- Entry: a launcher activity (binary AXML manifest with MAIN/LAUNCHER) that is an `Activity` subclass with `onCreate(Bundle)`, or a static `main` / no-arg `onCreate` on a findable class
- Uses only MVP Dalvik opcodes listed in `OPCODE_MVP.md`
- Framework calls limited to the HLE surface (`Log`, `println`, the view surface — `TextView`/`Button`/`EditText`/`LinearLayout`/`ViewGroup`, `Activity.setContentView` in both overloads, `findViewById`, click listeners — the `java.lang` string family: `String`, `StringBuilder`/`StringBuffer`, `CharSequence` — and, since milestone 9, `Bundle`, explicit `Intent`s + extras, activity navigation, `Resources.getString`, and in-memory `SharedPreferences`); XML layouts are inflated from `resources.arsc` + compiled `res/layout/*.xml`

## Not supported

- Play Store apps in general
- Google Play Services, Binder-heavy apps
- Implicit intents; lifecycle beyond onCreate/onResume and the
  options-menu callbacks (no onPause/onStop/onDestroy driving)
- AppCompat theme resolution (style bags + parent chains) and
  AppCompat's sub-decor inflation; WebView's web engine;
  file byte streams (java.io streams / SAF document contents)
- Full ART JIT/AOT, SurfaceFlinger, zygote
