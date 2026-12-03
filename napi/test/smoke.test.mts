// Runs by package name (through "exports"), so it also checks a packed, installed tarball
// (.github/scripts/napi-smoke.sh).
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import test from "node:test";
import { composeServices } from "@graphql-hive/federation-composition-napi";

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

test("loads with require()", () => {
  const require = createRequire(import.meta.url);
  assert.equal(
    typeof require("@graphql-hive/federation-composition-napi").composeServices,
    "function",
  );
});
