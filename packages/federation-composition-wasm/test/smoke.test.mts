// Runs by package name (through "exports"), so it also checks a packed, installed tarball
// (e2e/registry.test.mts).
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";
import { Worker } from "node:worker_threads";
import {
  composeServices,
  composeServicesWithContracts,
  memoryUsage,
  setMemoryLimit,
} from "@graphql-hive/federation-composition-wasm";

const users = {
  name: "users",
  url: "http://users",
  sdl: `
    extend schema @link(url: "https://specs.apollo.dev/federation/v2.3", import: ["@key"])
    type User @key(fields: "id") { id: ID! name: String! }
    type Query { users: [User] }
  `,
};
const reviews = {
  name: "reviews",
  sdl: `
    extend schema @link(url: "https://specs.apollo.dev/federation/v2.3", import: ["@key"])
    type User @key(fields: "id") { id: ID! reviews: [String] }
  `,
};

test("composes a supergraph", () => {
  const result = composeServices([users, reviews]);
  assert.equal(result.errors ?? undefined, undefined);
  assert.ok(result.supergraphSdl);
  assert.match(
    result.supergraphSdl,
    /join__graph\(name: "users", url: "http:\/\/users"\)/,
  );
  assert.match(result.supergraphSdl, /reviews: \[String\]/);
});

test("returns composition errors with their codes", () => {
  const result = composeServices([
    users,
    { name: "other", sdl: "type Query { users: Int }" },
  ]);
  assert.equal(result.supergraphSdl ?? undefined, undefined);
  assert.ok(result.errors && result.errors.length > 0);
  for (const e of result.errors) {
    assert.equal(typeof e.message, "string");
    assert.equal(typeof e.code, "string");
  }
});

test("throws for SDL that does not parse", () => {
  assert.throws(() =>
    composeServices([{ name: "broken", sdl: "type Query {" }]),
  );
});

const products = {
  name: "products",
  url: "http://products",
  sdl: `
    extend schema @link(url: "https://specs.apollo.dev/federation/v2.3", import: ["@key", "@tag"])
    type Query { products: [Product] stats: Stats @tag(name: "internal") }
    type Product @key(fields: "id") { id: ID! name: String! }
    type Stats { count: Int }
  `,
};
const withoutInternal = { filter: { include: [], exclude: ["internal"] } };

/** The lines of a supergraph SDL that mention `stats` or `Stats`. */
function statsLines(sdl: string | null | undefined): string[] {
  assert.ok(sdl);
  return sdl.split("\n").filter((line) => /stats/i.test(line));
}

test("composes the supergraph and its contracts in one go", () => {
  const result = composeServicesWithContracts(
    [products],
    [withoutInternal, { ...withoutInternal, removeUnreachableTypes: false }],
  );
  // The supergraph is the one composeServices composes.
  assert.equal(
    result.supergraph.supergraphSdl,
    composeServices([products]).supergraphSdl,
  );
  assert.equal(result.contracts.length, 2);
  const [hidden, kept] = result.contracts.map((c) =>
    statsLines(c.supergraphSdl),
  );
  // The excluded field is inaccessible, and so is the type only it reaches...
  assert.match(hidden[0], /stats: Stats @inaccessible/);
  assert.match(hidden[1], /type Stats .*@inaccessible/);
  // ...unless removeUnreachableTypes is false.
  assert.match(kept[0], /stats: Stats @inaccessible/);
  assert.doesNotMatch(kept[1], /@inaccessible/);
});

test("publicSdl is the public schema, computed when read", () => {
  const result = composeServices([
    {
      name: "a",
      sdl: `
        extend schema @link(url: "https://specs.apollo.dev/federation/v2.3", import: ["@inaccessible"])
        type Query { visible: Int hidden: Int @inaccessible }
      `,
    },
  ]);
  assert.ok(result.publicSdl);
  assert.equal(result.publicSdl, "type Query {\n  visible: Int\n}");
  // Read again: the same string, kept after the first read.
  assert.equal(result.publicSdl, result.publicSdl);
  // A failure has no public schema.
  const failure = composeServices([
    { name: "a", sdl: "type Query { a: Int }" },
    { name: "b", sdl: "type Query { a: String }" },
  ]);
  assert.equal(failure.publicSdl, undefined);
});

test("each contract has its own public schema", () => {
  const { supergraph, contracts } = composeServicesWithContracts(
    [products],
    [withoutInternal],
  );
  assert.match(supergraph.publicSdl ?? "", /stats: Stats/);
  assert.doesNotMatch(contracts[0].publicSdl ?? "", /stats|Stats/);
  assert.match(contracts[0].publicSdl ?? "", /products: \[Product\]/);
});

test("tags are the supergraph's @tag names, sorted and distinct", () => {
  const tagged = {
    name: "tagged",
    sdl: `
      extend schema @link(url: "https://specs.apollo.dev/federation/v2.3", import: ["@tag"])
      type Query { a: Int @tag(name: "public") b: B @tag(name: "beta") }
      type B @tag(name: "public") { c(arg: Int @tag(name: "arg")): Int }
    `,
  };
  const result = composeServices([products, tagged]);
  assert.deepEqual(result.tags, ["arg", "beta", "internal", "public"]);
  // Read again: the same array, kept after the first read.
  assert.equal(result.tags, result.tags);
  assert.deepEqual(composeServices([users]).tags, []);
  const failure = composeServices([
    users,
    { name: "other", sdl: "type Query { users: Int }" },
  ]);
  assert.equal(failure.tags, undefined);
  // A contract's supergraph has no @tag left: the filter replaced them.
  const { supergraph, contracts } = composeServicesWithContracts(
    [products],
    [withoutInternal],
  );
  assert.deepEqual(supergraph.tags, ["internal"]);
  assert.deepEqual(contracts[0].tags, []);
});

