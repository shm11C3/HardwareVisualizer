# Retire the SQLite Conversion Path in v2.0.0

Status: accepted

Amended by [ADR 0030](0030-native-only-persistence-for-new-families.md)
(2026-11-08): a persisted family introduced after that record is implemented
on the native database only, so the Consequences statement that anything
persisted before v2.0.0 needs both engines and a differential test now covers
existing families only. The removal plan and its preconditions are unchanged.

Status update (2026-09-23): the "fresh install starts on SQLite" precondition
below is closed — a fresh install creates and selects a native database
directly on `develop` (#2203, merged). `duckdb-archive` is now a default
Cargo feature on `develop`, so release builds built from `develop` compile
with it (PR #2224, merged); the latest published release, v1.10.1, predates
that change and does not include it. The explicit conversion flow shipped in
PR #2220 (merged). The rest of this record, including the removal plan and
its remaining preconditions, is unchanged.

Status update (2026-12-26): the "Later" precondition below is closed by making
the conversion required in 1.x. An install that is still on SQLite is asked to
convert when its window opens, whether or not Insights recording is on, and an
earlier "Later" no longer counts. The user still starts the conversion
explicitly. Cancelling leads only to another attempt; a conversion that failed
or could not start can be passed for that launch, so a fault such as a full
disk does not lock the user out of the application, and the next launch asks
again. An unconverted archive can therefore still exist when v2.0.0 ships, and
the updater split and the detector below stay necessary.

Status update (2026-12-27): the required step above never shipped in a stable
release and moves to a later 1.x release, so it is announced first. A
conversion needs free space of about three times the database, and demanding
that without notice is unfair to the users with the most history. Until then,
an install still on SQLite is reminded after each app update and a week after
its last answer. The reminder states the space needed and can be put off. An
earlier "Later" does not silence it. The "Later" precondition below is open
again until the required step ships.

Amended by [ADR 0038](0038-replace-tauri-and-react-with-gpui.md) (2026-12-29):
the six-month window in Decision 3 no longer applies, and v2.0.0 is planned for
February to March 2027, a target that may move. The window was measured in time
because adoption could not be measured. That has changed: since v1.14.0, product
analytics reports which database an installation uses ([ADR
0028](0028-opt-in-product-analytics.md), contract version 3). The maintainer
decides from the share still on SQLite when conversion becomes required and when
the bridge release and v2.0.0 ship. The required step and the bridge release are
on hold until then.

The share covers only installations on v1.14.0 or later that opted in, so older
versions, which are the least likely to have converted, are missing from it. It
therefore does not replace the safeguards. The split update endpoints in
Decision 4 keep the in-app updater from moving an unconverted archive to 2.x,
and the detector in Decision 5 stops a 2.x that was installed by hand or by a
package manager. All preconditions below still have to be met first. If a fix is
needed while users still wait for 2.x, a later 1.x release that contains the
conversion takes over as the bridge release, and the existing endpoint serves
that one.

Status update (2026-12-30): the maintainer plans the bridge release, v1.15.0, for
January 5 to 8, 2027, and v2.0.0 about two weeks later, on WinGet too. The old URL is
pinned by its content: every stable 2.x release carries the bridge release's
`latest.json`, and 2.x is published in `latest-v2.json` beside it. 2.x can then be
GitHub's latest release, so download links and the install script lead to it. The second
endpoint, which the bridge release has to know, is
`releases/latest/download/latest-v2.json`. It does not exist before v2.0.0, and the
bridge release has to read that as "no update". A 1.x release after v2.0.0
is never marked as the latest one, and reaches older versions through the next 2.x. The
preconditions are unchanged.

Status update (2026-12-31): the required step ships in the bridge release, v1.15.0, so
the hold above is lifted and the "Later" precondition below closes when that release is
published. v1.14.0 announced the change, and the maintainer judged from the current
analytics that SQLite is no longer observed in use. The bridge release moves up to
December 31, 2026 or January 1, 2027, before v2.0.0-alpha.1, so that it runs on real
machines before the first 2.x does.

Status update (2027-01-01): implemented on `main` after v1.15.0 was published.
v1.15.0 is the bridge release. Three points differ from the removal list below:

- The dispatch boundary stays. It no longer chooses an engine, but it still opens
  the database once for every consumer and opens it again after DuckDB invalidated
  it.
- The code that selects a database stays for a fresh install, which creates and
  selects an empty one.
- The SQLite epoch oracle is replaced too, so the dependency is gone as well. A key
  is now the nearest millisecond within the second, in Rust. For an instant exactly
  on a half millisecond, SQLite's binary arithmetic sometimes rounded down, so such
  a key can be one millisecond higher than the one 1.x would store. Stored texts are
  the same.

`v1.x` keeps the whole conversion.

Tracking issue: [#2090](https://github.com/shm11C3/HardwareVisualizer/issues/2090).

This records when the SQLite backend and the SQLite-to-DuckDB conversion are
removed, decided on 2026-09-22. Nothing here is implemented. Release builds
still exclude the `duckdb-archive` feature, and the latest release is v1.10.1.

## Context

[ADR 0022](0022-prioritize-native-duckdb-archive-qualification.md) selects one
authoritative native DuckDB database after a verified conversion. Getting there
means the application carries two engines for a while: the SQLite writers,
queries and migrations, the candidate builder, finalization, reconciliation,
durable selection, the space preflight, the App conversion driver, the dispatch
boundary that routes every consumer, and the differential suites that prove both
engines answer bit for bit. That machinery is temporary by intent, and it has a
continuing cost: every new persisted family or query has to be written twice and
proven identical.

Five facts decide when it can go.

- **The updater always jumps to the latest release.** Its one endpoint
  (`src-tauri/tauri.conf.json`) is the fixed URL
  `releases/latest/download/latest.json`, a static GitHub release asset with no
  version variable in it. A static file cannot answer differently per client, so
  any old install can land on any later release in one step.
- **Adoption cannot be measured.** DP-01 keeps hardware data local and rules out
  outbound telemetry, so there is no way to learn how many archives are
  converted.
- **Conversion is planned to start only from explicit user intent.** Nothing in
  the application can start one today; the conversion driver has no production
  caller. [#2136](https://github.com/shm11C3/HardwareVisualizer/issues/2136)
  requires the flow to begin from the user's choice (DP-06). If it ships that
  way, a user who never chooses it never converts.
- **A fresh install starts on SQLite.** No path creates a native database except
  by converting one.
- **Native writers still use SQLite.** They derive each row's epoch key from an
  in-memory SQLite oracle (Design Doc, "Finalization and the measured
  compatibility boundary"), so the `sqlx` SQLite dependency outlives the SQLite
  backend.

Issue #2191 implements the fresh-profile path only behind the existing
`duckdb-archive` feature. It must remain excluded from release defaults until
#2137 qualifies native storage for production; that qualification is the gate
for changing the production default, not this implementation alone.

Minor releases have shipped every four to six weeks (v1.8.0 on 2026-05-06,
v1.9.0 on 2026-06-21, v1.10.0 on 2026-08-22, per the project's
[GitHub releases](https://github.com/shm11C3/HardwareVisualizer/releases)). The
cadence only translates the window below into a number of releases; it is not
what the window is based on.

## Decision

1. **Remove the conversion path and the SQLite backend in v2.0.0, not in a 1.x
   minor.** A release that can no longer read an unconverted archive breaks
   stored user data, which is what a major version is for.
2. **The last 1.x release is the bridge release.** It is the final version that
   contains the conversion. It stays downloadable indefinitely and is named in
   the v2.0.0 release notes and in the application's own guidance.
3. **v2.0.0 ships no earlier than six months after the first release in which
   conversion is the default path**, meaning new installs start on the native
   database and existing users are prompted to convert. The window is measured
   in time because adoption cannot be measured; six months is four or five
   minor releases at the current cadence.
4. **Every install older than the bridge release reaches 2.x through it.** The
   existing updater endpoint keeps serving the bridge release for good. 2.x is
   published on a second endpoint that only the bridge release and later know,
   and the bridge release offers 2.x once nothing is left to convert: the
   archive is converted, or there is no SQLite archive at all. The in-app
   updater therefore never moves an unconverted archive onto 2.x, and the
   recovery path never depends on a downgrade.
5. **v2.0.0 keeps a minimal detector as the last line of defense**, for an
   installer downloaded by hand and run over an old version. It recognizes an
   unconverted archive (a SQLite source with no selected native database) and
   stops with guidance that names the bridge release. It never creates an empty
   database and never deletes or renames the SQLite file. When it fires, v2.0.0
   also writes nothing else: no settings migration, no store changes. Installing
   the bridge release over a v2.0.0 that refused to start is therefore a
   supported and tested path, the one narrow downgrade this project guarantees.
   This extends the guarantees of
   [ADR 0019](0019-lossless-chunked-hardware-archive.md) and ADR 0022, and DP-02:
   history that cannot be read is reported, not silently replaced.

v2.0.0 removes the candidate builder, finalization, reconciliation, selection
writing, the space preflight, the App conversion driver and its state
vocabulary's conversion steps, the dispatch boundary (consumers call the native
backend directly again), the SQLite writers, queries and migrations, and the
differential suites. It keeps the native schema and its versioning, reading the
authority record far enough to run the detector, and the handling of an existing
`.retired` recovery copy.

## Preconditions

Removal waits for each of these, all in 1.x:

- A fresh install creates a native database directly
  ([#2191](https://github.com/shm11C3/HardwareVisualizer/issues/2191)).
- The "Later" path is closed: conversion is required in a 1.x release. Open;
  see the 2026-12-27 status update above.
- An explicit **Remove recovery copy** action for the `.retired` SQLite file has
  shipped, because v2.0.0 will no longer explain where that file came from
  ([#2195](https://github.com/shm11C3/HardwareVisualizer/issues/2195)).
- The release process names the bridge release and protects it from deletion.
- The two-endpoint distribution exists and has been exercised before v2.0.0:
  the old URL still resolves to the bridge release after a 2.x release is
  published, and the bridge release updates to 2.x from the new one. How the
  old URL is pinned is a release-engineering choice, made in the status update of
  2026-12-30 above.
- A test installs the bridge release over a v2.0.0 that stopped at the detector
  and converts from there.

Replacing the SQLite epoch oracle is a separate decision. Until it is made,
"removing SQLite" means removing the backend, not the dependency.

## Alternatives and trade-offs

| Alternative                                              | Why not selected                                                                                                                                                                                   |
| -------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Remove in a 1.x minor once most users have converted     | "Most" cannot be measured without telemetry, and the updater can move an unconverted install straight onto that release.                                                                           |
| Keep both engines indefinitely                           | Every new family is implemented twice and proven bit-identical forever, and it turns the temporary topology ADR 0022 accepted into the permanent split it rejected.                                |
| Convert silently at startup in a late 1.x, then remove   | A multi-gigabyte conversion needs disk space, time and a visible failure path; starting it without the user's choice breaks DP-06. Requiring conversion remains possible, but as an explicit step. |
| Keep a read-only SQLite importer in 2.x                  | An importer is the candidate builder, finalization and reconciliation under another name, so most of the machinery and its tests would stay.                                                       |
| Keep one updater endpoint and rely on the detector alone | Every unconverted install that updates lands on v2.0.0, and the only remedy is installing 1.x over it: a downgrade nobody tested, as the routine path for an unknown number of users.              |

## Consequences

Both engines are maintained through the rest of 1.x, and anything persisted
before v2.0.0 needs a SQLite implementation, a native implementation and a
differential test. Every install older than the bridge release takes two updates
to reach 2.x, including users with nothing to convert, who are offered 2.x as
soon as they are on the bridge release. Only a hand-run v2.0.0 installer can
still meet the detector; that user installs the bridge release, converts, and
updates again, with their data untouched throughout. Downgrading from 2.x to 1.x
otherwise stays unsupported, as
[#2052](https://github.com/shm11C3/HardwareVisualizer/issues/2052) already
deferred it. The bridge release, the second updater endpoint and the pinned old
URL become permanent release-engineering obligations.
