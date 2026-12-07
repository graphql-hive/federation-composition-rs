// Which implementation the package picks, and that both give the same results through it.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import test from "node:test";

/** Runs `script` (CommonJS) in a new Node.js process with `env` added, and returns its stdout. */
function node(script: string, env: Record<string, string> = {}): string {
  return execFileSync(process.execPath, ["-e", script], {
    cwd: import.meta.dirname,
    env: { ...process.env, ...env },
    encoding: "utf8",
  });
}

const compose = `
  const fc = require("@graphql-hive/federation-composition");
  const result = fc.composeServices([
    { name: "a", sdl: 'extend schema @link(url: "https://specs.apollo.dev/federation/v2.3", import: ["@inaccessible"]) type Query { a: Int b: Int @inaccessible }' },
  ]);
  const failure = fc.composeServices([
    { name: "a", sdl: "type Query { a: Int }" },
    { name: "b", sdl: "type Query { a: String }" },
  ]);
  console.log(JSON.stringify({
    backend: fc.backend,
    supergraphSdl: result.supergraphSdl,
    publicSdl: result.publicSdl,
    errors: failure.errors.map((e) => ({ message: e.message, code: e.code ?? null })),
  }));
`;

test("FEDERATION_COMPOSITION_BACKEND forces the implementation, with the same results", () => {
  const wasm = JSON.parse(
    node(compose, { FEDERATION_COMPOSITION_BACKEND: "wasm" }),
  );
  assert.equal(wasm.backend, "wasm");
  let napi;
  try {
    napi = JSON.parse(
      node(compose, { FEDERATION_COMPOSITION_BACKEND: "napi" }),
    );
  } catch {
    // No binary for this platform: nothing to compare with.
    return;
  }
  assert.equal(napi.backend, "napi");
  assert.deepEqual({ ...napi, backend: "wasm" }, wasm);
});

test("picks the addon where it loads, else WebAssembly", () => {
  const { backend } = JSON.parse(
    node(compose, { FEDERATION_COMPOSITION_BACKEND: "" }),
  );
  let addonLoads = true;
  try {
    node('require("@graphql-hive/federation-composition-napi")');
  } catch {
    addonLoads = false;
  }
  assert.equal(backend, addonLoads ? "napi" : "wasm");
});

test("rejects an unknown FEDERATION_COMPOSITION_BACKEND", () => {
  assert.throws(
    () => node(compose, { FEDERATION_COMPOSITION_BACKEND: "js" }),
    /must be "napi" or "wasm"/,
  );
});
