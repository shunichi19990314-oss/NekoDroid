# real-nav — a two-activity app built with the real Android toolchain

The milestone-9 proof app for the NekoDroid fork's HLE runner: the
first example with **more than one screen**.

- `MainActivity` (the launcher) shows a title and a **Go** button
  from an XML layout. Tapping it composes `"Hello from " +
  getString(R.string.sender_name)`, puts the result into an explicit
  `Intent` as a String extra, and calls `startActivity`.
- `DetailActivity` reads the extra back with
  `getIntent().getStringExtra(...)`, displays it, and increments a
  visit counter kept in `SharedPreferences` — so Back → Go again
  shows `visits=2`, proving the preferences store is shared across
  activities and survives the first detail instance.

Built with the genuine pipeline (aapt2 → javac → d8 → zipalign →
apksigner, debug key) by `build.sh`; the signed APK is committed as
`testdata/real-nav.apk` and driven end-to-end by the Rust test
`real_nav_apk_navigates_with_extras_and_prefs`.

Source level is **-source 8** (like real-hello / real-layout):
string concatenation is `StringBuilder` chains and the listener is
an anonymous class. The invokedynamic shapes are covered by
`examples/real-modern/`; this app exists to exercise the navigation
surface — `const-class` feeding `Intent.<init>(Context, Class)`,
intent extras, `getIntent`, `Resources.getString`, and
`SharedPreferences` — in the desugared shape most AGP APKs ship.
