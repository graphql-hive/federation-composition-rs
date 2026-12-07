// Builds the Node-API addon (crates/federation-composition-napi, release) and copies it to
// packages/federation-composition-napi/federation-composition.<platform>.node (gitignored), where index.js finds it before
// looking for the platform package.
//
//   pnpm napi:build                                  for this machine
//   pnpm napi:build --target aarch64-unknown-linux-gnu --out ../federation-composition-napi-linux-arm64-gnu
//
// --target is passed to cargo (default: the host); --out is the directory to copy into (default:
// packages/federation-composition-napi/; relative to it). The platform name comes from the target triple.
import { spawnSync } from "node:child_process";
import { copyFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { rustEnv } from "../federation-composition-wasm/rust-env.mts";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../..");
const { values } = parseArgs({
  options: { target: { type: "string" }, out: { type: "string" } },
});

/** Rust target triple -> the platform suffix of the platform packages (packages/federation-composition-napi-*). */
const platforms: Record<string, string | undefined> = {
  "x86_64-unknown-linux-gnu": "linux-x64-gnu",
  "aarch64-unknown-linux-gnu": "linux-arm64-gnu",
  "aarch64-apple-darwin": "darwin-arm64",
};
const hostTriples: Record<string, string | undefined> = {
  "linux-x64": "x86_64-unknown-linux-gnu",
  "linux-arm64": "aarch64-unknown-linux-gnu",
  "darwin-arm64": "aarch64-apple-darwin",
};
const hostTriple = hostTriples[`${process.platform}-${process.arch}`];

const target = values.target ?? hostTriple;
const platform = target === undefined ? undefined : platforms[target];
if (target === undefined || platform === undefined) {
  console.error(
    `no platform package for ${target ?? `${process.platform}-${process.arch}`}; supported: ${Object.keys(platforms).join(", ")}`,
  );
  process.exit(1);
}

const args = [
  "build",
  "--release",
  "--locked",
  "-p",
  "hive-federation-composition-napi",
];
if (values.target) args.push("--target", values.target);
console.log(`$ cargo ${args.join(" ")}`);
const { status, error } = spawnSync("cargo", args, {
  cwd: repo,
  env: rustEnv(),
  stdio: "inherit",
});
if (error) throw error;
if (status !== 0) process.exit(status ?? 1);

const lib = target.includes("apple-darwin")
  ? "libhive_federation_composition_napi.dylib"
  : "libhive_federation_composition_napi.so";
const built = path.join(
  repo,
  "target",
  ...(values.target ? [values.target] : []),
  "release",
  lib,
);
const out = path.join(
  path.resolve(here, values.out ?? "."),
  `federation-composition.${platform}.node`,
);
copyFileSync(built, out);
console.log(`-> ${path.relative(repo, out)}`);
