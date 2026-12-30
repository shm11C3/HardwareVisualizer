# Mutation Testing

[cargo-mutants](https://mutants.rs) changes one piece of code at a time (a
return value, an operator, a match arm) and runs the tests. A mutant the tests
still pass with is **missed**: no test checks that behavior. Use it to find
untested Core and GPUI logic in the lines a change touches, not as a coverage
score.

## Scope

- Crates: `hardviz-core`, `hardviz-persistence`, `hardviz-component-setup` and
  `hardviz-product-analytics`, the Core crates of [ADR 0033](../adr/0033-split-core-into-base-and-feature-crates.md), and
  `hardviz-gpui`. The App crate adds the Tauri build to every mutant.
- Lines: the diff of a branch (`--in-diff`). On 2026-12-01 the whole Core
  crate had 8,610 mutants, App 1,834, so a full run is not practical.
- Tests: library unit tests through nextest, set in
  [`.cargo/mutants.toml`](../../.cargo/mutants.toml). The DuckDB integration
  binaries under `hardviz/core/persistence/tests/` do not run for each
  mutant. `hardviz-gpui` has no library, so it uses its own configuration,
  [`.cargo/mutants-gpui.toml`](../../.cargo/mutants-gpui.toml), which runs the
  tests of the binary and leaves out the generated data of `--demo`.
- Host: cargo-mutants does not evaluate `cfg`. A mutant in code the host does
  not compile builds and passes, so it is reported as missed. Exclude the
  other platforms' `linux`, `macos`, or `windows` directories, and on Linux
  and macOS also the Windows-only `windows.rs` files, as below.

Cost measured on 2026-12-01 on Windows with 16 cores: about 15 s of rebuild
and 10 s of tests per mutant, after a baseline build of the whole crate.
Recent sensor PRs produced 60 to 270 Core mutants, so one PR takes about half
an hour to two hours.

`hardviz-gpui` had about 2,250 mutants on 2026-12-30. On Linux with 4 cores each
took about 5 s of rebuild and up to 20 s of tests.

## Run Locally

Install once. The configuration runs tests through
[cargo-nextest](https://nexte.st), which the [contributing guide](../../CONTRIBUTING.md#setup)
also requires:

```bash
cargo install --locked cargo-nextest cargo-mutants
```

From a clean checkout of the branch, on Windows. Replace `main` with the
pull request's base branch when it is a stacked branch:

```bash
mkdir -p target
git diff origin/main...HEAD > target/mutants.diff
cargo mutants -p hardviz-core -p hardviz-persistence -p hardviz-component-setup -p hardviz-product-analytics --in-diff target/mutants.diff --in-place --exclude linux --exclude macos
```

On Linux use `--exclude windows --exclude windows.rs --exclude macos`; on
macOS use `--exclude windows --exclude windows.rs --exclude linux`. A bare glob
matches a whole file or directory name, so `windows` does not match
`hardviz/core/component-setup/src/windows.rs`. To check particular files
instead of a diff, replace `--in-diff ...` with `--file <glob>`; add `--list`
to see the mutants without running them.

For `hardviz-gpui`, pass its configuration. On Windows:

```bash
cargo mutants -p hardviz-gpui --config .cargo/mutants-gpui.toml --in-diff target/mutants.diff --in-place --exclude linux.rs --exclude macos.rs
```

On Linux use `--exclude windows.rs --exclude macos.rs`; on macOS use
`--exclude windows.rs --exclude linux.rs`. On both also add
`--exclude elevation.rs --exclude installer.rs --exclude flyout.rs`, which only
Windows compiles. Linux also needs a D-Bus session for the tests, so without a
desktop put `dbus-run-session --` before the command.

A mutant runs whatever the tests reach. A test of the GPUI screens must not
press a control that changes the system, such as starting at sign-in: with the
check for `--demo` mutated, the change would be real.

`--in-place` mutates the checkout itself and restores each file afterwards.
Do not edit the checkout while it runs. If the run is killed, the last mutant
can stay in the source: check `git status` and restore the file with
`git restore <path>` before committing. Without `--in-place`, cargo-mutants copies the
tree to a temporary directory; `.cargo/config.toml` keys the Cargo build
directory by workspace path, so the copy starts with an empty build directory
and rebuilds every dependency, the bundled DuckDB library included.

Results go to `mutants.out/`: `missed.txt`, `caught.txt`, `unviable.txt` (the
mutant did not compile), and `timeout.txt`.

## Run In CI

`.github/workflows/mutants.yml` runs the same commands on `windows-latest`,
split into 8 shards for the Core crates and 8 for `hardviz-gpui`. A side whose
Rust files the branch does not change is skipped. It is not part of the CI
Merge Gate.

- Add the `run:mutants` label to a pull request to run it once against the
  pull request's base branch. After new commits, remove and add the label
  again.
- Or start **Mutation Test** with `workflow_dispatch` on a branch; it diffs
  against the default branch.

Missed mutants appear as annotations on the run, and each shard uploads its
`mutants.out` as an artifact.

## Read A Missed Mutant

A missed mutant is a lead, not a failure. Before adding a test, rule out:

- **Equivalent mutants.** The change does not alter behavior, for example
  `1 << 0` replaced by `1 >> 0`.
- **Integration-only coverage.** Only a binary under
  `hardviz/core/persistence/tests/` checks the behavior. Apply the mutant's
  patch from `mutants.out/diff/` with `git apply`, run
  `cargo nextest run -p hardviz-persistence`, and revert it with
  `git apply -R`.
- **Code the host does not compile.** A `#[cfg(target_os = ...)]` item outside
  the platform directories.

When the behavior matters and no test checks it, add a focused test. Do not add
tests only to reduce the missed count.
