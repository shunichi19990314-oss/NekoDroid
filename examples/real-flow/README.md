# real-flow — the milestone-10 proof APK

A fifth real-toolchain APK (no Gradle, no AndroidX), built by
[`build.sh`](build.sh) through the genuine pipeline —
aapt2 → javac → d8 → zipalign → apksigner — and committed as
`testdata/real-flow.apk`. The Rust test
`real_flow_apk_runs_default_method_result_and_lifecycle` in
`src/android/runtime.rs` drives it end to end.

## The app

Two activities in `com.nekodroid.realflow`:

- **`Greeter`** — an app-defined interface with a *default method*
  `greeting(String)` (its body is a `StringConcatFactory`
  concatenation). `MainActivity` implements the interface and never
  overrides the method, so the title text only appears if the VM
  resolves the call to the interface's default body.
- **`MainActivity`** — shows the greeting as its title, keeps an
  "opens" counter in SharedPreferences guarded by a real
  `synchronized` block, and records lifecycle tokens (`create`,
  `pause`, `resume`, `result`) into a SharedPreferences "life" log.
  Its Edit button calls `startActivityForResult(intent, 7)`.
- **`EditorActivity`** — an EditText and a Done button whose listener
  is a lambda. Done packages the typed text into a result Intent,
  calls `setResult(RESULT_OK, data)` and `finish()`.

Back on the main screen, `onActivityResult` rewrites the title with
the edited name (again through the default method) and shows a
`Toast` ("Saved: …").

Expected trace (asserted by the test): launch renders
`Hello, World` / `opens=1` / `Edit` with life log `create;resume;`;
tapping Edit pauses Main (`…pause;`) and opens the editor; typing
"Neko" and tapping Done delivers the result — title becomes
`Hello, Neko`, the toast `Saved: Neko` is recorded, and the life log
ends `…result;resume;`.

## Compilation shape

Default javac settings; `d8 --min-api 26 --no-desugaring` (the
real-modern recipe). Concatenation stays `StringConcatFactory`
invoke-custom, the Done listener stays a `LambdaMetafactory` lambda,
and — because default interface methods are native from API 24 —
d8 leaves `Greeter.greeting` as a concrete virtual method of the
interface class def instead of desugaring it into a companion class.
