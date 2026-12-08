# Supported APKs

NekoDroid's browser APK path is a constrained HLE Dalvik runner. It is not full Android.

## Supported now (Milestone 5)

| APK | Notes |
|-----|--------|
| `testdata/hello.apk` | Single DEX, no native `.so`, prints via HLE Log / canvas text |
| arith DEX (in-tree fixture) | `build_arith_dex`: 2+3 → `printInt` → logs `5` |
| ops DEX (in-tree fixture) | `build_ops_dex`: lit8/lit16 arithmetic, instance + static field round-trips, counted loop → logs `164, 78, 15, 10` |
| strings DEX (in-tree fixture) | `build_strings_dex`: StringBuilder append chain, String equals/length/substring/valueOf → logs `Hello, count=42, 1, 15, Hello, 7` |
| wide DEX (in-tree fixture) | `build_wide_dex`: long accumulator > 2^32 through a DEX method (`return-wide`), `fill-array-data` int/long arrays summed in a loop, `filled-new-array(/range)`, object array readback → logs `14999999921, 150, 7, 5000000007, beta, 2` |
| exceptions DEX (in-tree fixture) | `build_exceptions_dex`: try/catch div-by-zero printing the caught message, packed + sparse switch, double addition via `println(D)`, `invoke-static/range` sum, exception propagating from a callee into the caller's catch → logs `/ by zero, 200, 700, 3.75, 21, 55`; its `boom()` method verifies the uncaught-exception halt report |
| activity APK (in-tree fixture) | `build_activity_apk`: real binary AXML manifest; an `Activity` subclass overriding `onCreate(Bundle)` builds a `TextView` in a `LinearLayout` and calls `setContentView` — rendered text `Activity: main-title / from-base` (override + base-class dispatch both exercised). The same DEX's `CastChecks.main` covers `instance-of`/`check-cast` incl. interfaces and a caught `ClassCastException` |

Milestone 5 adds the class hierarchy and the first real launch path:
class defs parse `interfaces_off`; `invoke-virtual`/`invoke-interface`
resolve through the receiver's superclass chain (overrides win);
`invoke-super` starts at the calling class's superclass;
`instance-of` is real and `check-cast` throws a catchable
`ClassCastException`; binary AXML manifests yield the package and the
MAIN/LAUNCHER activity; and an Activity-subclass launcher is
instantiated with `onCreate(Bundle)` dispatched virtually, with a
minimal real view surface (`TextView` text, `ViewGroup.addView`,
`Activity.setContentView` rendering to the canvas text path).

Stubbed, honestly: `setContentView(int)` (no XML layout inflation),
`findViewById` (returns null), `setOnClickListener` (recorded, never
invoked — no event loop), `Bundle` contents, and cosmetic view
setters. Interface default methods are not modelled.

## Requirements for a fixture APK

- One `classes.dex` (no multidex)
- No JNI / `.so` libraries
- Entry: a launcher activity (binary AXML manifest with MAIN/LAUNCHER) that is an `Activity` subclass with `onCreate(Bundle)`, or a static `main` / no-arg `onCreate` on a findable class
- Uses only MVP Dalvik opcodes listed in `OPCODE_MVP.md`
- Framework calls limited to stubbed HLE methods (`Log`, `println`, the milestone-5 view surface — `TextView`/`LinearLayout`/`ViewGroup`/`Activity.setContentView` — and the `java.lang` string family: `String`, `StringBuilder`/`StringBuffer`, `CharSequence`)

## Not supported

- Play Store apps in general
- Multidex, Google Play Services, Binder-heavy apps
- Full ART JIT/AOT, SurfaceFlinger, zygote
