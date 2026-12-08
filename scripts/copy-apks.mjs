// Copy the built-in demo APKs from testdata/ into public/apks/ so Vite
// ships them with the Pages site (milestone 20: the demo's built-in
// APK list fetches them same-origin, no file picker needed).
//
// testdata/ stays the single source of truth — public/apks/ is
// generated (gitignored) and rebuilt by `npm run build` and the
// Pages workflow. Copies are skipped when the destination already
// matches (same size), so repeated builds are cheap.
import { cpSync, existsSync, mkdirSync, readdirSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const src = join(root, "testdata");
const dest = join(root, "public", "apks");

mkdirSync(dest, { recursive: true });

// Only the APKs the demo's built-in list offers (same list as
// BUILTIN_APKS in src/main.ts): testdata also holds fixtures
// (hello.apk, bad.apk) that are not demo entries.
const apks = [
  "real-hello.apk",
  "real-layout.apk",
  "real-modern.apk",
  "real-nav.apk",
  "real-flow.apk",
  "real-data.apk",
  "real-list.apk",
  "real-custom.apk",
  "real-binop.apk",
  "editor.apk",
  "diary.apk",
  "coffee.apk",
  "uhabits.apk",
];
let copied = 0;
for (const name of apks) {
  const from = join(src, name);
  const to = join(dest, name);
  if (existsSync(to) && statSync(to).size === statSync(from).size) continue;
  cpSync(from, to);
  copied++;
}
console.log(`copy-apks: ${apks.length} APK(s) in public/apks/ (${copied} copied)`);
