// Packs the npm packages that are built on this machine into e2e/pack (gitignored), for
// registry.test.mts, at one version (default 0.0.0-e2e):
//
// - @graphql-hive/federation-composition-wasm, if `pnpm wasm:build` was run (packages/federation-composition-wasm/pkg);
// - @graphql-hive/federation-composition-napi and the platform package of this machine, if
//   `pnpm napi:build` was run
//   (packages/federation-composition-napi/federation-composition.<platform>.node);
// - @graphql-hive/federation-composition, if both of the above were packed (it depends on them).
//
// The package.json files it changes (versions) are restored afterwards.
//
//   pnpm --filter e2e tarballs [--version 1.2.3-e2e.0]
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..");
const out = path.join(here, "pack");
const { values } = parseArgs({
  options: { version: { type: "string", default: "0.0.0-e2e" } },
});
const { version } = values;

const manifests = [
  ...fs
    .readdirSync(path.join(repo, "packages"))
    .map((p) => `packages/${p}/package.json`),
].map((f) => path.join(repo, f));
const saved = new Map(manifests.map((f) => [f, fs.readFileSync(f)]));
const copied: string[] = [];

function pack(dir: string): void {
  execFileSync("npm", ["pack", "--pack-destination", out], {
    cwd: dir,
    stdio: ["ignore", "ignore", "inherit"],
  });
  console.log(`packed ${path.relative(repo, dir) || "."}`);
}

fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(out);
try {
  const npmDir = path.join(repo, "packages/federation-composition-wasm");
  const wasmBuilt = fs.existsSync(path.join(npmDir, "pkg"));
  if (wasmBuilt) {
    execFileSync(
      "npm",
      ["version", version, "--no-git-tag-version", "--allow-same-version"],
      { cwd: npmDir, stdio: "ignore" },
    );
    pack(npmDir);
  } else {
    console.log("skipping the WebAssembly package: run `pnpm wasm:build`");
  }

  const binaries = fs
    .readdirSync(path.join(repo, "packages/federation-composition-napi"))
    .filter((f) => /^federation-composition\..+\.node$/.test(f));
  if (binaries.length > 0) {
    execFileSync(
      process.execPath,
      [
        path.join(repo, "packages/federation-composition-napi/set-version.mts"),
        version,
      ],
      { stdio: "ignore" },
    );
    for (const binary of binaries) {
      const platform = binary.split(".")[1];
      const dest = path.join(
        repo,
        "packages",
        `federation-composition-napi-${platform}`,
        binary,
      );
      fs.copyFileSync(
        path.join(repo, "packages/federation-composition-napi", binary),
        dest,
      );
      copied.push(dest);
      pack(path.dirname(dest));
    }
    pack(path.join(repo, "packages/federation-composition-napi"));
  } else {
    console.log("skipping the Node-API packages: run `pnpm napi:build`");
  }

  if (wasmBuilt && binaries.length > 0) {
    execFileSync(
      process.execPath,
      [
        path.join(repo, "packages/federation-composition/set-version.mts"),
        version,
      ],
      { stdio: "ignore" },
    );
    pack(path.join(repo, "packages/federation-composition"));
  } else {
    console.log(
      "skipping @graphql-hive/federation-composition: it needs both packages above",
    );
  }
} finally {
  for (const [file, contents] of saved) fs.writeFileSync(file, contents);
  for (const file of copied) fs.rmSync(file);
}
console.log(`-> ${path.relative(repo, out)}`);
