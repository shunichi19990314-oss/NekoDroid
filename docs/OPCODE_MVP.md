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
- [x] Long arithmetic: `add`/`sub`/`mul`/`div`/`rem`/`and`/`or`/`xor-long` (0x9b–0xa2) and `/2addr` forms (0xbb–0xc2); `shl`/`shr`/`ushr-long` (0xa3–0xa5, 0xc3–0xc5) with the distance in a plain int register masked to 6 bits; `neg-long` / `not-long` (0x7d–0x7e); `cmp-long` (0xaa). Division by zero halts like an uncaught `ArithmeticException`; `MIN / -1` wraps.
- [x] Conversions: `int-to-long` / `long-to-int` plus the full float/double bridge (0x81–0x8c) — doubles ride the same 64-bit storage as bit patterns. Full double *arithmetic* (`add-double` etc.) is still unimplemented.
- [x] `iget-wide` / `iput-wide` / `sget-wide` / `sput-wide`, backed by the real field storage.
- [x] Arrays: `aget-wide` / `aput-wide` (0x45 / 0x4c), `aget-object` / `aput-object` (0x46 / 0x4d), sub-int `aget-*` / `aput-*` variants with load-time narrowing (0x47–0x51), `filled-new-array` (0x24) and `filled-new-array/range` (0x25) for both narrow and wide element types, and `fill-array-data` (0x26) with payload parsing for element widths 1/2/4/8. `new-array` on reference-component types now null-fills its elements.
- [x] **Field opcode renumbering (bug fix)**: milestones 1–2 skipped the `*-wide` slot in the iget/iput/sget/sput families, shifting boolean/byte/char/short one position low versus the Dalvik spec (0x53 decoded as `iget-boolean`; it is really `iget-wide`). All four families now match the official table, with the wide variants implemented. Object variants were already correct.

Covered end-to-end by the `wide` fixture DEX (`build_wide_dex`): a long accumulator above 2^32 round-trips through a DEX method via `return-wide`, `fill-array-data` arrays sum in a loop, and an object array reads back — printing `14999999921, 150, 7, 5000000007, beta, 2`.

Still missing (milestone 4 candidates): exception machinery (`throw`, `move-exception`, try/catch tables — the DEX parser still skips `tries_size`), `packed-switch` / `sparse-switch` payloads, `invoke-*/range` (0x74–0x78), double arithmetic, and multidex.

Unimplemented opcodes log op+pc and halt the VM cleanly.
