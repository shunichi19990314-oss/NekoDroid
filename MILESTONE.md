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

### Next (milestone 3 candidates)

- Wide values in the VM core: a 64-bit `Value` variant plus
  `move-wide` / `return-wide` / `const-wide` and the `long` binops, so
  DEX methods (not just HLE boundaries) can carry longs. Note the frame
  argument layout: `push_frame` currently places ins one register each,
  so wide params in DEX-to-DEX calls need care.
- Arrays of objects end-to-end: `aget-object`/`aput-object` exist only as
  the generic int forms today; object arrays plus `filled-new-array` /
  `fill-array-data` payloads are still missing.
- Exceptions: `throw`, `move-exception`, and try/catch tables are not
  parsed yet (the DEX parser skips `tries_size`); faults currently halt
  the VM. String index/charAt out-of-bounds is lenient (returns 0)
  precisely because there is no exception machinery to throw into.
- `packed-switch` / `sparse-switch` payload decoding.
- `invoke-*/range` (0x74–0x78) for methods with many arguments.
