// Sets the version of @graphql-hive/federation-composition-napi and its platform packages, and pins
// the main package's optionalDependencies on them to that version (in the repository they are
// workspace:*). The publish job runs it with the release version before packing.
//
//   node packages/federation-composition-napi/set-version.mts 1.2.3
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const version = process.argv[2];
if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version ?? "")) {
  console.error(
    "usage: node packages/federation-composition-napi/set-version.mts X.Y.Z",
  );
  process.exit(1);
}

const here = path.dirname(fileURLToPath(import.meta.url));
// The platform packages are its siblings, packages/federation-composition-napi-<platform>.
const packagesDir = path.dirname(here);
const platformDirs = fs
  .readdirSync(packagesDir)
  .filter((d) => d.startsWith("federation-composition-napi-"))
  .map((d) => path.join(packagesDir, d));

interface PackageJson {
  name: string;
  version: string;
  optionalDependencies?: Record<string, string>;
}

function update(file: string, change: (pkg: PackageJson) => void): void {
  const pkg = JSON.parse(fs.readFileSync(file, "utf8"));
  change(pkg);
  fs.writeFileSync(file, JSON.stringify(pkg, null, 2) + "\n");
}

const platformNames: string[] = [];
for (const dir of platformDirs) {
  update(path.join(dir, "package.json"), (pkg) => {
    pkg.version = version;
    platformNames.push(pkg.name);
  });
}
update(path.join(here, "package.json"), (pkg) => {
  pkg.version = version;
  const optional = pkg.optionalDependencies ?? {};
  const deps = Object.keys(optional).sort();
  if (JSON.stringify(deps) !== JSON.stringify(platformNames.sort())) {
    throw new Error(
      `optionalDependencies ${deps} do not match packages/federation-composition-napi-* (${platformNames})`,
    );
  }
  for (const name of deps) optional[name] = version;
});
console.log(`napi packages set to ${version}`);
