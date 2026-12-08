# real-list — a real APK with a ListView, ArrayAdapter and AlertDialog

A minimal Android app written in plain Java, built **without Gradle**
through the same pipeline Android Studio drives:

```
aapt2 compile/link  →  javac  →  d8  →  zipalign  →  apksigner
```

The result is committed as `testdata/real-list.apk` and exercised by
the Rust test `real_list_apk_lists_notes_and_deletes_via_dialog`
(`src/android/runtime.rs`), which loads it with the fork's HLE
runner, launches its Activity, taps rows, answers the confirmation
dialog both ways, and asserts the rendered text at every step.

## What the app does

`MainActivity extends android.app.Activity` (no AndroidX). Its
layout (`res/layout/main.xml`) is a `LinearLayout` with a header
`TextView`, a counter `TextView` (`@+id/count`, initially
`Deleted: 0`) and a `ListView` (`@+id/notes_list`). In `onCreate`
the activity:

- seeds an `ArrayList<String>` with three notes and binds a
  `ListView` to `new ArrayAdapter<>(this,
  android.R.layout.simple_list_item_1, notes)` — the adapter reads
  through to that very list, so later list mutations are the
  adapter's rows;
- registers an `AdapterView.OnItemClickListener` that asks, via a
  fluent `AlertDialog.Builder`, `Delete this note?`:
  - **Delete** (positive, a real listener) removes the note from
    the backing list, calls `adapter.notifyDataSetChanged()`,
    increments a `deletions` field and rewrites the counter to
    `Deleted: <n>`;
  - **Cancel** (negative) is passed a `null` listener, as real
    apps often leave it — it only dismisses.

Expected behaviour in the runner:

```
launch            → "Notes\nDeleted: 0\nBuy milk\nCall mom\nRead book"
tap row 1         → dialog lines appended:
                    "[dialog] Delete note\nDelete this note?\n[Delete] [Cancel]"
click Cancel (-2) → dialog gone, rows unchanged, counter still 0
tap row 1, Delete → "Notes\nDeleted: 1\nBuy milk\nRead book"
```

## Rebuilding

Same toolchain as `examples/real-hello` (Temurin JDK 21 in `~/jdk`,
Android SDK build-tools 35.0.0 + platform android-35 in
`~/android-sdk`):

```sh
export JAVA_HOME=~/jdk ANDROID_HOME=~/android-sdk
./build.sh   # writes ../../testdata/real-list.apk
```

Honest notes, same as real-layout: `javac -source 8` keeps string
concatenation on `StringBuilder` and listeners as anonymous classes,
and the APK is single-dex. The runner's list rendering is
text-based: a row renders as the item's `toString()` text (resolved
through the DEX override when the item class defines one), and the
row layout resource the adapter was constructed with
(`android.R.layout.simple_list_item_1`) is accepted but not
inflated. The dialog is rendered as text lines appended to the
content, not as an overlay.
