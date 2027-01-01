# CI fast feedback

## Decision

Return cheap failures earlier and reduce repeated setup without changing the
required test coverage. Keep GitHub Actions as the scheduler. This follows
DP-09 and DP-10: workflow structure is verifiable locally, while speedups
require hosted-runner measurements.

Cancel superseded pull-request runs independently in CI and CodeQL. Give each
push and scheduled run a unique concurrency group so cache-populating builds
are neither cancelled nor displaced by a pending run.

Run rustfmt with only the pinned toolchain and formatter; it needs neither a
Cargo dependency cache nor compilation. Preserve the existing path conditions.

## Sharing boundaries

Clippy, normal tests, and the release build have different Cargo modes,
features, or instrumentation. Combining their cache
keys does not provide a reusable build, so keep these jobs separate. CodeQL
starts independently; retain all three language categories and its distinct
Rust cache. Same-repository pull requests whose Rust inputs are unchanged
re-upload the base Rust analysis instead of re-running it. A dedicated runner
pool requires a separate provider decision.

The existing step-level background and wait controls remain in the main CI
workflow where they provide measured overlap. The repository's pinned
actionlint version does not understand those controls, so its main-workflow
job remains disabled. Before publishing workflow changes, inspect a normalized
sequential projection and structural invariants locally rather than silently
removing the existing overlap.

## Measurement

Hosted comparisons must hold the commit, runner image, dependency lockfiles,
and cache configuration equal. Record
workflow creation to completion, each check's queue and runner duration, and
the critical path; repeat the comparison enough times to expose runner noise.
Keep test identities and Merge Gate membership unchanged.

For the cancellation probe, start a PR run and confirm CI and CodeQL are
in progress before pushing one small documentation-only update. Record both
run IDs: superseded PR runs should end as cancelled, the newest PR runs should
complete, and a main push run should keep its distinct run-id group and
remain unaffected.

Reference: [GitHub concurrency](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/control-workflow-concurrency).
