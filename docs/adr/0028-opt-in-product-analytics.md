# Opt-in Product Analytics

Status: accepted

RFC: [#2014](https://github.com/shm11C3/HardwareVisualizer/issues/2014).
Design: [`docs/design/product-analytics.md`](../design/product-analytics.md).
Hardware depth is handled separately by the Hardware Compatibility Report,
[#2500](https://github.com/shm11C3/HardwareVisualizer/issues/2500).
Amended for contract version 2
([#3148](https://github.com/shm11C3/HardwareVisualizer/issues/3148)):
consent covers published Data Categories (decision 2), and sensor provider
outcomes carry a closed not-answered reason class (decisions 3 and 4).
Amended for contract version 3: a Data Category names the database in use, so
the retirement of SQLite
([ADR 0025](0025-retire-sqlite-conversion-path-in-v2.md)) can be timed from the
share still on it (decision 3).

This record is the public decision and advance notice the RFC asks for. The
merge date of the pull request that added this file is **T0**: 2026-11-03,
[#2501](https://github.com/shm11C3/HardwareVisualizer/pull/2501). No
HardwareVisualizer release that can send product analytics is published
before T0 + 30 days, 2026-12-03; the project
publishes no pre-releases, so the rule has no second case.

The first version that offers the opt-in is v1.13.0. v1.12.0, published on
2026-11-22, already contained the analytics runtime, but not the consent
surface: the command that records consent was registered, and no control in
the app called it. Consent defaults to not granted, so that version uploads
nothing as installed. Its runtime would still have uploaded for a valid
granted `productAnalytics` section in `settings.json`.

## Context

HardwareVisualizer has no evidence of how many installations are active, how
many of one month's new installations are still active later, which screens
and features are used or left switched off, or on which hardware classes and
sensor providers the app runs. The maintainer's verification hardware is
limited, and product decisions are being made without usage or retention data.

DP-01 says the app sends no outbound telemetry, and both READMEs say the app
has no telemetry. Any product analytics therefore has to be an explicit,
publicly reviewed exception rather than an implementation detail.

## Decision

1. **Product Analytics is an opt-in exception to DP-01.** It is off by default
   for new and upgraded installations. No analytics request is made before the
   user grants Analytics Consent. Opting out aborts any upload in progress,
   sends nothing further, clears any queued batch, and deletes the local seed;
   a batch delivered before that stays in its period's totals. The
   application works identically whether analytics is on, off, or
   unreachable.
2. **Consent is a versioned, App-owned Application Preference.** It is
   persisted in `settings.json` through typed Rust IPC. Grant and decline have
   equal visual weight, and closing the consent dialog without choosing counts
   as decline. A generic announcement acknowledgement is never reused as
   consent. From consent version 2, consent covers the **Data Categories**
   the public contract lists, not each enumerated value:
   - Adding a value inside a published Data Category, for example a new
     screen, feature, vendor class, provider, or not-answered reason class,
     keeps the consent version. It raises the schema version and is listed
     in the public contract's changelog before any release sends it.
   - Adding a Data Category, making one finer, or changing what is never
     sent or how flags are stored raises the consent version and asks
     granted installations again. Finer means a new kind of value inside a
     category, such as a model name, a version number, an identifier, a
     number, free text, a new batch field or dimension, or a cross between
     flags.
   - A declined installation is never asked again, and the Settings switch
     stays available to both.

   An installation that granted consent version 1 agreed to be asked about
   any addition, so the category rule applies to it only after it renews
   at version 2.
3. **Contract v1 sends aggregates only.** A batch carries the schema and
   consent versions, app version, OS family, CPU architecture, the Consent
   Cohort (the UTC month consent was granted), rotating per-UTC-day and
   per-UTC-month Installation Tokens, enumerated Product Event counters, and
   enumerated true-only daily State Flags (features switched on, navigation
   layout, Performance View, CPU and GPU vendor class, sensor provider
   availability, from contract version 2 the closed reason class of a
   sensor provider attempt that did not answer, and from contract version 3
   the database in use). It never carries names,
   hostnames, account identifiers, IP as a payload field, MAC addresses,
   serial numbers, device IDs, model names, process or window names, paths,
   logs, stack traces, free-form text, raw hardware readings, exact
   timestamps, locale, or location. Tokens derive
   from a random local seed generated at grant; the seed never leaves the
   machine, no token can be turned back into it or computed from another
   token, and there is no persistent installation identifier. The month token
   is sent in one batch per month, and the service does not persist which
   day token it arrived with. Retention is derived per Consent Cohort from
   monthly counts, never by linking one installation across periods. State
   Flags are sent once per day, added to per-flag totals at ingest, and never
   stored per installation or in combination.
4. **The boundary is auditable.** The frontend records only typed, enumerated
   Product Events through generated Tauri commands; the App crate enforces
   consent on every event, owns aggregation, batching, transport, timeouts,
   and lifecycle. Core never learns that analytics exists; its only change is
   to publish whether each optional sensor provider's attempt answered and,
   when it did not, the closed reason class Core determined where the
   failure occurred, a hardware fact the State Flags classify (see the
   design's provider outcome source).
   Upload failure never blocks or fails startup, monitoring, shutdown, or any
   product capability.
5. **The service is a separate public repository.** A Cloudflare Worker with
   D1 validates every field against the published contract, rejects unknown
   fields and oversized payloads, deduplicates batches and period tokens,
   deletes token rows days after their period, keeps only tokenless
   aggregates, and publishes aggregate tables only, suppressing dimensions
   below a minimum cohort size. It does not persist IP addresses, headers, or
   request bodies. Because a public desktop client cannot keep a secret, the
   numbers are indicative product evidence, not an authenticated census.
6. **Governance lands before code.** This record, the DP-01 amendment, both
   READMEs, the vocabulary, and the public contract and privacy notice in
   [`docs/user/product-analytics.md`](../user/product-analytics.md) change
   together, and the contract document is what the consent surface links to.

## Alternatives Considered

- **Keep the no-analytics policy.** Rejected for now. It is the strongest
  privacy boundary and remains the default, but it leaves product decisions
  and verification priorities without evidence that a maturing community
  could otherwise supply.
- **Download counts and updater checks.** Rejected. Neither measures active
  installations, retention, or feature use, and both repurpose unrelated
  network behavior.
- **A permanent anonymous installation ID.** Rejected. Monthly cohort
  retention is the product question, and a repeated cohort label answers it
  without a portable identifier.
- **Settings and hardware as batch dimensions.** Rejected. A row that joins
  OS, version, cohort, and several settings is a fingerprint; as daily
  true-only flags stored one at a time they are a census.
- **Model names for hardware breadth.** Rejected. They are on the prohibited
  list, and public suppression would hide the rare configurations that matter.
  The Hardware Compatibility Report (#2500) carries them in the open instead.
- **Raw events from React.** Rejected by the RFC: it weakens consent
  enforcement and auditability.
- **Renewed consent for every added value.** Replaced at consent version 2.
  Each renewal pauses every granted installation until its user agrees again
  and drops those who never do, so a new screen or a new reason class cost
  more data than it gained. A value inside a published Data Category tells
  the user nothing new about the kind of data sent; the changelog and schema
  version keep each addition auditable.
- **Chip identifiers or error text as the not-answered reason.** Rejected.
  They are model-level depth and free text. The closed reason class says
  which stage of the attempt failed; the Hardware Compatibility Report
  carries the chip.

## Consequences

- HardwareVisualizer gains a third network use beside release updates and
  user-initiated downloads, and the only one that is not user-initiated per
  request. It is gated by consent and documented in both READMEs.
- DP-01 keeps local ownership as the default for hardware data, settings,
  history, and identity, and names this exception.
- The privacy notice must not claim that no personal or personal-related data
  is ever processed: Cloudflare processes connection metadata such as the
  source IP to deliver the request, and rotating tokens are online
  identifiers during their validity period.
- The README's "no telemetry" wording is replaced before any analytics-capable
  binary exists, so the notice period starts from documentation, not from a
  release.
- Hardware depth (chip identifiers, error text, which chip failed) stays out
  of analytics by design and is served by the user-posted Hardware
  Compatibility Report. The not-answered reason class is a closed enum of
  attempt stages, not failure detail.
- Consent version 2 pauses every installation granted at version 1 until it
  renews; that month is labeled in the retention table. Later additions
  inside a Data Category do not pause uploads.
