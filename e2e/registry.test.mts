// End-to-end test of releasing the npm packages: starts a Verdaccio registry in a Docker
// container (e2e/verdaccio/config.yaml, the image pinned by digest below), publishes the packed tarballs with .github/scripts/npm-publish.sh (the script the release
// workflow runs), publishes them again (the rerun must skip every version), then installs the
// packages from the registry into an empty project, as a user installs them, and runs their
// smoke tests.
//
// The tarballs are those in E2E_PACK_DIR (default e2e/pack, written by `pnpm --filter e2e tarballs`).
// Packages other than ours (graphql) come from registry.npmjs.org through the registry. Nothing
// is published anywhere but the container, which is removed afterwards. Needs Docker.
//
//   pnpm --filter e2e test
import assert from "node:assert/strict";
import {
  execFile,
  execFileSync,
  type ExecFileOptions,
} from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

/** verdaccio/verdaccio:7.1.3 (multi-arch), by digest: the tag cannot change what runs. */
const VERDACCIO_IMAGE =
  "verdaccio/verdaccio:7.1.3@sha256:f11a75a4fbdcde2fc515b7e8ab77ce0d18844788ee2988dd7c374322c49b3750";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..");
const packDir = path.resolve(
  process.env.E2E_PACK_DIR ?? path.join(here, "pack"),
);

const WASM = "@graphql-hive/federation-composition-wasm";
const NAPI = "@graphql-hive/federation-composition-napi";
const MAIN = "@graphql-hive/federation-composition";

/**
 * The packages in the pack directory, in publishing order, dependencies first: the main Node-API
 * package after its platform packages, and @graphql-hive/federation-composition last.
 */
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
        Number(a.name === MAIN) - Number(b.name === MAIN) ||
        Number(a.name === NAPI) - Number(b.name === NAPI) ||
        a.name.localeCompare(b.name),
    );
}

const tarballs = readTarballs();
const tmp = fs.mkdtempSync(
  path.join(os.tmpdir(), "federation-composition-e2e-"),
);
let container: string | undefined;
let env: NodeJS.ProcessEnv = process.env;

before(async () => {
  assert.ok(
    tarballs.length > 0,
    `no tarballs in ${packDir}: run \`pnpm --filter e2e tarballs\` first`,
  );

  // On a random port of 127.0.0.1 only; the configuration is mounted read-only.
  const { stdout: id } = await run("docker", [
    "run",
    "--detach",
    "--rm",
    "--publish",
    "127.0.0.1::4873",
    "--volume",
    `${path.join(here, "verdaccio/config.yaml")}:/verdaccio/conf/config.yaml:ro`,
    VERDACCIO_IMAGE,
  ]);
  container = id.trim();
  const { stdout: address } = await run("docker", [
    "port",
    container,
    "4873/tcp",
  ]);
  const port = Number(address.trim().split("\n")[0].split(":").pop());
  const registry = `http://127.0.0.1:${port}/`;
  await waitForRegistry(registry);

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

after(async () => {
  if (container) await run("docker", ["rm", "--force", container]);
  fs.rmSync(tmp, { recursive: true, force: true });
});

/** Polls Verdaccio's health endpoint until it answers (the container takes a moment to start). */
async function waitForRegistry(registry: string): Promise<void> {
  const deadline = Date.now() + 60_000;
  while (Date.now() < deadline) {
    try {
      if ((await fetch(`${registry}-/ping`)).ok) return;
    } catch {}
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  assert.fail(`Verdaccio did not start at ${registry} within 60 s`);
}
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

test("NPM_DIST_TAG overrides the dist-tag (pull request alphas)", async () => {
  // A copy of the first tarball at a new version, as the alpha job would publish it.
  const { file, name, version } = tarballs[0];
  const alpha = `${version.split("-")[0]}-alpha-e2e`;
  const dir = fs.mkdtempSync(path.join(tmp, "alpha-"));
  await run("tar", ["-xzf", file, "-C", dir]);
  const manifest = path.join(dir, "package/package.json");
  const pkg = JSON.parse(fs.readFileSync(manifest, "utf8"));
  fs.writeFileSync(
    manifest,
    JSON.stringify({ ...pkg, version: alpha }, null, 2),
  );
  const tarball = path.join(dir, "alpha.tgz");
  await run("tar", ["-czf", tarball, "-C", dir, "package"]);

  await run(path.join(repo, ".github/scripts/npm-publish.sh"), [tarball], {
    env: { ...env, NPM_DIST_TAG: "alpha" },
  });
  const tags = await npmView(name, "dist-tags");
  assert.equal(tags.alpha, alpha);
  // The other dist-tags are untouched.
  assert.equal(tags[version.includes("-") ? "next" : "latest"], version);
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
      [`${WASM}@${wasm!.version}`],
      path.join(
        repo,
        "packages/federation-composition-wasm/test/smoke.test.mts",
      ),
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
      path.join(
        repo,
        "packages/federation-composition-napi/test/smoke.test.mts",
      ),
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

const main = tarballs.find((t) => t.name === MAIN);
test(
  "installs @graphql-hive/federation-composition, which runs the addon here",
  { skip: !main && "not packed" },
  async () => {
    const project = await installAndSmokeTest(
      [`${MAIN}@${main!.version}`],
      path.join(repo, "packages/federation-composition/test/smoke.test.mts"),
    );
    // Both implementations come with it; on a platform with a binary, the addon runs.
    const { stdout } = await run(
      process.execPath,
      ["-p", `require("${MAIN}").backend`],
      { cwd: project },
    );
    assert.equal(stdout.trim(), "napi");
  },
);
