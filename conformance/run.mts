// The upstream conformance check (`pnpm conformance [ref]`): checks out upstream at the ref in
// UPSTREAM (or the given tag or commit) and runs
//   capture upstream's test suite on its own TypeScript, recording every composition it performs
//           and its output, plus the benchmark fixtures, into conformance/out/corpus.jsonl;
//   native  crates/federation-composition/tests/corpus.rs, which requires native Rust output to
//           be identical to the recorded TypeScript output.
// The native check honors known-exceptions.json. Exits non-zero if any step fails.
//
// Options: --only=capture,native (default: all), --skip-install (use upstream's node_modules as
// installed).
import fs from "node:fs";
import path from "node:path";
import { parseArgs } from "node:util";
import { rustEnv } from "../packages/federation-composition-wasm/rust-env.mts";
import {
  checkoutUpstream,
  corpusFile,
  exceptionsFile,
  here,
  installUpstream,
  outDir,
  readExceptions,
  readUpstreamRef,
  repo,
  run,
  upstreamBin,
  upstreamDir,
} from "./lib.mts";

const STEPS = ["capture", "native"];
const { values: options, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    only: { type: "string" },
    "skip-install": { type: "boolean", default: false },
  },
});
const steps = options.only ? options.only.split(",") : STEPS;
for (const step of steps) {
  if (!STEPS.includes(step)) {
    throw new Error(
      `Unknown step "${step}"; the steps are ${STEPS.join(", ")}`,
    );
  }
}
const ref = positionals[0] ?? readUpstreamRef();
// Validates known-exceptions.json before the steps run.
readExceptions();
fs.mkdirSync(outDir, { recursive: true });

const summary = { ref, commit: null, steps: {} };
const commit = checkoutUpstream(ref);
summary.commit = commit;
console.log(
  `upstream ${ref} (${commit}) in ${path.relative(repo, upstreamDir)}`,
);
if (!options["skip-install"]) {
  installUpstream();
}

if (steps.includes("capture")) {
  summary.steps.capture = captureStep();
}
if (steps.includes("native")) {
  summary.steps.native = nativeStep();
}

fs.writeFileSync(
  path.join(outDir, "summary.json"),
  JSON.stringify(summary, null, 2) + "\n",
);
console.log(`\nConformance with upstream ${ref} (${commit.slice(0, 12)}):`);
for (const [step, result] of Object.entries(summary.steps)) {
  console.log(
    `  ${result.ok ? "ok  " : "FAIL"} ${step}: ${result.description}`,
  );
}
process.exit(Object.values(summary.steps).every((s) => s.ok) ? 0 : 1);

/** Upstream's test suite on its TypeScript, recording the corpus. */
function captureStep() {
  const raw = path.join(outDir, "raw.jsonl");
  fs.rmSync(raw, { force: true });
  const status = run(
    upstreamBin("vitest"),
    ["run", "--config", path.join(here, "vitest.capture.config.mts")],
    { cwd: upstreamDir, env: { ...process.env, CAPTURE_FILE: raw } },
  );
  if (status !== 0) {
    return {
      ok: false,
      description: "upstream's test suite failed on its own TypeScript",
    };
  }
  const built = run(
    upstreamBin("tsx"),
    [path.join(here, "build-corpus.ts"), raw, corpusFile],
    { cwd: repo },
  );
  if (built !== 0) {
    return { ok: false, description: "building the corpus failed" };
  }
  const cases = fs.readFileSync(corpusFile, "utf8").split("\n").filter(Boolean);
  return {
    ok: true,
    description: `${cases.length} compositions -> ${path.relative(repo, corpusFile)}`,
  };
}

/** Native Rust against the recorded TypeScript outputs. */
function nativeStep() {
  const summaryFile = path.join(repo, "target/corpus-summary.json");
  fs.rmSync(summaryFile, { force: true });
  run(
    "cargo",
    [
      "test",
      "-p",
      "hive-federation-composition",
      "--release",
      "--test",
      "corpus",
      "--",
      "--ignored",
    ],
    {
      cwd: repo,
      env: {
        ...rustEnv(),
        CONFORMANCE_CORPUS: corpusFile,
        CONFORMANCE_EXCEPTIONS: exceptionsFile,
      },
    },
  );
  if (!fs.existsSync(summaryFile)) {
    return { ok: false, description: "the corpus test did not run" };
  }
  const result = JSON.parse(fs.readFileSync(summaryFile, "utf8"));
  const ok =
    result.matched + result.excepted === result.total &&
    result.stale.length === 0 &&
    result.unknown.length === 0;
  return {
    ok,
    description:
      `${result.matched}/${result.total} identical` +
      (result.excepted ? `, ${result.excepted} known exceptions` : "") +
      (result.panicked ? `, ${result.panicked} panicked` : "") +
      (result.stale.length ? `, ${result.stale.length} stale exceptions` : "") +
      (result.unknown.length
        ? `, ${result.unknown.length} exceptions not in the corpus`
        : "") +
      (result.matched + result.excepted < result.total
        ? ` (mismatches in target/corpus-mismatches.jsonl)`
        : ""),
    ...result,
  };
}
