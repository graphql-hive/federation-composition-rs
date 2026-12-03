// Loads the addon for this platform: a local build (napi/build.mts) if there is one, else the
// platform package (an optionalDependency, installed only on its os/cpu/libc).
"use strict";

const { existsSync } = require("node:fs");
const path = require("node:path");

function platform() {
  const { platform, arch } = process;
  if (platform === "darwin" && arch === "arm64") return "darwin-arm64";
  if (platform === "linux" && (arch === "x64" || arch === "arm64")) {
    // musl (Alpine) has no build: the glibc binary does not load there.
    const glibc = process.report?.getReport().header.glibcVersionRuntime;
    if (glibc) return `linux-${arch}-gnu`;
  }
  return undefined;
}

function load() {
  const name = platform();
  if (name === undefined) {
    throw new Error(
      `@graphql-hive/federation-composition-napi has no binary for ${process.platform}-${process.arch}` +
        (process.platform === "linux" ? " (musl)" : "") +
        "; supported: linux-x64-gnu, linux-arm64-gnu, darwin-arm64. " +
        "@graphql-hive/federation-composition-wasm runs everywhere.",
    );
  }
  const local = path.join(__dirname, `federation-composition.${name}.node`);
  if (existsSync(local)) return require(local);
  try {
    return require(`@graphql-hive/federation-composition-napi-${name}`);
  } catch (error) {
    throw new Error(
      `@graphql-hive/federation-composition-napi: could not load @graphql-hive/federation-composition-napi-${name}. ` +
        "It is an optional dependency: check that it was installed (not skipped with --no-optional " +
        "or a lockfile made on another platform).",
      { cause: error },
    );
  }
}

const { composeServices, composeServicesWithContracts } = load();
module.exports = { composeServices, composeServicesWithContracts };
