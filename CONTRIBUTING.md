# Developing IRUI

Fork the repository, make your changes on a branch, and open a pull request
against `main`. Include the behavior you changed and the checks you ran.
The [IRUI Maintainers](https://github.com/orgs/QromaDigital/teams/irui-maintainers)
review contributions and merge pull requests after the required checks pass.
See the [Code of Conduct](CODE_OF_CONDUCT.md) for community expectations.

Install Python 3.11+ and stable Rust with Clippy and rustfmt. Use the MSVC
toolchain on Windows. Install both cross-check targets for that toolchain:
`wasm32-unknown-unknown` and `thumbv7em-none-eabi`.

Run `python scripts/check.py` from the repository root. The same command
runs in CI. [Testing](TESTING.md) covers the headless harness and smoke runs.
List in-tree path dependencies in the root manifest's `workspace.members`.

The Windows workflow runs the all-feature GPU crate suite on Server 2022
with an adapter required for readback tests. Both jobs must pass. The other
workspace checks run on `windows-latest`. The local check command above
runs the GPU suite alongside the workspace tests.

For a bug report, include a small reproduction, expected and actual
behavior, and enabled Cargo features. A headless screenshot from
`app.write_ppm` helps diagnose rendering defects.

Architectural decisions are recorded in [ADRs](docs/adr). Report
vulnerabilities using [the security policy](SECURITY.md).

## Releases and crates

1. Update the workspace crate versions, their internal dependency requirements,
   `Cargo.lock`, and [the changelog](CHANGELOG.md) in a pull request.
2. After CI passes and the pull request is merged, create an annotated
   `vMAJOR.MINOR.PATCH` tag on the release commit and push that tag. The
   [Release workflow](.github/workflows/release.yml) checks the tag and builds
   the workspace packages before creating a GitHub release draft. Review the
   notes and assets, then publish the draft.
3. For the first crates.io release, a registry owner runs
   `cargo +stable publish --workspace --dry-run` and then
   `cargo +stable publish --workspace` from the clean, tagged checkout with a
   crates.io token configured locally. Register `publish.yml` from this
   repository as a [Trusted Publisher](https://crates.io/docs/trusted-publishing)
   for every crate, with the `crates-io` environment. For subsequent versions,
   run `gh workflow run publish.yml --ref vMAJOR.MINOR.PATCH` after the GitHub
   release is published. A maintainer approves the environment deployment.

The registry archives resolve dependencies from crates.io. The source
checkout applies the pins in [Native dependency pins](docs/dependency-triage.md).
