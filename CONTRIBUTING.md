# Contributing

Bug reports, new language bindings and fixes are welcome. Before you start on a large change, please
[open an issue](https://github.com/lofnyy/swarmpatch/issues) so that two people don't end up doing the same work.

## Reporting a bug

Include your operating system, your program's language, the SwarmPatch version and the text returned by `status`. If you have found a
security vulnerability, open an issue without any details; we will discuss it in a private security advisory.

## Building and testing

You need [Rust](https://rustup.rs). On Windows, run the scripts in Git Bash.

| Command | What it does |
|---|---|
| `cargo test --workspace` | Runs the unit, end-to-end and simulated network tests, and restarts a real program as its new version |
| `bash tools/build.sh dist` | Builds the library and `swarmpatch-cli` for distribution into the `dist` folder |
| `bash e2e/programs.sh dist` | Updates real Python, PyInstaller, Node.js, C and C# programs; skips the languages that aren't installed |
| Actions → *internet* | Tests a server and five users on separate machines over the real internet |

Every push is tested on Windows, Linux and Intel Macs. Every release is also tested on Macs with Apple silicon.

## Conventions

- Everything is in English: code, comments, messages, documentation and commit messages.
- Add a new function to `crates/swarmpatch/src/capi.rs` and `bindings/c/swarmpatch.h` first, then to the other languages.
- Every change to the installer (`apply.rs`) must pass the test that interrupts an installation at every step.

## Releasing a new version

1. Change the version in `Cargo.toml` and `bindings/unity/package.json`, then run `cargo check` to update `Cargo.lock`.
2. Add a section for the version to `CHANGELOG.md`. Keep each item on a single line, because the release page shows line breaks as they
   are.
3. Push the commit and run `gh workflow run test.yml`. Started this way, the tests also run on Macs with Apple silicon.
4. When everything has passed, run `bash tools/release.sh`. It downloads the files that GitHub Actions built and tested, and publishes
   them on the Releases page.

If a job fails with "not acquired by Runner", GitHub had no free machine; choose *Re-run failed jobs* on the Actions page.
