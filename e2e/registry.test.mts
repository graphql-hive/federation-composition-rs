// End-to-end test of releasing the npm packages: starts a Verdaccio registry on localhost,
// publishes the packed tarballs with .github/scripts/npm-publish.sh (the script the release
// workflow runs), publishes them again (the rerun must skip every version), then installs the
// packages from the registry into an empty project, as a user installs them, and runs their
// smoke tests.
//
// The tarballs are those in E2E_PACK_DIR (default e2e/pack, written by `pnpm --filter e2e tarballs`).
// Packages other than ours (graphql) come from registry.npmjs.org through the registry. Nothing
// is published anywhere but the local registry, whose storage is a temporary directory.
//
//   pnpm --filter e2e test
import assert from "node:assert/strict";
import {
  execFile,
  execFileSync,
  type ExecFileOptions,
} from "node:child_process";
import fs from "node:fs";
import type { Server } from "node:http";
import type { AddressInfo } from "node:net";
import os from "node:os";
import path from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { runServer } from "verdaccio";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..");
const packDir = path.resolve(
  process.env.E2E_PACK_DIR ?? path.join(here, "pack"),
);

const WASM = "@graphql-hive/federation-composition-wasm";
const NAPI = "@graphql-hive/federation-composition-napi";

/** The packages in the pack directory, in publishing order: the main Node-API package last. */
interface Tarball {
  file: string;
  name: string;
  version: string;
}

function readTarballs(): Tarball[] {
  if (!fs.existsSync(packDir)) return [];
  return fs
    .readdirSync(packDir)
    .filter((f) => f.endsWith(".tgz"))
    .map((f) => {
      const file = path.join(packDir, f);
      const { name, version } = JSON.parse(
        execFileSync("tar", ["-xzOf", file, "package/package.json"], {
          encoding: "utf8",
        }),
      );
      return { file, name, version };
    })
    .sort(
      (a, b) =>
        Number(a.name === NAPI) - Number(b.name === NAPI) ||
        a.name.localeCompare(b.name),
    );
}

const tarballs = readTarballs();
const tmp = fs.mkdtempSync(
  path.join(os.tmpdir(), "federation-composition-e2e-"),
);
let server: Server | undefined;
let env: NodeJS.ProcessEnv;

before(async () => {
  assert.ok(
    tarballs.length > 0,
    `no tarballs in ${packDir}: run \`pnpm --filter e2e tarballs\` first`,
  );

  const app = await runServer({
    self_path: path.join(tmp, "config.yaml"),
    storage: path.join(tmp, "storage"),
    auth: { htpasswd: { file: path.join(tmp, "htpasswd"), max_users: 1 } },
    uplinks: { npmjs: { url: "https://registry.npmjs.org/" } },
    packages: {
      // Ours are never fetched from (or compared with) registry.npmjs.org.
      "@graphql-hive/federation-composition-*": {
        access: "$all",
        publish: "$authenticated",
      },
      "**": { access: "$all", proxy: "npmjs" },
    },
    log: { type: "stdout", format: "pretty", level: "warn" },
  });
  server = await new Promise<Server>((resolve) => {
    const s = app.listen(0, "127.0.0.1", () => resolve(s));
  });
  const { port } = server.address() as AddressInfo;
  const registry = `http://127.0.0.1:${port}/`;

  // Adds a user, the way `npm adduser` does, for a token.
  const response = await fetch(`${registry}-/user/org.couchdb.user:e2e`, {
    method: "PUT",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ name: "e2e", password: "e2e-password" }),
  });
  assert.equal(response.status, 201, await response.clone().text());
  const { token } = await response.json();

  // npm reads only this configuration: no user .npmrc, an empty cache.
  const npmrc = path.join(tmp, "npmrc");
  fs.writeFileSync(
    npmrc,
    `registry=${registry}\n//127.0.0.1:${port}/:_authToken=${token}\n`,
  );
  env = {
    // Not the npm configuration of whatever runs the test (pnpm sets npm_config_* for its scripts).
    ...Object.fromEntries(
      Object.entries(process.env).filter(([k]) => !/^npm_/i.test(k)),
    ),
    npm_config_userconfig: npmrc,
    npm_config_globalconfig: path.join(tmp, "npmrc-global"),
    npm_config_cache: path.join(tmp, "npm-cache"),
    npm_config_registry: registry,
    npm_config_audit: "false",
    npm_config_fund: "false",
    npm_config_update_notifier: "false",
  };
});

