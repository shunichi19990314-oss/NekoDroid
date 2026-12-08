# real-custom — a task list with an app-defined adapter

The eighth real Android app in this repository, built with the
real toolchain (see `build.sh`: aapt2 → javac → d8 → zipalign →
apksigner, JDK 21 + build-tools 35, no Gradle, no AndroidX) and
committed as `testdata/real-custom.apk`. It is the milestone-13
proof app.

What it exercises:

- **A DEX-implemented `BaseAdapter`.** `TaskAdapter` is the app's
  own subclass over a `Task[]`. The emulator resolves its rows by
  invoking the adapter's real `getCount()` / `getItem(int)` /
  `getItemId(int)` in the VM between render passes; row text comes
  from `Task.toString()`, composed in DEX. `getView` is
  implemented in the app (a plain `TextView` per row) but the
  emulator's text renderer does not call it — it materialises rows
  from the item, the documented milestone-12/13 approximation.
- **Real item ids.** Row taps deliver the adapter's
  `getItemId(position)` — the task's own `id` field (101, 102,
  103), not the row position — and the activity shows it in the
  status line (`tapped id=102`).
- **Array component types.** `onCreate` runs array assignability
  checks whose results land in the status line:
  `String[] instanceof Object[]` (true, covariance),
  `Object`-held `String[] instanceof String[]` (true),
  `instanceof Integer[]` (false), `instanceof Cloneable` (true),
  and a `(Integer[])` cast of a `String[]` caught as a
  `ClassCastException`. Expected status:
  `checks: true,true,false,true,cast-caught`.

Source level is javac `-source 8` (like real-list), so listeners
are anonymous classes and string concatenation is `StringBuilder`;
the invokedynamic shapes are real-modern's coverage.

The Rust test `real_custom_apk_uses_dex_adapter_and_array_types`
(in `src/android/runtime.rs`) launches the APK, asserts the exact
rendered rows and status line, taps a row, and asserts the status
line reports the adapter's real item id.
