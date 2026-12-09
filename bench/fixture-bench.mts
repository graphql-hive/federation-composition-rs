// Times composing one fixture from its SDL files, end to end (SDL strings in, supergraph SDL out),
// with one implementation. Run under /usr/bin/time -l for the process's peak memory.
//
//   node --expose-gc --import ./conformance/upstream/node_modules/tsx/dist/esm/index.mjs \
//     bench/fixture-bench.mts <guild-ts|guild-wasm|guild-napi|none> <dir> <runs>
//
// `none` only reads the files: the process's own baseline.
import { readdirSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";

const [implementation, dir, runsArg = "5"] = process.argv.slice(2);
const runs = Number(runsArg);
const { parse } = createRequire(new URL("../conformance/upstream/package.json", import.meta.url))("graphql");

const services = readdirSync(dir)
  .filter((f) => f.endsWith(".graphqls"))
  .sort()
  .map((f) => {
    const stem = f.slice(0, -".graphqls".length);
    const i = stem.indexOf("__");
    return { name: i >= 0 ? stem.slice(i + 2) : stem, sdl: readFileSync(`${dir}/${f}`, "utf8") };
  });

const load = {
  none: async () => null,
  "guild-ts": async () => {
    const { composeServices } = await import("../conformance/upstream/src/compose.ts");
    return () => composeServices(services.map((s) => ({ name: s.name, typeDefs: parse(s.sdl) }))).supergraphSdl;
  },
  "guild-wasm": async () => {
    const { composeServices } = createRequire(import.meta.url)("../packages/federation-composition-wasm/index.js");
    // Free the Rust side at once: the finalizer would only run once the loop yields.
    return () => {
      const result = composeServices(services);
      const sdl = result.supergraphSdl;
      result.dispose();
      return sdl;
    };
  },
  "guild-napi": async () => {
    const { composeServices } = createRequire(import.meta.url)("../packages/federation-composition-napi/index.js");
    // Free the Rust side at once: the finalizer would only run once the loop yields.
    return () => {
      const result = composeServices(services);
      const sdl = result.supergraphSdl;
      result.dispose();
      return sdl;
    };
  },
};
const run = await load[implementation]();
const times = [];
if (run) {
  for (let i = 0; i < runs; i++) {
    globalThis.gc?.();
    const t = performance.now();
    const sdl = run();
    times.push(performance.now() - t);
    if (typeof sdl !== "string" || sdl.length === 0) throw new Error(`${implementation}: no supergraph`);
  }
}
times.sort((a, b) => a - b);
console.log(JSON.stringify({ implementation, subgraphs: services.length, runs, minMs: times[0], medianMs: times[Math.floor(times.length / 2)] }));
