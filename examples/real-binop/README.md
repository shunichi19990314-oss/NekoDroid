# real-binop — a real APK whose DEX is full of true 23x binops

A minimal Android app written in plain Java, built **without Gradle**
through the same pipeline Android Studio drives:

```
aapt2 compile/link  →  javac  →  d8  →  zipalign  →  apksigner
```

The result is committed as `testdata/real-binop.apk` and exercised by
the Rust test `real_binop_apk_runs_true_23x_binops`
(`src/android/runtime.rs`), which loads it with the fork's HLE runner,
launches its Activity, and asserts the rendered view text.

## Why this app exists

Milestone 14 audited every instruction format the fork's Dalvik
decoder handles against the spec. The headline finding: the **23x
binop family** (register-register arithmetic: `add-int`,
`mul-long`, `add-float`, `cmp-long`, …) was decoded as a
three-code-unit form with the two source registers in separate
units. Real DEX packs both sources into ONE code unit — two units
total. The hand-built test fixtures encoded the same wrong form, so
the bug was invisible until the audit; the real apps tested before
only reached binops through the `lit8` and `/2addr` forms.

This app is the regression proof. Its `compute` method is shaped so
d8 must emit genuine 23x instructions:

- every input is a **method parameter**, so javac cannot
  constant-fold the arithmetic away;
- every intermediate stays **live** until the result string is
  composed, so d8 allocates distinct registers instead of
  collapsing the work into in-place `/2addr` forms.

`dexdump` of the shipped DEX (rebuild with `./build.sh`, then
`dexdump -d build/dex/classes.dex`) shows:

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

Note the second line's shape: `9000 1314` is two code units — the
second packs v19 (low byte) and v20 (high byte). The same dump also
caught a second audit finding in the wild: d8 emits
`const-wide/high16` (0x19) for the double literal `1.0`, an opcode
the decoder previously didn't implement at all.

## What the app does

`MainActivity extends android.app.Activity` (no AndroidX, no XML
layouts — one programmatic `TextView`). `onCreate` calls
`compute(37, 5, 5000000007L, 123456789L, 1.5f, 2.25f, 1.5, 2.25)`
and renders its result:

```
i=268 l=5123456796/617283945864197523/4876543218 f=3.75/3.375 d=3.75/3.375 cmp=1
```

(ints 37/5 → 42+32+185+7+2 = 268; longs
5000000007 ± 123456789 and 5000000007 × 123456789 =
617283945864197523; floats and doubles 1.5/2.25 → 3.75 and 3.375,
the double product scaled by the `const-wide/high16` 1.0;
`cmp-long` answers 1 for 5000000007 > 123456789. Every number was
computed independently of the VM.)

Source level: javac runs at `-source 8` (see `build.sh`), so string
concatenation is `StringBuilder` chains — the invokedynamic shapes
are `examples/real-modern/`'s job. This APK's one job is the 23x
forms.