after(() => {
  server?.close();
  fs.rmSync(tmp, { recursive: true, force: true });
});

// Asynchronous: the registry runs in this process, so a synchronous child process (npm talking
// to the registry) would wait forever on the blocked event loop.
async function run(
  cmd: string,
  args: string[],
  options: ExecFileOptions = {},
): Promise<{ stdout: string; output: string }> {
  try {
    const { stdout, stderr } = await promisify(execFile)(cmd, args, {
      env,
      maxBuffer: 64 * 1024 * 1024,
      ...options,
      encoding: "utf8",
    });
    return { stdout, output: `${stdout}${stderr}` };
  } catch (e) {
    const error = e as { stdout?: string; stderr?: string };
    assert.fail(
      `${cmd} ${args.join(" ")} failed:\n${error.stdout}${error.stderr}`,
    );
  }
}

async function npmView(spec: string, field: string): Promise<any> {
  const { stdout } = await run("npm", ["view", spec, field, "--json"]);
  return JSON.parse(stdout);
}

const publish = () =>
  run(
    path.join(repo, ".github/scripts/npm-publish.sh"),
    tarballs.map((t) => t.file),
  );

test("publishes every package, prereleases under next", async () => {
  await publish();
  for (const { name, version } of tarballs) {
    assert.equal(await npmView(`${name}@${version}`, "version"), version);
    const tags = await npmView(name, "dist-tags");
    assert.equal(
      tags[version.includes("-") ? "next" : "latest"],
      version,
      `${name} dist-tags`,
    );
  }
});

test("a rerun skips the versions already published", async () => {
  const { output } = await publish();
  for (const { name, version } of tarballs) {
    assert.match(
      output,
      new RegExp(`${name}@${version} is already published; skipping`),
    );
  }
  assert.doesNotMatch(output, /^publishing /m);
});

/** Installs the packages into an empty project and runs a smoke test there. */
async function installAndSmokeTest(
  specs: string[],
  smokeTest: string,
): Promise<string> {
  const project = fs.mkdtempSync(path.join(tmp, "project-"));
  fs.writeFileSync(
    path.join(project, "package.json"),
    JSON.stringify({ name: "e2e-project", private: true, type: "module" }),
  );
  await run("npm", ["install", "--no-package-lock", ...specs], {
    cwd: project,
  });
  fs.copyFileSync(smokeTest, path.join(project, "smoke.test.mts"));
  await run(process.execPath, ["--test", "smoke.test.mts"], { cwd: project });
  return project;
}

const wasm = tarballs.find((t) => t.name === WASM);
test(
  "installs the WebAssembly package from the registry",
  { skip: !wasm && "not packed" },
  async () => {
    await installAndSmokeTest(
      [`${WASM}@${wasm!.version}`, "graphql@17"],
      path.join(repo, "npm/test/smoke.test.mts"),
    );
  },
);

const napi = tarballs.find((t) => t.name === NAPI);
test(
  "installs the Node-API package and only this platform's binary",
  { skip: !napi && "not packed" },
  async () => {
    const project = await installAndSmokeTest(
      [`${NAPI}@${napi!.version}`],
      path.join(repo, "napi/test/smoke.test.mts"),
    );
    const installed = fs
      .readdirSync(path.join(project, "node_modules/@graphql-hive"))
      .sort();
    const platforms = installed.filter((p) =>
      p.startsWith("federation-composition-napi-"),
    );
    assert.equal(
      platforms.length,
      1,
      `platform packages installed: ${platforms}`,
    );
  },
);
