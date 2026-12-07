// Sets the version of @graphql-hive/federation-composition and pins its dependencies on the
// Node-API and WebAssembly packages to that version (in the repository they are workspace:*). The
// publish job runs it with the release version before packing.
//
//   node packages/federation-composition/set-version.mts 1.2.3
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const version = process.argv[2];
if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version ?? "")) {
  console.error(
    "usage: node packages/federation-composition/set-version.mts X.Y.Z",
  );
  process.exit(1);
}

const file = path.join(
  path.dirname(fileURLToPath(import.meta.url)),
  "package.json",
);
const pkg = JSON.parse(fs.readFileSync(file, "utf8"));
pkg.version = version;
for (const name of Object.keys(pkg.dependencies)) {
  pkg.dependencies[name] = version;
}
fs.writeFileSync(file, JSON.stringify(pkg, null, 2) + "\n");
console.log(`${pkg.name} set to ${version}`);