test("returns the errors of a failing composition for every contract", () => {
  const result = composeServicesWithContracts(
    [products, { name: "other", sdl: "type Query { products: Int }" }],
    [withoutInternal],
  );
  assert.ok(result.supergraph.errors && result.supergraph.errors.length > 0);
  assert.ok(
    result.contracts[0].errors && result.contracts[0].errors.length > 0,
  );
});

test("loads with require()", () => {
  const require = createRequire(import.meta.url);
  const napi = require("@graphql-hive/federation-composition-wasm");
  assert.equal(typeof napi.composeServices, "function");
  assert.equal(typeof napi.composeServicesWithContracts, "function");
});

test("dispose frees a result, keeping the SDLs read before", () => {
  const result = composeServices([users, reviews]);
  const supergraphSdl = result.supergraphSdl;
  result.dispose();
  result.dispose(); // idempotent
  assert.equal(result.supergraphSdl, supergraphSdl);
  assert.throws(() => result.publicSdl, /disposed/);
  // Not enumerable: spreading a result is unchanged.
  assert.deepEqual(Object.keys(result), ["supergraphSdl", "publicSdl", "tags"]);
});

test("dispose of a failure does nothing", () => {
  const failure = composeServices([
    users,
    { name: "other", sdl: "type Query { users: Int }" },
  ]);
  failure.dispose();
  assert.ok(failure.errors && failure.errors.length > 0);
});

test("dispose of composeServicesWithContracts disposes every result", () => {
  const result = composeServicesWithContracts([products], [withoutInternal]);
  result.dispose();
  assert.throws(() => result.supergraph.supergraphSdl, /disposed/);
  assert.throws(() => result.contracts[0].publicSdl, /disposed/);
});

test("results are disposable with using", () => {
  assert.equal(typeof Symbol.dispose, "symbol");
  const result = composeServices([users, reviews]);
  assert.equal(typeof result[Symbol.dispose], "function");
  result[Symbol.dispose]();
  assert.throws(() => result.supergraphSdl, /disposed/);
});

/** A subgraph with `types` types of 20 fields each: enough to grow the memory by megabytes. */
function largeSubgraph(types: number) {
  const fields = Array.from({ length: 20 }, (_, i) => `field${i}: String`).join(
    " ",
  );
  const sdl = Array.from(
    { length: types },
    (_, i) => `type T${i} { ${fields} }`,
  );
  sdl.push(
    `type Query { ${Array.from({ length: types }, (_, i) => `t${i}: T${i}`).join(" ")} }`,
  );
  return { name: "large", url: "http://large", sdl: sdl.join("\n") };
}

test("a composition beyond the memory limit throws ERR_WASM_MEMORY_LIMIT", () => {
  const large = largeSubgraph(5_000);
  try {
    setMemoryLimit(memoryUsage());
    for (let attempt = 0; attempt < 2; attempt++) {
      // The second attempt runs on a fresh instance, which keeps the limit.
      assert.throws(
        () => composeServices([large]),
        (error: Error & { code?: string }) =>
          error.code === "ERR_WASM_MEMORY_LIMIT",
      );
    }
  } finally {
    setMemoryLimit(null);
  }
  const result = composeServices([large]);
  assert.equal(result.errors ?? undefined, undefined);
  result.dispose();
  assert.ok(memoryUsage() > 0);
});

test("a trapped instance is not kept alive by the module graph", () => {
  // Loading a fresh instance after a trap must not keep the trapped one, with its memory, alive.
  const require = createRequire(import.meta.url);
  const entry =
    require.cache[require.resolve("@graphql-hive/federation-composition-wasm")];
  assert.ok(entry);
  const glueModules = () =>
    entry.children.filter((child) =>
      child.id.endsWith("hive_federation_composition_wasm.js"),
    ).length;
  // Larger than what the other tests compose, as the instance keeps the memory they grew.
  const large = largeSubgraph(20_000);
  try {
    for (let i = 0; i < 3; i++) {
      // No room to grow: the large composition traps.
      setMemoryLimit(memoryUsage());
      assert.throws(
        () => composeServices([large]),
        (error: Error & { code?: string }) =>
          error.code === "ERR_WASM_MEMORY_LIMIT",
      );
      setMemoryLimit(null);
      // Loads the fresh instance, small enough for the next trap.
      composeServices([largeSubgraph(1)]).dispose();
    }
  } finally {
    setMemoryLimit(null);
  }
  assert.equal(glueModules(), 1);
});

test("the memory limit of one worker does not affect another", async () => {
  // Each worker has its own instance, and so its own memory and limit.
  const script = `
    const { parentPort, workerData } = require("node:worker_threads");
    const wasm = require("@graphql-hive/federation-composition-wasm");
    if (workerData.limited) wasm.setMemoryLimit(wasm.memoryUsage());
    try {
      wasm.composeServices([workerData.subgraph]).dispose();
      parentPort.postMessage("composed");
    } catch (error) {
      parentPort.postMessage(error.code);
    }
  `;
  const subgraph = largeSubgraph(5_000);
  const run = (limited: boolean) =>
    new Promise((resolve, reject) => {
      const worker = new Worker(script, {
        eval: true,
        workerData: { limited, subgraph },
      });
      worker.once("message", resolve);
      worker.once("error", reject);
    });
  assert.deepEqual(await Promise.all([run(true), run(false)]), [
    "ERR_WASM_MEMORY_LIMIT",
    "composed",
  ]);
});
