// Loads the addon for this platform: a local build (build.mts) if there is one, else the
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

const addon = load();

// The addon returns each SDL as UTF-8 bytes: TextDecoder makes a large string an external one,
// off V8's heap, where `napi_create_string_utf8` would put it on the heap.
const decoder = new TextDecoder("utf-8", { ignoreBOM: true });

/**
 * Upstream's shape of a result: `{ supergraphSdl, publicSdl }` or `{ errors }`, plus `tags` for
 * a supergraph (not for a contract, whose tag filter replaced every `@tag`). As upstream's
 * `CompositionSuccess`, each SDL (and `tags`) is read from Rust when first read here
 * (`publicSdl` is computed then, and can throw) and kept. `dispose()` frees the Rust side; what
 * was read before stays readable.
 */
function toResult({ success, errors }, withTags) {
  if (errors) return withDispose({ errors }, () => {});
  let supergraphSdl;
  let publicSdl;
  let tags;
  const result = {
    get supergraphSdl() {
      if (supergraphSdl == null) supergraphSdl = decoder.decode(success.supergraphSdl());
      return supergraphSdl;
    },
    get publicSdl() {
      if (publicSdl == null) publicSdl = decoder.decode(success.publicSdl());
      return publicSdl;
    },
  };
  if (withTags) {
    Object.defineProperty(result, "tags", {
      enumerable: true,
      get() {
        if (tags == null) tags = success.tags();
        return tags;
      },
    });
  }
  return withDispose(result, () => success.dispose());
}

/**
 * Adds `dispose()`, and `[Symbol.dispose]` for `using` where the runtime has it. Non-enumerable,
 * so spreading or serializing a result is unchanged.
 */
function withDispose(target, dispose) {
  Object.defineProperty(target, "dispose", { value: dispose });
  if (typeof Symbol.dispose === "symbol") {
    Object.defineProperty(target, Symbol.dispose, { value: dispose });
  }
  return target;
}

function composeServices(services, internal) {
  return toResult(addon.composeServices(services, internal), true);
}

function composeServicesWithContracts(services, contracts) {
  const { supergraph, contracts: results } = addon.composeServicesWithContracts(
    services,
    contracts,
  );
  const result = {
    supergraph: toResult(supergraph, true),
    contracts: results.map((contract) => toResult(contract, false)),
  };
  return withDispose(result, () => {
    result.supergraph.dispose();
    for (const contract of result.contracts) contract.dispose();
  });
}

module.exports = { composeServices, composeServicesWithContracts };
