// The browser entry (browser.mjs), as a bundler resolves it (the "browser" condition), run in
// Node.js: fetch() of the .wasm file URL is served from disk, as a web server would serve it.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import test from "node:test";

const PACKAGE = "@graphql-hive/federation-composition-wasm";

/** fetch() for file: URLs, in the child process. */
const fetchFiles = `
  const fetchUrl = globalThis.fetch;
  globalThis.fetch = async (input) => {
    const url = new URL(input instanceof Request ? input.url : String(input));
    if (url.protocol !== "file:") return fetchUrl(input);
    const { readFile } = await import("node:fs/promises");
    return new Response(await readFile(url), { headers: { "content-type": "application/wasm" } });
  };
`;

/** Runs `script` (an ES module) in a Node.js process that resolves the "browser" condition. */
function browser(script: string): string {
  return execFileSync(
    process.execPath,
    [
      "--conditions=browser",
      "--import",
      `data:text/javascript,${encodeURIComponent(fetchFiles)}`,
      "--input-type=module",
      "-e",
      script,
    ],
    { cwd: import.meta.dirname, encoding: "utf8" },
  );
}

const services = [
  {
    name: "a",
    sdl: 'extend schema @link(url: "https://specs.apollo.dev/federation/v2.3", import: ["@inaccessible"]) type Query { a: Int b: Int @inaccessible }',
  },
];

test("resolves to browser.mjs and composes as the Node.js entry does", async () => {
  const out = JSON.parse(
    browser(`
      import * as fc from "${PACKAGE}";
      const services = ${JSON.stringify(services)};
      const result = fc.composeServices(services);
      const failure = fc.composeServices([
        { name: "a", sdl: "type Query { a: Int }" },
        { name: "b", sdl: "type Query { a: String }" },
      ]);
      console.log(JSON.stringify({
        entry: import.meta.resolve("${PACKAGE}"),
        exports: Object.keys(fc).sort(),
        supergraphSdl: result.supergraphSdl,
        publicSdl: result.publicSdl,
        errors: failure.errors,
      }));
    `),
  );
  assert.match(out.entry, /\/browser\.mjs$/);
  const node = await import(PACKAGE);
  const expected = node.composeServices(services);
  assert.equal(out.supergraphSdl, expected.supergraphSdl);
  assert.equal(out.publicSdl, expected.publicSdl);
  assert.equal(out.errors.length, 1);
  assert.deepEqual(
    out.exports,
    Object.keys(node)
      .filter((k) => k !== "default" && k !== "module.exports")
      .sort(),
  );
});

test("throws for SDL that does not parse", () => {
  const out = browser(`
    import { composeServices } from "${PACKAGE}";
    try { composeServices([{ name: "x", sdl: "type Query {" }]); } catch (e) { console.log(e.message); }
  `);
  assert.match(out, /Syntax Error/);
});
