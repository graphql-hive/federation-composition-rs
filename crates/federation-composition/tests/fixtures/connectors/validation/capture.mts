// regenerate from the repo root with rover installed:
// node crates/federation-composition/tests/fixtures/connectors/validation/capture.mts
// add a case as a single .graphql file here. rover determines its directory and first line.
import { spawnSync } from "node:child_process";
import {
  existsSync,
  globSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";

const root = import.meta.dirname;
const tmp = mkdtempSync(join(tmpdir(), "connector-validation-"));
try {
  const config = join(tmp, "supergraph.yaml");
  writeFileSync(
    config,
    `federation_version: =2.14.1
subgraphs:
  s:
    routing_url: http://s
    schema:
      file: subgraph.graphql
`,
  );
  for (const file of globSync("**/*.graphql", { cwd: root }).sort()) {
    const path = join(root, file);
    const sdl = readFileSync(path, "utf8").replace(
      /^# rover 2\.14\.1: .*\n/,
      "",
    );
    writeFileSync(join(tmp, "subgraph.graphql"), sdl);
    const result = spawnSync(
      "rover",
      [
        "supergraph",
        "compose",
        "--config",
        config,
        "--elv2-license",
        "accept",
        "--format",
        "json",
      ],
      { encoding: "utf8" },
    );
    if (result.error) throw result.error;
    const { data, error } = JSON.parse(result.stdout);
    const codes: string[] = data.success
      ? []
      : error.details.build_errors.map(({ code }: { code: string }) =>
          code === "GRAPH_QL_ERROR" ? "GRAPHQL_ERROR" : code,
        );
    if (!data.success && (!codes.length || codes.some((code) => !code)))
      throw new Error(`${file}: ${result.stdout}`);
    const dir = join(root, codes[0] ?? "OK");
    mkdirSync(dir, { recursive: true });
    const target = join(dir, basename(path));
    if (path !== target) {
      if (existsSync(target)) throw new Error(`Duplicate case: ${file}`);
      renameSync(path, target);
    }
    writeFileSync(target, `# rover 2.14.1: ${JSON.stringify(codes)}\n${sdl}`);
  }
} finally {
  rmSync(tmp, { recursive: true, force: true });
}
