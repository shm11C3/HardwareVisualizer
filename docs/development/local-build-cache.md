# Rust Build Cache

## Local builds: no repository setting

The repository does not configure where Cargo puts build artifacts or whether
they are cached on a developer machine. Cargo's defaults apply: every checkout,
worktrees included, builds into its own `target/`. Whether to share a build
directory across checkouts, use sccache, or cache nothing is each developer's
choice, made in their own global Cargo configuration (`~/.cargo/config.toml`
or `$CARGO_HOME/config.toml`), because machines and workflows differ.

The repository's `.cargo/config.toml` takes precedence over the global file,
so it must not set `build.build-dir`, `build.target-dir` or
`build.rustc-wrapper`: any of those would override what a developer chose for
their own machine.

### History: the shared `build-dir` that was removed

Until December 2026 `.cargo/config.toml` set
`build-dir = "{cargo-cache-home}/build/shared/{workspace-path-hash}"`, which
moved every checkout's intermediate artifacts under `$CARGO_HOME/build/shared/`
(usually `~/.cargo/build/shared/`),
and the agent `Stop` hook ran `scripts/build-cache/prune-build-dirs.mjs` to
delete subtrees of worktrees that no longer existed. It was removed because
it did not share compiled dependencies between worktrees (the
`{workspace-path-hash}` segment was required for correctness, after a flat
shared path served one worktree's binary to another, found on PR #2110), so
it only relocated disk usage, and because it overrode each developer's own
global setting.

If you built under that setting, its artifacts are still on disk. Remove them
once:

```bash
rm -rf "${CARGO_HOME:-$HOME/.cargo}/build/shared"
```

The next build in each checkout fills its own `target/` from scratch.

### Dev-profile debuginfo is reduced on purpose

Most of a debug build's size was debuginfo, not code. `Cargo.toml` therefore sets
`[profile.dev] debug = "line-tables-only"` for the workspace and
`[profile.dev.package.libduckdb-sys] debug = false` for the bundled DuckDB C++
library. Line tables keep file and line numbers in panics, backtraces and test
failures; what goes away is the type and variable information a debugger uses
to step through code, and nothing in this repository steps into DuckDB.
Measured on 2026-09-23 on Windows, `cargo build -p hardviz-core --tests`
same worktree, before and after:

| Artifact                         | `debug = true` | after   |
| -------------------------------- | -------------- | ------- |
| `liblibduckdb_sys-*.rlib`        | 2206 MiB       | 674 MiB |
| `libhardviz_core-*.rlib`         | 404 MiB        | 104 MiB |
| `hardviz_core-*.pdb` (lib tests) | 522 MiB        | 136 MiB |

CI builds tests with the same `dev` profile, so its `target/` caches shrink by
the same ratio.

A worktree that was built before this change keeps its old, full-debuginfo
artifacts next to the new ones: the profile change alters the artifact hashes,
and Cargo never garbage-collects the old set. Run `cargo clean` once in each
existing worktree after pulling, or the build grows instead of shrinking
(one worktree's `debug/` went from 40 to 47 GiB on the first rebuild).

For a session that needs full debuginfo for workspace code, override the
profile for that command only:

```bash
CARGO_PROFILE_DEV_DEBUG=true cargo test -p hardviz-core
```

### The drawing crates are optimized in dev builds

The screen tests of `hardviz-gpui` open the real main window and lay out and
paint every frame. In a profile of three of them, unoptimized `gpui` code and
the code it calls took most of the time. `Cargo.toml` therefore sets
`opt-level = 1` for a few crates from that profile. Overflow checks and debug
assertions stay on.

Measured on 2027-01-01 in a Linux container with 4 cores, without sccache.
"Clean build" is `cargo nextest run -p hardviz-gpui --no-run` into an empty
`target/`, "App only" the same after a change in the app, and "Tests" the mean
of two runs of the 519 tests:

| Optimized crates           | Clean build | App only | Tests |
| -------------------------- | ----------- | -------- | ----- |
| none                       | 9 m 24 s    | 23 s     | 265 s |
| the crates in `Cargo.toml` | 11 m 49 s   | 25 s     | 103 s |

Without `gpui-base` and `gpui-component` the tests took 124 s. Optimizing every
dependency (`package."*"`), measured on an older commit, brought the tests from
about 200 s to 56 s but the clean build from 9 m 22 s to 14 m 14 s. A clean
build is rare: CI repeats it only when `Cargo.lock`, the toolchain or a profile
changes, and sccache covers rustc there on Linux and macOS but not in the
Windows GPUI jobs.

## CI keeps the build dir under `target/`

`.github/actions/setup-rust/action.yml` exports
`CARGO_BUILD_BUILD_DIR={workspace-root}/target` before `Swatinem/rust-cache`
runs, so on GitHub-hosted runners the stock layout applies whatever any Cargo
configuration says. rust-cache saves and prunes only the workspace `target/`
directories it is told about; it does not read `build.build-dir`. While the
repository still set the shared `build-dir` described above, CI run
34850128330 (`test-core`, windows-latest) restored a 697 MB `main` entry
whose "Cache Paths" were `$CARGO_HOME` registry/git/bin plus `target/`, then
compiled all 249 crates into
`C:\Users\runneradmin\.cargo\build\shared\...\debug\deps` in 13 m 53 s: the
entry held the registry but none of the compiled crates. Listing the hashed
build dir as a rust-cache `cache-directories` entry was rejected because such
directories are saved wholesale (workspace crates and test binaries included)
and never pruned, and because `{workspace-path-hash}` ties the path to the
runner's checkout location.

The action reads the pinned channel from `rust-toolchain.toml` before invoking
`dtolnay/rust-toolchain`; the workflow does not carry a second version that
can drift from the toolchain Cargo actually selects. It also takes a required
`cache-key` input, one per job kind
(`core-test`, `gpui-lint`, ...). Only `main` saves, and the first job to
finish with a given key is the only one that saves it, so a key shared by a
`clippy` job and a `test` job stores whichever finished first, which the other
cannot reuse. Per-kind keys cost one entry per kind, platform, and lockfile
hash. rust-cache does not hash the virtual workspace's root `Cargo.toml`, so
the action exports `RUST_CACHE_CARGO_PROFILES`, a hash of that file's
`[profile.*]` tables, into rust-cache's environment hash. Without it a profile
change kept the old key, `main` never saved the rebuilt `target/`, and every
later job recompiled what the change touched. The repository cache limit is
configured to 64 GB (GitHub's default is 10 GB) so one complete platform/job
generation fits without eviction churn.
Pull requests remain restore-only because their merge-ref caches cannot serve
`main` or sibling pull requests.

Every restore writes the shared key, exact-hit result, target-cache setting,
and restore duration to the job summary and emits the same fields as a notice.
`.github/workflows/cache-health.yml` also records the full Actions cache
inventory weekly and on manual dispatch, uploads the JSON for 30 days, and
lists the largest entries in its summary. Use exact-hit rate and exact-hit
duration as separate signals: an exact hit proves the intended entry survived,
but runner disk, linking, and test execution can still make a hit slow.

`publish.yml` runs on tag pushes and manual `workflow_dispatch`; save-if is
false for a tag push (not a branch ref) but a manual dispatch on `main`
does satisfy it. It builds through `package.yml` with the `release` profile and
the key `gpui-package-release`, so a tag starts from what the last manual
dispatch on `main` saved, if there was one.

A key also has to stay with one Cargo profile, because each profile compiles
into its own `target/` subdirectory. The build job of the Tauri app used to
share one key between pull requests (`ci` profile) and `main` pushes
(`release` profile). Whichever finished
first decided the profile the entry held; later runs got an exact hit and never
saved again. In CI run 48710403452 `main`'s Windows release build restored
an entry holding only `target/ci` and recompiled 324 crates in 8 m 11 s.

## CI caches the DuckDB C++ build with sccache, backed by Cloudflare R2

`.github/actions/cache-sccache/action.yml` installs sccache
(`mozilla-actions/sccache-action`) and exports `RUSTC_WRAPPER=sccache`. On
Windows it initializes the MSVC developer environment and explicitly exports
`CC="sccache cl.exe"` / `CXX="sccache cl.exe"`: cc-rs selects its
auto-discovered MSVC tool before consulting the generic `RUSTC_WRAPPER`
fallback, so the explicit wrapper is required for DuckDB's C++ translation
units there. Every
`ci.yml` job that compiles a meaningful amount of Rust runs it right after
`setup-rust`: `lint-core`, `test-core`, `test-persistence`, `lint-gpui` and
`test-gpui`. It is deliberately not wired into `rust-format` (`cargo fmt`
does not invoke rustc) or `license-check-cargo` (`cargo deny check` parses
`Cargo.lock`, it does not compile the workspace). The `cc`
crate uses the explicit Windows wrapper above and the `RUSTC_WRAPPER`
fallback on Unix, so every `cl.exe` / `c++` invocation of the bundled DuckDB
build (326 translation
units, about 9 minutes of the 13 to 14 minute cold build in run
34850128330) is keyed on preprocessed source, flags and compiler in the
jobs that build it. Non-incremental Rust dependency crates are
cached the same way in every job that wires this action in, DuckDB feature
or not; workspace crates are passed through. The exception is the Windows
legs of `test-gpui` and `package.yml`, which set
the action's `wrap-rustc: false`: the app's rustc command line
carries one `-L dependency=` per dependency, exceeds Windows' 32,767-character
limit, and sccache fails to spawn rustc from the argfile Cargo hands it
(os error 206,
[mozilla/sccache#3053](https://github.com/mozilla/sccache/issues/3053),
open). Those legs keep the C/C++ wrapper, so DuckDB still comes from the
cache. The action resets sccache's
counters immediately before the caller compiles, then records backend, target
cache status, Rust/C++ hits and misses, and cache errors as JSON plus a job
summary in its post step. It warns when configured R2 credentials do not
produce an S3 backend, when sccache reports errors, or when a non-exact target
restore performs a substantial Rust rebuild for a DuckDB job without any
C/C++ requests.

Because sccache's object keys are content-addressed (hash of preprocessed
source, flags and compiler) rather than scoped by an explicit per-job-kind
key the way `rust-cache` needs, every job that wires this action in shares
the same R2 bucket safely: there is no "first job to finish wins" collision
to design around the way there was for `actions/cache`-backed caches, so
adding a new job here is just adding the same three-input step, no new
per-kind key to invent.

A dedicated `actions/cache` entry holding
`target/debug/build/libduckdb-sys-*/out` was rejected: Cargo has no early
cutoff, so a `run-build-script` unit is re-run whenever its
`build-script-build` binary or any of that binary's dependencies (`cc`,
`bindgen`, `syn`, `ureq`, ...) was rebuilt in the same invocation, and also
whenever the binary's mtime is newer than the restored `output` file. The
restored directory would survive only when the whole build-dependency closure
is already fresh in `target/`, which is the case rust-cache already covers.

### Backend history

1. `SCCACHE_GHA_ENABLED=true` (GitHub's Actions Cache Service, one live PUT
   per compiled object): confirmed 0% cache hits and effectively 100% write
   errors (for example `test-core (windows-latest)` on run 34865702849: 325
   compile requests, 0 hits, 239 write errors), tracing to an unfixed
   upstream defect
   ([mozilla/sccache#2821](https://github.com/mozilla/sccache/issues/2821),
   open; a 2023 attempt at the fix,
   [mozilla/sccache#1700](https://github.com/mozilla/sccache/pull/1700), was
   closed unmerged for conflicts). GitHub rate-limits writes to that service
   per _workflow run_, shared across every job in it, and sccache's GHA
   backend installs no retry layer, so a rate-limited write is dropped, not
   retried. This repository builds DuckDB in three job kinds across
   three platforms, up to nine concurrent writers in one workflow run.
2. sccache's default local disk cache
   ([docs/Local.md](https://github.com/mozilla/sccache/blob/main/docs/Local.md)),
   wrapped in a plain `actions/cache` step (one archive upload per job at
   job end instead of hundreds of live per-object writes): this worked, but
   shares GitHub's roughly 10 GB per-repository Actions cache storage budget
   with rust-cache's `target/` entries, Node's dependency cache, and
   everything else this repository caches through `actions/cache`. Once
   that budget filled, saves failed with "Cache reservation failed" for
   whichever job finished last in a run — consistently Windows, the
   slowest platform — so a working design still lost to resource contention
   it did not control.
3. **Current**: sccache's native S3-compatible backend
   ([docs/S3.md](https://github.com/mozilla/sccache/blob/main/docs/S3.md)),
   pointed at a dedicated Cloudflare R2 bucket provisioned by
   [`infra/cloudflare-r2-cache/`](../../infra/cloudflare-r2-cache/). This
   removes GitHub's Actions Cache Service from the path entirely: no
   per-write rate limit _from that service_, no storage budget shared with
   unrelated caches, and R2 has zero egress fees for the read-heavy
   pattern CI produces. R2 itself still enforces its own provider limit of
   one write per second to the same object key
   ([R2 limits](https://developers.cloudflare.com/r2/platform/limits/)); a
   write above that rate gets HTTP 429, which sccache's S3 backend counts
   as a cache-write error rather than retrying (the same missing-retry-layer
   shape as the GHA backend above, just far less likely to be hit in
   practice: it needs two jobs compiling the exact same source, flags, and
   compiler concurrently, not any write racing any other write). `bucket-name`
   and `endpoint` are passed to `cache-sccache` from the
   `CLOUDFLARE_R2_BUCKET` / `CLOUDFLARE_R2_ENDPOINT` repository variables
   (Terraform outputs `bucket_name` and `endpoint` directly, so nothing
   reconstructs the endpoint from the account id — R2 requires a
   jurisdiction-specific hostname once `bucket_jurisdiction` is not
   `"default"`, and Terraform is the only place that branches on that).
   `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY` (R2's S3-compatible
   credentials, distinct from any real AWS account) authenticate it. See
   that directory's README for provisioning and credential rotation; the
   CI token is scoped to just this bucket
   (`com.cloudflare.edge.r2.bucket.<account_id>_<jurisdiction>_<bucket_name>`),
   not the whole Cloudflare account.

Known limits: a Cargo.lock change inside libduckdb-sys's build-dependency
closure changes the unit's metadata hash and therefore the absolute `OUT_DIR`
that ends up in the preprocessed output, so the first run after such a bump
recompiles DuckDB once. R2 has no LRU eviction of its own; the bucket's
Terraform config expires objects older than 30 days regardless of how
recently they were last read (`object_expiry_days` in
`infra/cloudflare-r2-cache/variables.tf`) as the replacement for that,
since R2's lifecycle rule is age-based, not access-based. A pull request from
a fork or Dependabot does not use the repository's R2 credentials. The CI
and CodeQL callers skip the R2 action for those `pull_request` runs, and the
action itself also skips when any of its four R2 inputs is missing. They
therefore build without the compiler cache rather than configuring an empty
S3 backend. Same-repository branches and `main` can use R2 when the bucket,
endpoint, and both credentials are configured. The action runs after
rust-cache on purpose: rust-cache folds `RUST*` environment variables into
its key, so exporting `RUSTC_WRAPPER` earlier would split the rust-cache key
between jobs that use sccache and jobs that do not.

## Keeping disk usage bounded

With the bundled DuckDB build a debug `target/` is several GiB, so a machine
with many worktrees fills its disk quickly. Removing a worktree with
`git worktree remove` also removes its `target/`. Drop worktree registrations
whose directories were deleted by hand with:

```bash
git worktree prune
```

Do not run `rm -rf target` in the main checkout without looking first: some
tools (Codex, for example) create their worktrees under
`target/codex-worktrees/`, and deleting `target/` there deletes those
checkouts, including uncommitted work. Delete `target/debug` and
`target/release` instead, or move the worktrees out first.

To list every worktree together with what its checkout still occupies:

```bash
git worktree list --porcelain | while IFS= read -r line; do
  case "$line" in
    "worktree "*) du -sh "${line#worktree }" ;;
  esac
done
```
