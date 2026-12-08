# real-data — a word counter on the core-library surface

A minimal but real Android app, built with the genuine toolchain
(aapt2 → javac → d8 → zipalign → apksigner, see `build.sh`) and
committed as `testdata/real-data.apk`. It is the milestone-11 proof
APK for the fork's HLE runner.

The app is deliberately boring as an *app* — its job is to be a
dense carrier of the `java.util` / `java.lang` calls ordinary code
makes constantly:

- `ArrayList` seeded with duplicate words, iterated with the
  enhanced for loop (the `iterator()` / `hasNext()` / `next()`
  pattern javac emits);
- `HashMap<String, Integer>` counting with autoboxed
  `Integer.valueOf` / `intValue`, read back through `get`;
- `new ArrayList<>(counts.keySet())` — a collection-copy
  constructor over a live map view;
- `Collections.sort` on the keys (natural ordering);
- `String.format("%s:%d", …)` and `String.format("%d x2 = %d", …)`;
- a click handler that `trim()`s the EditText, runs
  `Integer.parseInt`, and catches `NumberFormatException` to show
  a `Toast` — so the parse failure path has to be a real,
  catchable exception, not a halt.

Source level is javac `-source 8` (see `build.sh`), like most AGP
output: string concatenation is `StringBuilder` chains and the
listener is an anonymous class. The invokedynamic shapes are
covered by `examples/real-modern` and `examples/real-flow`.
