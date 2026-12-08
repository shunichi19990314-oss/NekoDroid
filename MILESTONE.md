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

### Next (milestone 5 candidates)

- **Class hierarchy + virtual dispatch depth**: `find_encoded` matches
  only the exact method idx, and `invoke-super` / `invoke-interface`
  resolve exactly like `invoke-virtual`. Real code overrides methods
  and calls them through base-class and interface refs, so method
  resolution should walk the receiver's class hierarchy (and the DEX
  class defs need their interface lists parsed — today `interfaces_off`
  is ignored, which is also why exception matching cannot see
  interfaces).
- **Activity framework stubs**: an `Activity` lifecycle path
  (`onCreate` dispatch, `setContentView`, a view tree) so APKs with a
  real launcher activity get further than `main`-style fixtures.
- `instance-of` (0x20) on the hierarchy walker milestone 4 built, and
  a `check-cast` that actually throws `ClassCastException`.
- Multidex (`classes2.dex`, …) in the APK loader.
