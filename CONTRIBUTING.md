# Contributing

This repository is a Rust port of [`@theguild/federation-composition`](https://github.com/graphql-hive/federation-composition)
("upstream"). Apart from [Apollo Connectors](README.md#apollo-connectors), the port must behave
exactly like upstream at the release recorded in
[`UPSTREAM`](UPSTREAM): same supergraph SDL byte for byte, same errors, same results from every
exported function. Read [crates/PORTING.md](crates/PORTING.md) before changing anything under
`crates/`: it is the porting guide, and its rules (never edit a test to make it pass, mirror
upstream's module structure, preserve JavaScript semantics) apply to every change.

Everyone taking part is expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md). Report
security issues privately, as [SECURITY.md](SECURITY.md) describes, not in a public issue.

## Setup

You need:

- **Rust**, through [rustup](https://rustup.rs), with the `wasm32-unknown-unknown` target. The
  stable toolchain is what CI uses; the minimum supported version is below.

  ```sh
  rustup toolchain install stable --component rustfmt,clippy --target wasm32-unknown-unknown
  ```

  On macOS, Homebrew's `cargo` has no wasm32 standard library: put rustup's toolchain first on
  `PATH` (see "Toolchain" in [crates/PORTING.md](crates/PORTING.md#toolchain), which also covers
  `DYLD_FALLBACK_LIBRARY_PATH` for linking the wasm32 build).

- **wasm-bindgen-cli** at exactly the version of the `wasm-bindgen` crate in `Cargo.lock`
  (the build checks):

  ```sh
  cargo install wasm-bindgen-cli --version "=$(awk '/^name = "wasm-bindgen"$/ { getline; gsub(/"/, "", $3); print $3 }' Cargo.lock)" --locked
  ```

- Optionally **binaryen** (`wasm-opt`), for a smaller and faster WebAssembly build.
- **Node.js** at the version in [`.node-version`](.node-version), and **pnpm** at the version in
  `package.json`'s `packageManager` (`corepack enable` provides it).
- **git** and network access: the conformance check fetches upstream. During development, Cargo
  fetches `hive-connectors` from `lib/hive-connectors` in [Hive Router](https://github.com/graphql-hive/router),
  a git dependency pinned to a revision in [Cargo.toml](Cargo.toml).

Then:

```sh
pnpm install
```

## Commands

| Command                                                                                                                                                 | What it does                                                                                                                                                                                        |
| ------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `cargo build --workspace`                                                                                                                               | Builds the crates. It must have no warnings.                                                                                                                                                        |
| `cargo fmt --all --check`                                                                                                                               | Formatting (`rustfmt.toml`, width 120). rustfmt can reindent raw strings inside macro bodies: check it never changes a string literal's value.                                                      |
| `cargo clippy --workspace --all-targets -- -D warnings`                                                                                                 | Lints; must be clean.                                                                                                                                                                               |
| `pnpm conformance`                                                                                                                                      | The upstream conformance check ([conformance/README.md](conformance/README.md)). Also checks out upstream into `conformance/upstream/`, which the next commands need.                               |
| `node crates/federation-composition/tests/graphql_core/gen-corpus.mts`<br>`node crates/federation-composition/tests/graphql_core/gen-schema-corpus.mts` | Generates the `graphql_core` module's differential corpora from graphql-js and from the compositions upstream's tests perform. Run after `pnpm conformance` (or `pnpm conformance --only=capture`). |
| `cargo test --workspace`                                                                                                                                | All Rust tests: upstream's test suite ported to Rust (`crates/federation-composition/tests/suite`) and the `graphql_core` module's differential tests (which need the corpora).                     |
| `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`                                                                                            | API docs; must have no warnings.                                                                                                                                                                    |
| `cargo build --release --target wasm32-unknown-unknown --workspace`                                                                                     | The wasm32 build.                                                                                                                                                                                   |
| `pnpm wasm:build`                                                                                                                                       | Builds the WebAssembly npm package (`packages/federation-composition-wasm/pkg`).                                                                                                                    |
| `pnpm test:npm`                                                                                                                                         | The npm package's own tests (after `pnpm wasm:build`).                                                                                                                                              |
| `pnpm test:node`                                                                                                                                        | The tests of `@graphql-hive/federation-composition` (after `pnpm wasm:build`; with the addon too after `pnpm napi:build`).                                                                          |
| `cargo deny check`                                                                                                                                      | Licenses, advisories, banned crates and sources ([deny.toml](deny.toml); `cargo install cargo-deny`).                                                                                               |
| `cargo package --workspace`                                                                                                                             | Packages each crate and builds it from its packaged files.                                                                                                                                          |
| `pnpm conformance:watch --dry-run`                                                                                                                      | The upstream watcher: whether upstream has a newer release, and the porting task it would file.                                                                                                     |
| `node fuzz/seed-corpus.mts`<br>`cargo +nightly fuzz run <target> -- -dict=fuzz/graphql.dict`                                                            | Fuzzing ([fuzz/README.md](fuzz/README.md)): seeds the corpora, then runs one target (`parse`, `build_schema`, `compose`, `compose_ast`). Needs nightly and `cargo install cargo-fuzz`.              |

On a fresh clone, run them in this order: `pnpm install`, `pnpm conformance`, the two corpus
generators, then `cargo test --workspace`.

### Connector validation corpus

The [278 connector validation cases](crates/federation-composition/tests/fixtures/connectors/validation)
are checked in. You only need Rover on `PATH` to regenerate them. To add a case, put a single
`.graphql` file in that directory and run from the repository root:

```sh
node crates/federation-composition/tests/fixtures/connectors/validation/capture.mts
```

The script runs `rover supergraph compose` with federation 2.14.1 and `--elv2-license accept`.
It writes the error codes to each file's first line and moves the file under the first code or
`OK`. It records `GRAPH_QL_ERROR` as `GRAPHQL_ERROR`. The [test](crates/federation-composition/tests/suite/connectors/validation.rs)
composes all cases, including the nine where Rover reports `INTERNAL_ERROR`. It checks Hive's
expected results for those cases and for declarations that Hive Router cannot load. It expects
`INVALID_LINK_DIRECTIVE_USAGE` where Rover silently upgrades the federation version.

### Minimum supported Rust version

The workspace's `rust-version` (in [Cargo.toml](Cargo.toml)) is **1.87**. It was found by
checking every target of the workspace (`cargo check --locked --workspace --all-targets`, and
the wasm32 bindings) with each toolchain's own `cargo` and `rustc`:

- 1.84 and older fail: `hashbrown` 0.17 (through `indexmap`) is an edition 2024 crate, which
  needs Cargo 1.85.
- 1.85 and 1.86 build the libraries, but not the `graphql_core` module's differential tests, which use the
  unsigned integers' `is_multiple_of` (stable in 1.87).
- 1.87 builds everything.

The `msrv` job of [CI](.github/workflows/ci.yml) checks it on every pull request. Raising it is
fine when a change needs a newer Rust; say so in the pull request and update this section.

## Continuous integration

| Workflow                                                                                   | When                                                                | What                                                                                                                                                                                                                                                                                                                                                                                                                           |
| ------------------------------------------------------------------------------------------ | ------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| [CI](.github/workflows/ci.yml)                                                             | pull requests, pushes to `main`                                     | rustfmt; clippy (native and wasm32); `cargo test --workspace`, with the graphql-js corpora generated once from upstream, on Linux, and also on Windows for pushes to `main`; the MSRV check; docs with `-D warnings`; the wasm32 build, the npm package build, its tests, and the packed tarball installed alone; the tests of `@graphql-hive/federation-composition` on WebAssembly; cargo-deny; `cargo package --workspace`. |
| [Conformance](.github/workflows/conformance.yml)                                           | pull requests, pushes to `main`, weekly, by hand (any upstream ref) | `pnpm conformance`. Results are uploaded as the `conformance` artifact.                                                                                                                                                                                                                                                                                                                                                        |
| [Upstream watch](.github/workflows/upstream-watch.yml)                                     | weekly, by hand                                                     | `node conformance/watch.mts --issue`: when upstream has a release newer than `UPSTREAM`, runs conformance against it and opens or updates the issue "Port upstream vX.Y.Z".                                                                                                                                                                                                                                                    |
| [Fuzz](.github/workflows/fuzz.yml)                                                         | daily, by hand                                                      | A two-minute run of every cargo-fuzz target in `fuzz/` from the seed corpus ([fuzz/README.md](fuzz/README.md)).                                                                                                                                                                                                                                                                                                                |
| [Pages](.github/workflows/pages.yml)                                                       | pushes to `main` that change `research/`                            | Builds the research journal and deploys it to GitHub Pages.                                                                                                                                                                                                                                                                                                                                                                    |
| [Release](.github/workflows/release.yml), [npm publish](.github/workflows/npm-publish.yml) | pushes to `main`, GitHub releases                                   | Releasing (below). Off until `RELEASE_ENABLED` is set.                                                                                                                                                                                                                                                                                                                                                                         |

## Porting upstream changes

Upstream releases are ported one at a time, following [docs/upstream-sync.md](docs/upstream-sync.md).
The weekly watcher files each one as an issue labelled `upstream-sync` with the diff, the failing
upstream tests and the changed outputs. Deliberate divergences from upstream are the owner's
decision and go in [`conformance/known-exceptions.json`](conformance/known-exceptions.json), never
in an edit to an upstream test.

## Pull requests

- One topic per pull request; the description says what changed and why, and for a port, which
  upstream release.
- CI and the conformance check must pass. Never weaken, skip or delete a test to make it pass.
- Commit messages are plain sentences in the imperative ("Port upstream v0.28.0's
  `@cost` validation").
- A change that users will notice comes with a change file: run `knope document-change` (install
  [knope](https://knope.tech/installation/)), pick the kind of change, and write the summary and a
  description. It creates `.changeset/<summary>.md`, which becomes the entry in
  [CHANGELOG.md](CHANGELOG.md). Knope Bot fails the check of a pull request without one unless it
  has the label `chore` or `internal`.

## Releasing

Nothing is released automatically until the owner turns it on. Versions, changelogs and GitHub
releases are made by [knope](https://knope.tech) and its GitHub App, Knope Bot
([knope.toml](knope.toml)), the same setup as graphql-hive/router; the crates are published by
[release.yml](.github/workflows/release.yml) and the npm packages by
[npm-publish.yml](.github/workflows/npm-publish.yml).

Every crate and npm package has one version, released together: knope has a single package
(knope.toml), with one changelog ([CHANGELOG.md](CHANGELOG.md)) and one tag, `vX.Y.Z`. The version
is `version` in `[workspace.package]` of the root [Cargo.toml](Cargo.toml), which the crates inherit
(`version.workspace = true`); knope bumps it, the workspace dependency on `hive-federation-composition`,
`Cargo.lock` and every `packages/*/package.json` together. CI
([`.github/scripts/check-versions.sh`](.github/scripts/check-versions.sh)) fails if any of them
differs, or if a `packages/*/package.json` is missing from the `versioned_files` of knope.toml, so
a new crate must use `version.workspace = true` and a new npm package must be added there.

| Package                                                                         | Where                             |
| ------------------------------------------------------------------------------- | --------------------------------- |
| `hive-federation-composition`                                                   | crates.io                         |
| `hive-federation-composition-wasm`, `hive-federation-composition-napi` (crates) | not published (`publish = false`) |
| `@graphql-hive/federation-composition-wasm` (npm)                               | npm, with provenance              |
| `@graphql-hive/federation-composition-napi` and its platform packages (npm)     | npm, with provenance              |
| `@graphql-hive/federation-composition` (npm)                                    | npm, with provenance              |

The Node-API
addon is published for `linux-x64-gnu`, `linux-arm64-gnu` (built on Ubuntu 24.04, so glibc 2.39 or
later) and `darwin-arm64`, each in its own package (`packages/federation-composition-napi-<platform>`), which the main
package lists as optional dependencies so that npm installs only the matching one.

**Before releasing**, make sure the pinned `hive-connectors` revision is a commit merged into
Hive Router's `main`. The crate is not on crates.io yet. Once the Hive Router team publishes it,
switch the root [Cargo.toml](Cargo.toml) to that crates.io release, update `Cargo.lock` and
remove the `graphql-hive/router` entry from `allow-git` in [deny.toml](deny.toml). The npm
release workflow rejects git dependencies in workspace manifests. Pull request alphas can use them.

How a release goes:

1. Pull requests add change files to `.changeset/` (Pull requests, above).
2. On every push to `main` with change files, Knope Bot opens or updates the release pull request
   ("chore(release): …"): it bumps the shared version (from the most significant change:
   `major`, `minor` or `patch`), updates `CHANGELOG.md` from the change files and deletes them.
3. Merging that pull request makes Knope Bot create the GitHub release, tagged `vX.Y.Z`. On the
   same push, release.yml publishes every crate of the workspace whose version is not on crates.io
   yet, so `hive-federation-composition` goes out.
4. The release `vX.Y.Z` runs npm-publish.yml: it checks the tag against the version in
   `Cargo.toml`, sets the package versions (and pins the `workspace:*` dependencies between them), builds the WebAssembly package, runs its
   tests and the packed-tarball smoke test, and publishes it with `npm publish --provenance`
   (prerelease versions under the `next` dist-tag). The same run builds the Node-API addon on a
   runner of each platform ([napi-build.yml](.github/workflows/napi-build.yml)), smoke-tests the
   packed tarballs there, and publishes the platform packages, then
   `@graphql-hive/federation-composition-napi`, and last `@graphql-hive/federation-composition`
   (which depends on both), at the same version. It can also be run by hand for an
   existing tag; versions already on npm are skipped.

Pull requests get alpha releases from the same workflow: every push to a pull request from a
branch of this repository publishes all six npm packages as
`<next patch>-alpha-<UTC timestamp>-<commit>` (for example
`0.1.2-alpha-20261203130207-33581bd…`) under the `alpha` dist-tag, and a comment on the pull
request lists them (updated on each push). Pull requests from forks get no alphas: GitHub gives
them no OIDC token. Alphas never touch `latest` or `next`, and nothing is tagged in git or
released to crates.io.

The publishing itself is [`.github/scripts/npm-publish.sh`](.github/scripts/npm-publish.sh), and CI
runs it on every pull request against a local [Verdaccio](https://verdaccio.org) registry
([`e2e/`](e2e), the job `e2e-registry` of ci.yml): it publishes the packed packages, checks that a
rerun skips them, and installs them from the registry. Verdaccio runs in a Docker container (the
official `verdaccio/verdaccio` image, pinned by digest in `e2e/registry.test.mts`, with
`e2e/verdaccio/config.yaml`), so it is not a dependency of the workspace; the test starts and
removes the container. To run it locally, with Docker running:

```sh
pnpm wasm:build && pnpm napi:build   # either or both
pnpm --filter e2e tarballs           # packs what is built into e2e/pack, at 0.0.0-e2e
pnpm --filter e2e test
```

Publishing uses trusted publishing on both registries
([crates.io](https://crates.io/docs/trusted-publishing),
[npm](https://docs.npmjs.com/trusted-publishers)): the workflows authenticate with GitHub's OIDC
token, and no registry token is stored in the repository. Both registries can add a trusted
publisher only to a package that already exists, so the first version of each package is
published once by hand.

These steps were done for the 0.1.0 releases on 2026-10-20 under the original
`@lemonberrylabs` scope; for the `@graphql-hive` packages they are needed again for each of the five
npm packages (`@graphql-hive/federation-composition-wasm`, `@graphql-hive/federation-composition-napi` and
`@graphql-hive/federation-composition-napi-{linux-x64-gnu,linux-arm64-gnu,darwin-arm64}`). To turn
releases on, the owner:

1.  Publishes the first versions by hand, from a clean checkout of `main`:
    - the crate: `cargo publish -p hive-federation-composition`;
    - a placeholder `0.0.0` of each npm package, so that every real version is built and
      published by CI with provenance. From an empty directory, with a `package.json` that has the
      package's name, version `0.0.0`, its license and repository, and a README saying it is a
      placeholder: `npm publish --access public`, then
      `npm deprecate <package>@0.0.0 "Placeholder; use a later version."`.
2.  Adds the trusted publishers:
    - on crates.io, for each crate (Settings → Trusted Publishing): repository owner
      `graphql-hive`, repository `federation-composition-rs`, workflow `release.yml`, no
      environment;
    - on npm (npm 11.15 or later, two-factor authentication on the account), or with the same
      values under the package's Settings → Trusted publishing:

      ```sh
      for p in wasm napi napi-linux-x64-gnu napi-linux-arm64-gnu napi-darwin-arm64; do
        npm trust github "@graphql-hive/federation-composition-$p" --file npm-publish.yml \
          --repository graphql-hive/federation-composition-rs --env npm --allow-publish
      done
      ```

      npm expires a trusted publisher that has not published within two days, so do this step
      shortly before the first release.

3.  Installs [Knope Bot](https://github.com/apps/knope-bot) on the repository.
4.  Sets, in the repository's settings:

| Setting                        | Kind             | For                                                                                                                                                                                                                                                                         |
| ------------------------------ | ---------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `RELEASE_ENABLED` = `true`     | Actions variable | Both release workflows run only when it is set.                                                                                                                                                                                                                             |
| `npm`                          | Environment      | npm-publish.yml's publish job runs in it, for releases and pull request alphas; the npm trusted publisher names it. Its deployment branches must allow pull request branches, or the alphas fail. Required reviewers on it would gate every alpha as well as every release. |
| Pages source: "GitHub Actions" | Pages            | pages.yml.                                                                                                                                                                                                                                                                  |

5. Optionally, once trusted publishing has worked, turns off token publishing: on npm, the
   package's Settings → Publishing access → "Require two-factor authentication and disallow
   tokens".

npm-publish.yml does nothing for a version that is already on npm, so it can be rerun safely.
