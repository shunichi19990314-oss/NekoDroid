# Supported APKs

NekoDroid's browser APK path is a constrained HLE Dalvik runner. It is not full Android.

## Supported now (Milestone 4)

| APK | Notes |
|-----|--------|
| `testdata/hello.apk` | Single DEX, no native `.so`, prints via HLE Log / canvas text |
| arith DEX (in-tree fixture) | `build_arith_dex`: 2+3 → `printInt` → logs `5` |
| ops DEX (in-tree fixture) | `build_ops_dex`: lit8/lit16 arithmetic, instance + static field round-trips, counted loop → logs `164, 78, 15, 10` |
| strings DEX (in-tree fixture) | `build_strings_dex`: StringBuilder append chain, String equals/length/substring/valueOf → logs `Hello, count=42, 1, 15, Hello, 7` |
| wide DEX (in-tree fixture) | `build_wide_dex`: long accumulator > 2^32 through a DEX method (`return-wide`), `fill-array-data` int/long arrays summed in a loop, `filled-new-array(/range)`, object array readback → logs `14999999921, 150, 7, 5000000007, beta, 2` |
| exceptions DEX (in-tree fixture) | `build_exceptions_dex`: try/catch div-by-zero printing the caught message, packed + sparse switch, double addition via `println(D)`, `invoke-static/range` sum, exception propagating from a callee into the caller's catch → logs `/ by zero, 200, 700, 3.75, 21, 55`; its `boom()` method verifies the uncaught-exception halt report |

Milestone 4 also widens what ordinary DEX can use: full exception
machinery (try/catch tables parsed from the DEX, `throw` /
`move-exception`, handler matching up the superclass chain, catch-all
handlers, propagation across frames, and a clear
`Uncaught exception: <class>: <message>` halt); real exception objects
for VM faults (`ArithmeticException`, `NullPointerException`,
`ArrayIndexOutOfBoundsException`, `StringIndexOutOfBoundsException`);
`packed-switch` / `sparse-switch`; the `invoke-*/range` family; and
float + double arithmetic with `cmpg`/`cmpl` compares. Virtual dispatch
is still shallow (no superclass method lookup) and the class model has
no interfaces — those are milestone 5.

## Requirements for a fixture APK

- One `classes.dex` (no multidex)
- No JNI / `.so` libraries
- Entry: static `main` or `onCreate` on a class we can find
- Uses only MVP Dalvik opcodes listed in `OPCODE_MVP.md`
- Framework calls limited to stubbed HLE methods (`Log`, `println`, simple `TextView`/`Activity` hooks, and the `java.lang` string family: `String`, `StringBuilder`/`StringBuffer`, `CharSequence`)

## Not supported

- Play Store apps in general
- Multidex, Google Play Services, Binder-heavy apps
- Full ART JIT/AOT, SurfaceFlinger, zygote
