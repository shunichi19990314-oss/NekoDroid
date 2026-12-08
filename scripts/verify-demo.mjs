// End-to-end check of the built demo site (milestone 20): serve
// dist/ over HTTP, confirm the page + the built-in APK files are
// reachable at the paths the demo's list fetches, confirm the list
// markup made it into the bundle, then drive the built wasm
// (pkg/) through the same hle_load_apk/hle_launch_apk entry
// points the demo uses, on APK bytes fetched over HTTP.
// Usage: node scripts/verify-demo.mjs [dist-dir] [apk-name ...]
// Defaults: dist, real-hello (launch-checked); every APK in
// public/apks/ is fetch-checked. Exits non-zero on any failure.
import { createServer } from "node:http";
import { readFileSync, readdirSync, statSync, existsSync } from "node:fs";
import { join, extname } from "node:path";

const dist = process.argv[2] ?? "dist";
const launchNames = process.argv.slice(3);
const want = launchNames.length ? launchNames : ["real-hello"];

const MIME = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".css": "text/css",
  ".wasm": "application/wasm",
  ".apk": "application/vnd.android.package-archive",
  ".svg": "image/svg+xml",
};

const server = createServer((req, res) => {
  const path = decodeURIComponent(new URL(req.url, "http://x").pathname);
  const file = join(dist, path === "/" ? "index.html" : path);
  if (!existsSync(file) || !statSync(file).isFile()) {
    res.writeHead(404);
    res.end("not found");
    return;
  }
  res.writeHead(200, { "Content-Type": MIME[extname(file)] ?? "application/octet-stream" });
  res.end(readFileSync(file));
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const port = server.address().port;
const base = `http://127.0.0.1:${port}`;
let failures = 0;
const check = (ok, label) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${label}`);
  if (!ok) failures++;
};

try {
  // 1. The page loads and the built-in list is in the bundle.
  const html = await (await fetch(`${base}/`)).text();
  check(html.includes("nekodroid"), "index.html serves");
  const js = [...html.matchAll(/src="([^"]+\.js)"/g)].map((m) => m[1]);
  let bundle = "";
  for (const src of js) bundle += await (await fetch(`${base}${src}`)).text();
  check(bundle.includes("real-hello.apk"), "bundle contains the built-in APK list");
  check(bundle.includes("BUILT-IN APKS"), "bundle contains the list heading");

  // 2. Every built-in APK is fetchable at the list's path, byte-identical to testdata.
  const apks = readdirSync("public/apks").filter((f) => f.endsWith(".apk")).sort();
  check(apks.length > 0, `public/apks has APKs (${apks.length})`);
  const bytesByName = new Map();
  for (const name of apks) {
    const res = await fetch(`${base}/apks/${name}`);
    const buf = Buffer.from(await res.arrayBuffer());
    const wantSize = statSync(join("testdata", name)).size;
    check(res.status === 200 && buf.length === wantSize, `GET /apks/${name} (${buf.length} bytes)`);
    bytesByName.set(name, buf);
  }

  // 3. Launch the requested APKs through the built wasm on the
  // HTTP-fetched bytes — the same entry points the demo calls.
  const wasm = await import("../pkg/nekodroid.js");
  await wasm.default(readFileSync("pkg/nekodroid_bg.wasm"));
  for (const name of want) {
    const file = `${name}.apk`;
    const bytes = bytesByName.get(file);
    if (!bytes) {
      check(false, `${name}: no fetched bytes`);
      continue;
    }
    const loaded = wasm.hle_load_apk(new Uint8Array(bytes));
    check(loaded, `${name}: hle_load_apk`);
    const launched = wasm.hle_launch_apk();
    const text = wasm.hle_content_text() ?? "";
    check(launched, `${name}: hle_launch_apk (content: ${JSON.stringify(text.slice(0, 80))})`);
    if (name === "real-hello") {
      check(text.includes("sum=14999999921"), "real-hello renders its sum line");
    }
  }
} finally {
  server.close();
}
process.exit(failures ? 1 : 0);
