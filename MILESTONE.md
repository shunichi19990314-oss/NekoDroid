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

### Next (milestone 4 candidates)

- Exceptions: `throw`, `move-exception`, and try/catch tables are not
  parsed yet (the DEX parser skips `tries_size`); faults currently halt
  the VM. String index/charAt out-of-bounds is lenient (returns 0)
  precisely because there is no exception machinery to throw into.
  Division by zero and array bounds faults should become catchable
  `ArithmeticException` / `ArrayIndexOutOfBoundsException` once this
  lands.
- `packed-switch` / `sparse-switch` payload decoding (same payload
  machinery as `fill-array-data`, which now exists).
- `invoke-*/range` (0x74–0x78) for methods with many arguments; the
  wide-aware argument collection in `do_invoke` already handles pairs,
  so this is mostly the 3rc decode plus a consecutive-register arg
  walk.
- Double arithmetic (`add-double` family) on the wide bit patterns,
  and `instance-of` (0x20) once the HLE models class hierarchy.
