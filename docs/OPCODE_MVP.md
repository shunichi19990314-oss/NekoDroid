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

Unimplemented opcodes log op+pc and halt the VM cleanly.
