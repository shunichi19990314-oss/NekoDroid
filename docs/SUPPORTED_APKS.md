# Supported APKs

NekoDroid's browser APK path is a constrained HLE Dalvik runner. It is not full Android.

## Supported now (Milestone 2)

| APK | Notes |
|-----|--------|
| `testdata/hello.apk` | Single DEX, no native `.so`, prints via HLE Log / canvas text |
| arith DEX (in-tree fixture) | `build_arith_dex`: 2+3 → `printInt` → logs `5` |
| ops DEX (in-tree fixture) | `build_ops_dex`: lit8/lit16 arithmetic, instance + static field round-trips, counted loop → logs `164, 78, 15, 10` |
| strings DEX (in-tree fixture) | `build_strings_dex`: StringBuilder append chain, String equals/length/substring/valueOf → logs `Hello, count=42, 1, 15, Hello, 7` |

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
