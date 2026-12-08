// Builds the npm package @graphql-hive/federation-composition-wasm:
// crates/federation-composition-wasm into packages/federation-composition-wasm/pkg (gitignored): cargo (release,
// wasm32-unknown-unknown) with the rustup toolchain, then wasm-bindgen
// --target nodejs (index.js wraps it) and --target web (browser.mjs wraps it), then wasm-opt
// if it is installed.
//
//   pnpm wasm:build            release build
//   pnpm wasm:build --dev      debug build (faster to compile, slower to run)
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { rustEnv } from "./rust-env.mts";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../..");
const out = path.join(here, "pkg");
const dev = process.argv.includes("--dev");
const profile = dev ? "debug" : "release";

const env = rustEnv();

function run(cmd, args, cwd = repo) {
  console.log(`$ ${cmd} ${args.join(" ")}`);
  const r = spawnSync(cmd, args, { cwd, env, stdio: "inherit" });
  if (r.error) throw r.error;
  if (r.status !== 0) process.exit(r.status ?? 1);
}

run("cargo", [
  "build",
  "-p",
  "hive-federation-composition-wasm",
  "--target",
  "wasm32-unknown-unknown",
  ...(dev ? [] : ["--release"]),
]);

// wasm-bindgen-cli must match the wasm-bindgen crate version exactly.
const lock = fs.readFileSync(path.join(repo, "Cargo.lock"), "utf8");
const crateVersion = /name = "wasm-bindgen"\nversion = "([^"]+)"/.exec(
  lock,
)?.[1];
let cliVersion = null;
try {
  cliVersion = execFileSync("wasm-bindgen", ["--version"], {
    env,
    encoding: "utf8",
  })
    .trim()
    .split(" ")[1];
} catch {}
if (cliVersion !== crateVersion) {
  console.error(
    `wasm-bindgen-cli ${cliVersion ?? "is not installed"}; the crate uses ${crateVersion}. Install it with:\n` +
      `  cargo install wasm-bindgen-cli --version '=${crateVersion}' --locked`,
  );
  process.exit(1);
}

fs.rmSync(out, { recursive: true, force: true });
const wasmFile = path.join(
  repo,
  "target/wasm32-unknown-unknown",
  profile,
  "hive_federation_composition_wasm.wasm",
);
run("wasm-bindgen", ["--target", "nodejs", "--out-dir", out, wasmFile]);

// The browser entry's glue (browser.mjs). wasm-bindgen writes the same .wasm for both targets,
// so only the JavaScript is kept, next to the nodejs glue: it fetches the .wasm relative to
// itself.
const web = path.join(out, "web");
run("wasm-bindgen", ["--target", "web", "--out-dir", web, wasmFile]);
const sameWasm = (name) =>
  fs
    .readFileSync(path.join(out, name))
    .equals(fs.readFileSync(path.join(web, name)));
if (!sameWasm("hive_federation_composition_wasm_bg.wasm")) {
  console.error(
    "wasm-bindgen wrote different .wasm files for the nodejs and web targets",
  );
  process.exit(1);
}
fs.renameSync(
  path.join(web, "hive_federation_composition_wasm.js"),
  path.join(out, "hive_federation_composition_wasm.web.js"),
);
fs.rmSync(web, { recursive: true });

const wasmOpt = spawnSync("wasm-opt", ["--version"], { env });
const bindgenWasm = path.join(out, "hive_federation_composition_wasm_bg.wasm");
if (!dev && wasmOpt.status === 0) {
  // -O3, but without inlining large functions into their callers: V8 compiles each hot function
  // with TurboFan, whose memory grows with the function's size, and -O3's default inlining
  // (functions of 116 KB) nearly doubled the process's memory on small schemas
  // (bench/fixtures/large-graph: 199 MB -> 107 MB) for no speed.
  run("wasm-opt", [
    "-O3",
    "--flexible-inline-max-function-size=20",
    "--one-caller-inline-max-function-size=200",
    "--enable-bulk-memory",
    "--enable-nontrapping-float-to-int",
    "--enable-sign-ext",
    "--enable-mutable-globals",
    "--enable-reference-types",
    "--enable-multivalue",
    bindgenWasm,
    "-o",
    bindgenWasm,
  ]);
} else if (!dev) {
  console.log(
    "wasm-opt not found; skipping (install binaryen for a smaller, faster build)",
  );
}
console.log(
  `built ${path.relative(repo, out)} (${(fs.statSync(bindgenWasm).size / 1e6).toFixed(2)} MB)`,
);
