# Sensor Hardware Specifications (Clean-Room)

This directory is the specification library for native CPU and Super I/O
sensor monitoring via [PawnIO](https://github.com/namazso/PawnIO)
(issue #1635). Every document here is a **fact-only hardware/interface
specification** produced by the "spec author" role of the clean-room
process described below.

These documents are the **only** external technical input the
implementation role is allowed to use. Keeping them factual, sourced,
and free of third-party code is what keeps the provenance of the
resulting Rust code independent of third-party monitoring
implementations. That requirement is a project policy, not a
consequence of the repository license, and it is unchanged by the
relicense to GPL-3.0-or-later
([ADR 0020](../../adr/0020-relicense-to-gpl-3.0-or-later.md)).

## Clean-room process (two roles)

| Role | May read | Must not do |
| --- | --- | --- |
| Spec author ("dirty room") | Vendor datasheets and manuals (primary); public hardware specifications; independently collected hardware dumps; MPL/GPL/LGPL implementations as leads, whose facts may back **Experimental** scopes only when tagged lead-only ([ADR 0023](../../adr/0023-copyleft-derived-facts-for-experimental-scopes.md)) | Copy code excerpts, code structure, or implementation identifier names into spec documents |
| Implementer ("clean room") | `docs/specs/sensors/**` and this repository only | Read LibreHardwareMonitor / OpenHardwareMonitor / Linux kernel / lm-sensors sources, or any decompiled monitoring tool |

Names that are part of a public API contract (for example PawnIO module
function names such as `ioctl_read_msr`) are interface facts required
for interoperability, not implementation identifiers; they may appear
in spec documents.

## Hard rules for documents in this directory

- State **facts**, with a source note (provenance) for each fact or
  fact group: document title, document/order number, and section or
  page where known. Use `TODO(provenance)` when a page-level citation
  still needs to be pinned.
- No code excerpts, no code structure, and no identifier names taken
  from copyrighted implementations.
- MPL/GPL/LGPL implementations are leads. A fact whose only source is
  such an implementation is a **lead-only fact**: it may be normative
  only for a scope whose default enablement is **Experimental**, and it
  may never back a **Verified** scope
  ([ADR 0023](../../adr/0023-copyleft-derived-facts-for-experimental-scopes.md)).
  List the copyleft source in the Sources table with the note
  `lead-only (copyleft)`, cite its ID on each lead-only fact row and
  quirk entry, and name the lead-only facts, with their source IDs, in
  the Status column
  of the scoped-enablement row that depends on them. Verified scopes still require vendor documentation, public
  hardware specifications, or maintainer-accepted independent hardware
  dumps.
- A lead-only fact that conflicts with a primary source or a
  maintainer-accepted hardware dump moves to **Open questions**; the
  primary evidence wins.
  A quirk known only from a copyleft implementation that cannot be
  expressed as a read-only fact for an Experimental scope stays in
  Open questions until independently verified.
- Runtime conditions in **Detection** are mechanism or safety gates
  only ([ADR 0031](../../adr/0031-runtime-sensor-gates-follow-hardware-mechanism.md)).
  A brand string, firmware version, part number or bus address records
  where evidence came from; it goes in the Status column of the
  scoped-enablement table, never in a runtime gate. A baseboard
  identity is evidence too, unless the document states the mechanism
  it selects (for example a firmware-defined channel mapping that
  differs between boards); then it is a mechanism gate tagged with
  that fact.
- Anything uncertain goes in the document's **Open questions** section,
  not in the fact tables.
- Read-only orientation: documents describe register *reads*. Writes
  are documented only where a read transaction requires them (for
  example configuration-mode entry keys or bank selection), and must be
  marked as such.

## Document conventions

- One document per access domain or chip family, lowercase kebab-case
  filenames (see [`docs/documentation-guide.md`](../../documentation-guide.md)).
- Start from [`spec-template.md`](spec-template.md).
- Each document carries a **revision number** and a revision history
  table. Any change to facts increments the revision.
- Implementation PRs must pin the spec they were built from in the PR
  body, e.g.:

  ```text
  Implemented from docs/specs/sensors/cpu-amd-zen-smn.md revision 1
  (commit <sha>). No other external sensor documentation was used.
  ```

  This is the audit trail demonstrating clean-room provenance.

## Document status and implementation gate

Documents start as **draft specifications** and become valid
clean-room inputs only through the status transition below (with the
Phase 0 guardrails merged, as listed above). Per-document status is
tracked in each document's header and in the Current documents table.

- A document whose Status is `Superseded by <document>` is an evidence
  record. It is not a clean-room input; use the document it names.
- A document containing `TODO(provenance)` markers must carry
  `Status: Draft — not implementation-ready` and must not be used as
  the sole clean-room input for implementation until all markers are
  resolved and primary-source section/page references are pinned (or
  the facts are otherwise independently verified, e.g. against
  hardware dumps).
- No implementation PR may be opened or reviewed as clean-room work
  until all of the following Phase 0 guardrails exist:
  - `.agents/rules/` contains the prohibited-source list —
    satisfied by
    [`clean-room-sensors.md`](../../../.agents/rules/clean-room-sensors.md)
  - `CLAUDE.md` references the clean-room implementer restrictions —
    satisfied by the instruction-file entry in
    [`CLAUDE.md`](../../../CLAUDE.md)
  - the PR template requires spec revision pinning, a provenance
    attestation, and the reviewer attestation below — satisfied by
    [`clean-room-sensor-implementation.md`](../../../.github/PULL_REQUEST_TEMPLATE/clean-room-sensor-implementation.md)
  - dedicated role agents with tool restrictions exist — satisfied by
    [`.claude/agents/sensor-spec-author.md`](../../../.claude/agents/sensor-spec-author.md) and
    [`.claude/agents/sensor-clean-room-implementer.md`](../../../.claude/agents/sensor-clean-room-implementer.md) (the
    implementer agent has no web tools)

  The artifacts above satisfy the gate's existence requirements;
  per-document readiness (`TODO(provenance)` resolution) still gates
  each individual spec.
- Reviewer contamination policy: reviewers can also breach the
  clean-room boundary. Implementation PR reviews must include this
  attestation:

  ```markdown
  - [ ] I reviewed this implementation only against
        `docs/specs/sensors/**`, this repository, and the pinned spec
        revision.
  - [ ] I did not consult LibreHardwareMonitor, OpenHardwareMonitor,
        Linux kernel, lm-sensors, or decompiled monitoring tools while
        reviewing this implementation.
  ```

  Reviewers copy this checklist, with both boxes checked, into their
  approval review comment. The implementation PR template carries the
  checklist as a reminder of this requirement.

## Status transition: Draft → Implementation-ready

A document becomes a valid clean-room input only through this
transition. The flip is proposed by the spec-author role and approved
by a maintainer. Either of the following is the sign-off for the PR that
performs the flip:

- the maintainer's approving review on that PR; or
- merging that documentation-only PR under the maintainer's merge policy,
  which requires resolved threads, green CI and CodeRabbit's approval
  (maintainer decision of 2026-11-28).

Merging the PR accepts the Open questions it marks non-blocking.

One PR may flip several related documents. The sign-off then covers every
document the PR flips, and each of them must meet the whole checklist.

Checklist for the flipping PR (all items required for each document):

- [ ] Every `TODO(provenance)` marker is resolved: each affected fact
      is pinned to a primary-source section/page, or independently
      verified (e.g. against a hardware dump referenced by the
      document).
- [ ] Every entry under **Open questions** is either resolved (moved
      into the fact tables with provenance) or explicitly annotated
      in place, as the first line of the entry, using exactly this
      form:

      ```text
      Non-blocking for <phase>: <one-line justification>.
      ```

      Example: `Non-blocking for Phase 1: package readout does not
      depend on this; only per-core readings would.` The phase name
      and justification stay in the Open questions section.
- [ ] Every fact that rests solely on a copyleft source is tagged
      lead-only (Sources note `lead-only (copyleft)`, source ID on the
      fact row) and is depended on only by scoped-enablement rows whose
      default enablement is Experimental; no Verified scope depends on
      one (re-check the notes column of the Sources table).
- [ ] Every runtime condition in **Detection** carries a gate kind of
      `mechanism` or `safety`
      ([ADR 0031](../../adr/0031-runtime-sensor-gates-follow-hardware-mechanism.md)).
      Brand, firmware-version, part-number and bus-address identities
      appear only in Status columns and fixtures. A baseboard identity
      appears there too unless its gate row states the mechanism it
      selects. Each Scope row is keyed by the mechanism its members
      share.
- [ ] Scoped-enablement tables are consistent with the verification
      state of each row. A *scoped-enablement table* is the pattern
      for documents that are ready overall while specific hardware
      scopes are not: a table in the **Detection** section with
      columns `Scope` (e.g. CPU family or chip model), `Status` (what
      verified the row, with source tag), and `Default enablement`
      (enabled, or disabled until a named verification happens). The
      per-family table in [`cpu-amd-zen-smn.md`](cpu-amd-zen-smn.md)
      is the reference example.
- [ ] The revision number is bumped, the revision history records the
      transition, and the Status field is set to
      **`Implementation-ready (rev N)`** — this is the canonical
      ready value that implementer and reviewer attestations check
      for.

Implementers and reviewers verify readiness by checking the Status
field at the pinned revision; any remaining `TODO(provenance)` marker
or unresolved blocking open question invalidates the flip.

## Current documents

| Document | Covers | Issue phase | Status |
| --- | --- | --- | --- |
| [`pawnio-interface.md`](pawnio-interface.md) | PawnIO driver/library API, module IOCTL contracts (`IntelMSR`, `RyzenSMU`, `AMDFamily17`, `AMDFamily10`, `LpcIO`), mutex conventions, blob distribution (signed `.bin`), elevation requirement, licensing facts | Phase 1 | Implementation-ready (rev 9) |
| [`cpu-intel-dts-msr.md`](cpu-intel-dts-msr.md) | Intel package digital thermal sensor via MSRs | Phase 1 | Implementation-ready (rev 3) |
| [`cpu-intel-core-dts-msr.md`](cpu-intel-core-dts-msr.md) | Core DTS for listed Nehalem through Broadwell and Silvermont through Tremont models, including exact Haswell-E/Xeon E5 v3 at zero TCC offset. Includes exact Alder Lake S/HX, Alder Lake H/P and PS, and Raptor Lake S/HX and S/HX Refresh hybrid signatures. Rev 9 adds Experimental exact Alder Lake U and PS R-0 `0x000906A4` and Raptor Lake S/HX C-0 `0x000B06F2` with the hybrid flag set, and Raptor Lake S H-0 `0x000B06F5` (P-cores only) with a flag-state gate. It also records the #2700 target dispositions. Single Windows group and package. | #2514, #2700 | Implementation-ready (rev 9) |
| [`cpu-amd-zen-smn.md`](cpu-amd-zen-smn.md) | AMD Zen Tctl/Tdie via SMN thermal controller | Phase 1 | Implementation-ready (rev 5) |
| [`cpu-amd-family-15h-16h-tctl.md`](cpu-amd-family-15h-16h-tctl.md) | Verified Windows control temperature (Tctl) on pre-Zen AMD Family 15h models 00h–0Fh (single-node AM3r2 and C32r1 packages only; dual-node G34r1 is Unsupported), 10h–1Fh, 30h–3Fh (`D18F3xA4`) and 60h–7Fh (SMU `D0F0xBC_xD820_0CA4`), and Family 16h models 00h–0Fh, 30h–3Fh (`D18F3xA4`), from AMD BKDGs, through the signed `AMDFamily10` module. One physical package; identity-register and select-field gates; labelled as a control temperature, not a die temperature. Requires a fifth module blob. | #2511 | Implementation-ready (rev 2) |
| [`cpu-amd-family-10h-14h-tctl.md`](cpu-amd-family-10h-14h-tctl.md) | Windows control temperature (Tctl) from `D18F3xA4` on pre-Zen AMD Family 10h (any model), 11h (any model), 12h (any model) and 14h models 00h–0Fh, from AMD BKDGs, through the same signed `AMDFamily10` module (`ioctl_read_miscctl` only). One physical package; identity-register gate and, on Family 10h only, the select-field check. Family 10h erratum 319 safety gates exclude the DR-B, RB-C2 and HY-D0 revision set and socket F, and require DDR3 evidence on AM2r2/AM3-type packages (that row is Experimental). G34 dual-node parts, Family 13h and multi-package systems are Unsupported. Labelled as a control temperature. | #2512 | Implementation-ready (rev 1) |
| [`cpu-intel-rapl-msr.md`](cpu-intel-rapl-msr.md) | Intel CPU package power via RAPL energy MSRs (`0x606`/`0x611`), unit decode, 32-bit wraparound and wrap-safe gap handling, Silvermont-unit exclusion | Phase 5 | Implementation-ready (rev 4) |
| [`cpu-intel-gracemont-dts-msr.md`](cpu-intel-gracemont-dts-msr.md) | Experimental Windows core DTS for exact non-hybrid Gracemont `0x000B06E0` across Alder Lake-N, Twin Lake and listed Atom x7000 products in one processor group and package | #2514 | Implementation-ready (rev 2) |
| [`cpu-intel-alder-lake-s-h0-dts-msr.md`](cpu-intel-alder-lake-s-h0-dts-msr.md) | Experimental Windows core DTS for the non-hybrid Alder Lake-S 6+0 die, exact signature `0x00090675` with the hybrid flag clear, in one processor group and package. The same signature with the hybrid flag set is disabled. | #2700 | Implementation-ready (rev 1) |
| [`cpu-intel-comet-lake-q0-dts-msr.md`](cpu-intel-comet-lake-q0-dts-msr.md) | Experimental Windows core DTS for exact Comet Lake-S Q0 `0x000A0655` Core desktop and Xeon W-1200 in one processor group and package. The target field is lead-only under ADR 0023. | #2514 | Implementation-ready (rev 1) |
| [`cpu-intel-rocket-lake-dts-msr.md`](cpu-intel-rocket-lake-dts-msr.md) | Experimental Windows core DTS for exact Rocket Lake signature `0x000A0671` in one processor group and package | #2514 | Implementation-ready (rev 1) |
| [`cpu-intel-meteor-lake-dts-msr.md`](cpu-intel-meteor-lake-dts-msr.md) | Experimental Windows core DTS for exact Meteor Lake H, U, U Type4 and PS signature `0x000A06A4` in one processor group and package | #2514 | Implementation-ready (rev 2) |
| [`cpu-intel-lunar-lake-dts-msr.md`](cpu-intel-lunar-lake-dts-msr.md) | Experimental Windows P-core DTS for exact Lunar Lake B0 signature `0x000B06D1` in one processor group and package. LP E-core temperatures are unavailable. | #2514 | Implementation-ready (rev 1) |
| [`cpu-intel-arrow-lake-dts-msr.md`](cpu-intel-arrow-lake-dts-msr.md) | Experimental Windows core DTS for Intel Core Ultra processors with signature `0x000C0662`, keyed by signature, hybrid and core-type mechanism gates (ADR 0031); the five observed SKUs 245K, 265K, 270K Plus, 275HX and 290HX Plus are recorded as evidence identities. One processor group and one package | #2514 | Implementation-ready (rev 3) |
| [`cpu-intel-arrow-lake-mobile-dts-msr.md`](cpu-intel-arrow-lake-mobile-dts-msr.md) | Experimental Windows core DTS for Core Ultra 200H `0x000C0652`, Core Ultra 200U `0x000B0650` and Core Series 3 (Wildcat Lake) `0x000D0651`, including low-power E-cores, in one processor group and package. The target field is lead-only (ADR 0023). Panther Lake stays disabled | #2514 | Implementation-ready (rev 1) |
| [`cpu-intel-raptor-lake-mobile-dts-msr.md`](cpu-intel-raptor-lake-mobile-dts-msr.md) | Experimental Windows core DTS for exact hybrid Raptor Lake H, H Refresh, P and PX J-0 signature `0x000B06A2` in one processor group and package | #2514 | Implementation-ready (rev 2) |
| [`cpu-intel-raptor-lake-u-q0-dts-msr.md`](cpu-intel-raptor-lake-u-q0-dts-msr.md) | Experimental Windows core DTS for exact hybrid Raptor Lake U and U Refresh Q-0 `0x000B06A3` in one processor group and one package | #2514 | Implementation-ready (rev 2) |
| [`cpu-intel-skylake-desktop-ddr3-dts-msr.md`](cpu-intel-skylake-desktop-ddr3-dts-msr.md) | Evidence record for exact Skylake signature `0x000506E3` and ASUS Z170-P D3 DDR3-only hardware, with one processor group and package. Superseded for implementation by the client signature specification | #2514 | Superseded by [`cpu-intel-skylake-client-dts-msr.md`](cpu-intel-skylake-client-dts-msr.md) |
| [`cpu-intel-skylake-mobile-dts-msr.md`](cpu-intel-skylake-mobile-dts-msr.md) | Experimental Windows core DTS for exact Skylake U, U23e and Y signature `0x000406E3` in one processor group and package | #2514 | Implementation-ready (rev 1) |
| [`cpu-intel-skylake-client-dts-msr.md`](cpu-intel-skylake-client-dts-msr.md) | Experimental Windows core DTS for 13 exact signatures of the 6th to 10th generation client processors (Skylake S/H, Kaby Lake, Amber Lake, Whiskey Lake, Coffee Lake, Comet Lake), without a board gate, in one processor group and package. The target field is lead-only (ADR 0023) for the U and Y lines, Skylake H, Kaby Lake G and all of Comet Lake. Skylake S/H only on DDR3 systems, because of an Intel sensor erratum on DDR4 | #2514, #2700 | Implementation-ready (rev 1) |
| [`cpu-intel-kaby-lake-s-dts-msr.md`](cpu-intel-kaby-lake-s-dts-msr.md) | Evidence record for `0x000906E9` on the ASUS STRIX Z270F GAMING LGA1151/Z270 platform with one processor group and package. Superseded for implementation by the client signature specification | #2514 | Superseded by [`cpu-intel-skylake-client-dts-msr.md`](cpu-intel-skylake-client-dts-msr.md) |
| [`cpu-intel-coffee-lake-r0-dts-msr.md`](cpu-intel-coffee-lake-r0-dts-msr.md) | Experimental Windows core DTS for exact Coffee Lake R0 signature `0x000906ED`, including documented S, H and Xeon E overlap, in one processor group and package | #2514 | Implementation-ready (rev 1) |
| [`cpu-intel-ice-lake-d1-dts-msr.md`](cpu-intel-ice-lake-d1-dts-msr.md) | Experimental Windows core DTS for exact Ice Lake-U/Y D1 signature `0x000706E5` in one processor group and package | #2514 | Implementation-ready (rev 1) |
| [`cpu-intel-tiger-lake-b1-dts-msr.md`](cpu-intel-tiger-lake-b1-dts-msr.md) | Experimental Windows core DTS for exact Tiger Lake B1 signature `0x000806C1` in one processor group and package | #2514 | Implementation-ready (rev 1) |
| [`cpu-intel-tiger-lake-h-r0-dts-msr.md`](cpu-intel-tiger-lake-h-r0-dts-msr.md) | Experimental Windows core DTS for exact Tiger Lake-H R0 signature `0x000806D1` in one processor group and package | #2514 | Implementation-ready (rev 1) |
| [`cpu-intel-sapphire-rapids-dts-msr.md`](cpu-intel-sapphire-rapids-dts-msr.md) | Experimental Windows core DTS for exact non-hybrid Sapphire Rapids `0x000806F8` in one package, with one active group or exactly two active groups on Windows 11 x64 | #2514, #2700 | Implementation-ready (rev 2) |
| [`cpu-amd-zen-rapl-msr.md`](cpu-amd-zen-rapl-msr.md) | AMD Zen (17h/19h/1Ah) CPU package power via RAPL energy MSRs (`0xC0010299`/`0xC001029B`), per-model counter widths, width-agnostic modular decode with wrap-safe gap handling, 1Ah 44h domain-semantics open question | Phase 5 | Implementation-ready (rev 4) |
| [`cpu-amd-castle-peak-ccd-smn.md`](cpu-amd-castle-peak-ccd-smn.md) | Experimental CCD temperatures on AMD signature `0x00830F10` and sTRX4 package field with one physical package via the signed Windows RyzenSMU read interface. Eight fixed slots with independent validity. | #2515 | Implementation-ready (rev 2) |
| [`cpu-amd-genoa-b1-ccd-smn.md`](cpu-amd-genoa-b1-ccd-smn.md) | Experimental Windows CCD temperatures on exact Genoa B1 `0x00A10F11` and SP5 package field 4 with one active physical package, through signed RyzenSMU. Twelve fixed positions with independent validity. | #2702 | Implementation-ready (rev 1) |
| [`cpu-amd-storm-peak-ccd-smn.md`](cpu-amd-storm-peak-ccd-smn.md) | Experimental Windows CCD temperatures on exact Storm Peak `0x00A10F81` (Threadripper 7000 and PRO 7000 WX-Series) with one physical package; the observed package field 8 is evidence, not a gate, through signed RyzenSMU. Twelve fixed positions with independent validity. Also ranks and dispositions every #2702 target: Zen 2 to Zen 5 APUs and mobile parts are Unsupported, other steppings, Zen and Zen+ desktop, other Threadripper and single-package EPYC dies are Deferred, and multi-package EPYC stays Unsupported. | #2702 | Implementation-ready (rev 1) |
| [`cpu-amd-dragon-range-ccd-smn.md`](cpu-amd-dragon-range-ccd-smn.md) | Experimental Windows CCD temperatures on exact AMD signature `0x00A60F12` and FL1 package field 1, with one physical package and two fixed slots via signed RyzenSMU | #2515 | Implementation-ready (rev 1) |
| [`cpu-amd-fire-range-ccd-smn.md`](cpu-amd-fire-range-ccd-smn.md) | Experimental Windows CCD temperatures on exact AMD signature `0x00B40F40` and FL1 package field 1, with one physical package and two fixed slots via signed RyzenSMU. The AM5 package of the same signature stays in the Granite Ridge document. | #2702 | Implementation-ready (rev 1) |
| [`cpu-amd-granite-ridge-ccd-smn.md`](cpu-amd-granite-ridge-ccd-smn.md) | Experimental CCD temperatures on AMD signature `0x00B40F40` with one AM5 package via the signed Windows RyzenSMU read interface. Two fixed slots with independent validity. | #2515 | Implementation-ready (rev 1) |
| [`cpu-amd-matisse-ccd-smn.md`](cpu-amd-matisse-ccd-smn.md) | Experimental CCD temperatures on exact AMD signature `0x00870F10` (Matisse B0) with one AM4 package via the signed Windows RyzenSMU read interface. Two fixed slots with independent validity. | #2515 | Implementation-ready (rev 1) |
| [`cpu-amd-raphael-ccd-smn.md`](cpu-amd-raphael-ccd-smn.md) | Experimental CCD temperatures on exact AMD signature `0x00A60F12` (Raphael) with one AM5 package via the signed Windows RyzenSMU read interface, with two slots checked individually for validity | #2515 | Implementation-ready (rev 1) |
| [`cpu-amd-vermeer-ccd-smn.md`](cpu-amd-vermeer-ccd-smn.md) | Experimental CCD temperatures on AMD family 19h model 21h (Vermeer) with one AM4 package via the existing Windows RyzenSMU transport, keyed by die, package field and per-slot validity bit (ADR 0031); Ryzen 7 5800X, Ryzen 9 5900X and 5950X B0 are recorded as evidence identities | #2515 | Implementation-ready (rev 5) |
| [`memory-ddr5-odroid-h4-spd5118.md`](memory-ddr5-odroid-h4-spd5118.md) | Experimental DDR5 DIMM temperature for the exact ODROID-H4 firmware, Samsung module, and already bound Intel SMBus endpoint. Its inventory completion contract, adopted by the other Linux DDR5 routes, lists the accepted dmidecode preamble lines; rev 4 adds the newer-SMBIOS notice pair. Rev 5 defines the Type 17 `Size` renderings its inventory rule reads: `No Module Installed` a known empty slot, a positive integer with `kB`/`MB`/`GB`/`TB` (dmidecode through 3.6) or `KiB`/`MiB`/`GiB`/`TiB` (3.7 and later) populated, everything else incomplete, and 8 GiB compared in bytes, lead-only | #2526, #3029, #3034 | Implementation-ready (rev 5) |
| [`memory-ddr5-protectli-vp2430-spd5118.md`](memory-ddr5-protectli-vp2430-spd5118.md) | Experimental DDR5 DIMM temperature for Protectli VP2430 physical DIMM1 with complete inventory and an already bound native Linux SPD5118 endpoint. Rev 3 defines the Type 17 `Size` renderings its inventory gate reads: a positive integer with `kB`/`MB`/`GB`/`TB` (dmidecode through 3.6) or `KiB`/`MiB`/`GiB`/`TiB` (3.7 and later) is populated with nonzero capacity, and `No Module Installed`, `Unknown` and every other value fail the gate, lead-only | #2526, #3034 | Implementation-ready (rev 3) |
| [`memory-ddr5-sole-module-spd5118.md`](memory-ddr5-sole-module-spd5118.md) | Experimental Linux DDR5 DIMM temperature when a complete inventory reports exactly one populated DDR5 module and exactly one SPD5118 client exists, attributed by confirming the hub's SPD serial and part against that sole Type 17 record (ADR 0031 re-scope of the ODROID-H4 gates). Revision 2 defines the unreported Device Locator and Bank Locator values (`Not Specified`, `<BAD INDEX>`, empty) from the dmidecode 3.5 rendering, lead-only. Revision 3 defines the Type 17 `Size` renderings: `No Module Installed` empty, a positive integer with `kB`/`MB`/`GB`/`TB` (dmidecode before 3.7) or `KiB`/`MiB`/`GiB`/`TiB` (3.7 and later) sized, everything else unknown, lead-only. | #2701, #3034 | Implementation-ready (rev 3) |
| [`superio-access.md`](superio-access.md) | Phase 2 raw Super I/O chip-id diagnostic: config port pairs, Nuvoton/ITE enter/exit, chip-id registers, absent-id classification, ISA mutex. Rev 4 adds a read-only safety amendment: on slot 1 (`0x4E`/`0x4F`) the ITE configuration-mode exit write is withheld for raw IDs `0x8733` (IT8792E/IT8795E), `0x8790` (IT8790E), `0x8695` (IT87952E) and `0x8883` (IT8792E re-enter report) because exiting has caused LPC errors/hangs on Gigabyte two-chip boards; the withhold rests on lead-only facts (ADR 0023) carried in an Experimental scope row, while the raw chip-id row keeps its rev 3 status. Also pins the IT8728F pages and records that register `0x02` bit 0 is a reset that is never written. Rev 5 (#2821) adds the sampling-path rediscovery cadence, product policy for every Super I/O motherboard sampling path. Discovery failures are classed as eligible or not eligible for rediscovery. After an eligible failure the backoff is `min(2 s × 2^(n−1), 30 s)`, and a not-eligible failure starts no further attempt from the same sampler. A rediscovery never runs inside a sample transaction, and none runs while a path is cached. Rev 6 makes an access-denied ISA mutex eligible for rediscovery, because the denial ends when the program that created the mutex exits. | Phase 2, #2821 | Implementation-ready (rev 6) |
| [`memory-ddr4-linux-jc42.md`](memory-ddr4-linux-jc42.md) | Linux DDR4 EE1004 and jc42 transport evidence, binary SMBIOS completion requirements, unresolved active firmware slot attribution, and the Protectli VP2420 single-slot assessment | #2526, #2701 | Draft — not implementation-ready |
| [`superio-nuvoton-nct67xx.md`](superio-nuvoton-nct67xx.md) | Nuvoton NCT67xx/NCT679x hardware-monitor map for motherboard temperatures and fan RPM. Rev 9 is implementation-ready for Verified `0xD802` / `NCT6799D` (with Experimental sub-scopes for its seventh RPM pair `0xCE`/`0xCF` and bank 4 `0x96`), Experimental exact raw `0xD421` / NCT6796D / NCT6796D-E (S1-backed, now with the S1 seventh pair), lead-only (ADR 0023) Experimental rows for NCT6779D (`0xC560`-`0xC567`), NCT6791D `0xC803`, NCT6792D `0xC911`/`0xC913`, NCT6793D `0xD121`, NCT6795D `0xD352`, NCT6796D `0xD423`, NCT6798D `0xD429`/`0xD42B`, `0xD42A` (NCT6796D-R / NCT5585D, now all six `0x90`-`0x95`), NCT6797D `0xD451`, NCT6796D-S `0xD801`, and NCT6701D `0xD806`, and Experimental unrecognized versions of the eight `0xFFF8`-masked family ranges with the most conservative named-member profile and a family label. All use normal-HM discovery, bank 4 byte temperatures (`0x90`-`0x95`, plus `0x96` on the `0xD428`/`0xD800`-kind rows listed for it), and the direct RPM pairs populated per profile, with a read-only `CR28` bit 4 I/O-space-lock gate on the exact `0xD421` profile (S1 p. 376, added in rev 9), NCT6791D-and-later lead-only rows, and range members, and a -55 to +125 degrees C plausibility filter on every byte temperature including Verified `0xD802`. Rev 9 also requires position-keyed consumers to report an unavailable input as an explicit slot. No lead-only row, range member, or the D421 path has a hardware dump; read-only HM, count-based RPM, `CR64/65` fallback, voltages, PWM, and lock clearing remain disabled or out of scope. Rev 10 adopts the shared rediscovery cadence: an unconfirmed configuration exit is eligible for rediscovery, and value refusals are not. | Phase 3, #2821 | Implementation-ready (rev 10) |
| [`memory-ddr5-spd5118-type17.md`](memory-ddr5-spd5118-type17.md) | General Linux DDR5 SPD5118 DIMM attribution for two or more modules with unresolved Type 17 producer encoding; adopts the ODROID-H4 rev 4 inventory completion contract and hands the single-module case to the sole-module specification | #2526, #2701 | Draft — not implementation-ready |
| [`superio-ite-it86xx-it87xx.md`](superio-ite-it86xx-it87xx.md) | ITE Environment Controller discovery and read-only motherboard temperatures. Rev 2 is implementation-ready only for exact raw chip ID `0x8728` / IT8728F/EX generic `TMPIN1`-`TMPIN3`, enabled as Experimental pending a user-submitted hardware dump. It requires an explicit post-exit EC index/data-port authorization read before caching the PawnIO path. Rev 3 adopts the shared rediscovery cadence: a failed exit or port proof is eligible for rediscovery. | Phase 4, #2821 | Implementation-ready (rev 3) |
| [`superio-ite-it8728f-ex-ga-b75m-d3h-fans.md`](superio-ite-it8728f-ex-ga-b75m-d3h-fans.md) | Experimental FAN1–3 through primary PawnIO LPC on raw `0x8728` with `CR22[3:0]=0x1` (IT8728F DX or EX), keyed by chip, version code, active EC, pin routing and channel enables (ADR 0031). DX coverage is lead-only (ADR 0023). The GA-B75M-D3H factory IT8728F/EX population is recorded as the best-evidenced member for FAN1–2. Rev 3 re-pins the shared rediscovery cadence. Rev 4 adds FAN3 with the `CR27[7]` routing gate, EC `0x13` bit 6 and the EC `0x0F`/`0x1A` count pair; an unreadable `CR27` excludes only FAN3. It also records the AX–CX code `0x0` disposition: not widened. | #2518, #2695, #2821 | Implementation-ready (rev 4) |
| [`superio-ite-b75m-d3h-linux-hwmon.md`](superio-ite-b75m-d3h-linux-hwmon.md) | Gigabyte GA-B75M-D3H IT8728 Linux fan evidence and read-to-clear alarm refresh limit | #2518 | Draft — not implementation-ready |
| [`superio-ite-ga-h61m-ds2-fan-evidence.md`](superio-ite-ga-h61m-ds2-fan-evidence.md) | Gigabyte GA-H61M-DS2 F9 FAN1–2 firmware evidence, unresolved DX/EX attribution, and LPC ownership limits | #2518 | Draft — not implementation-ready |
| [`superio-ite-it8721f-coreboot-ownership.md`](superio-ite-it8721f-coreboot-ownership.md) | ASUS Crosshair V Formula-Z Coreboot IT8721F configuration-port ownership evidence before chip-ID detection, which keeps the primary expansion IT8721F DX row disabled | #2518, #2695 | Draft — not implementation-ready |
| [`superio-ite-primary-lpc-expansion.md`](superio-ite-primary-lpc-expansion.md) | Experimental temperatures and fans on exact IT8620E and IT8628E, fan readback on IT8716F D-version inputs with firmware-enabled 16-bit mode, and FAN2–3 on IT8772E FX. Rev 7 adds bank-guarded TMPIN1–3 and FAN1–3 on exact IT8686E, IT8688E and IT8689E. That profile reads bank 0 below index `0x80` and never writes the bank selector. It requires the bank field clear before and after each sample and reads every value twice. Rev 7 also adds a runtime gate table and a disposition for every #2698 target. Rev 8 adds FAN1–3 on exact IT8718F inputs with firmware-enabled 16-bit mode, with register fields from ITE datasheets. It records the IT8721F DX (`CR22[3:0]=0x3`) fan fields but keeps that row disabled, because its `CR07` writes would share the configuration pair with firmware AML. It also gives every #2695 target a disposition. Primary LPC slot only. The separate IT8728F specification owns IT8728F FAN1–3. Rev 9 adopts the shared rediscovery cadence. On the banked profile, a non-zero or unreadable EC `0x06` at discovery is eligible for rediscovery, because other EC users change the bank transiently. Rev 10 points the IT8728F rows to the separate specification, which now owns IT8728F FAN1–3. | #2517, #2518, #2695, #2698, #2821 | Implementation-ready (rev 10) |
| [`superio-ite-b850m-wifi6e-ice-linux-wmi.md`](superio-ite-b850m-wifi6e-ice-linux-wmi.md) | Experimental primary IT8696E temperatures through the already-bound Linux WMI hwmon endpoint on Gigabyte B850M AORUS ELITE WIFI6E ICE. | #2517 | Implementation-ready (rev 2) |
| [`superio-ite-lattepanda-sigma-linux-ec.md`](superio-ite-lattepanda-sigma-linux-ec.md) | LattePanda Sigma native Linux EC temperature and RPM evidence with unresolved boot ACPI EC arbitration | #2517 | Draft — not implementation-ready |
| [`superio-nuvoton-nct6687-linux-hwmon.md`](superio-nuvoton-nct6687-linux-hwmon.md) | Experimental Linux hwmon readings through the bound native NCT6687D-family endpoint on MSI PRO B850-P WIFI (temperatures and fans), MAG B850M MORTAR WIFI (SYS_FAN1), MPG X870E CARBON WIFI (one diode temperature and fan inputs 1 and 2), and MAG B850 TOMAHAWK MAX WIFI (one diode temperature and fan input 1). Board identity selects the EC channel assignment (ADR 0031). | #2520 | Implementation-ready (rev 6) |
| [`ec-asus-crosshair-viii-linux-hwmon.md`](ec-asus-crosshair-viii-linux-hwmon.md) | Experimental Linux EC-only readings through the bound in-tree `asus-ec-sensors` endpoint on ROG CROSSHAIR VIII HERO, HERO (WI-FI) and FORMULA: Chipset and VRM temperatures, `T_SENSOR`, `W_IN` and `W_OUT` temperatures, and `CPU_OPT` and `PCH_FAN` RPM. Board identity selects the EC map and firmware mutex (ADR 0031). The map, lock and kernel read path are lead-only (ADR 0023). Other ASUS boards, the EC CPU and Motherboard readings, `W_FLOW` and Windows are deferred. Revision 2 lets a pass start 900 ms after the previous pass start, because the driver serves reads within its one-second refresh interval from its cache (lead-only). | #2524, #3028 | Implementation-ready (rev 2) |
| [`cooler-nzxt-kraken-x42-x72.md`](cooler-nzxt-kraken-x42-x72.md) | Experimental Linux coolant temperature, fan RPM and pump RPM through the already bound `nzxt-kraken2` hwmon endpoint on USB `1E71:170E` (Kraken X42/X52/X62/X72), keyed by USB identity, bound driver, hwmon kind and channel labels (ADR 0031). No host-to-device transaction occurs on this path. Protocol and driver facts are lead-only (ADR 0023). Linux `hidraw` access stays Unsupported. A Windows read is a Disabled candidate of the draft Kraken Windows HID specification; later Kraken generations and GRID+ V3 are dispositioned in the document. Values left over from before a system suspend are withheld after resume. | #2527 | Implementation-ready (rev 4) |
| [`cooler-nzxt-kraken-x53-z53-linux-hwmon.md`](cooler-nzxt-kraken-x53-z53-linux-hwmon.md) | Experimental Linux coolant temperature, pump RPM and, where present, fan RPM through the already bound `nzxt-kraken3` hwmon endpoint (HID driver `nzxt_kraken3`), keyed by USB identity, bound driver, hwmon name and channel labels (ADR 0031). Stream group Kraken X53/X63/X73 (`1E71:2007`, `2014`, hwmon `x53`): values come from unsolicited status reports and a read causes no device traffic. Query group Z53/Z63/Z73 (`3008`), 2023 (`300E`), 2023 Elite (`300C`) and 2024 Elite (`3012`): a read of data older than two seconds makes the kernel driver send one status request; stop rules and a 10 s per-sample deadline limit a sample to one request without other readers and two with them. Records the commands the kernel sends at bind and reset-resume, kernel availability (v6.9, v6.10, v7.3), coexistence and the reused Kraken X42–X72 rev 2 resume rule. Protocol and driver facts are lead-only (ADR 0023). PWM, curves, LCD, `hidraw`, Kraken 2024 Plus and the `nzxt-smart2` Smart Device V2 family (two blockers: unbounded first-read wait, no staleness check) stay Unsupported. Windows is covered by the [Kraken 2023 Elite specification](cooler-nzxt-kraken-2023-elite-windows-hid.md) for `1E71:300C` and, not enabled, by the [Kraken Windows HID draft](cooler-nzxt-kraken-windows-hid.md). | #2527 | Implementation-ready (rev 3) |
| [`cooler-nzxt-kraken-2023-elite-windows-hid.md`](cooler-nzxt-kraken-2023-elite-windows-hid.md) | Experimental Windows coolant temperature, pump RPM and fan RPM for the NZXT Kraken 2023 Elite (`1E71:300C`) through a passive, shared read-only open of its vendor-defined HID collection (usage page `0xFF00`, usage `0x0001`, interface `MI_01`). The application sends nothing; it decodes the `0x75` status responses (variant byte `0x02`) that another program's requests produce, in practice NZXT CAM, so readings exist only while such a program polls and are Unavailable after 3 s of working time (sleep excluded) without an accepted report, judged from the time each read was issued. A 3 s release rule and a 30 s retry delay limit how long the handle is held when nothing polls. Collection layout, report variant, coexistence with CAM 4.76.9 and a value cross-check come from maintainer-collected local evidence; byte meanings are lead-only (ADR 0023). Duty is decoded but not published. Output and feature reports, Get_Report, flush, write access, the WinUSB `MI_00` interface and non-Kraken NZXT identities on Windows stay Unsupported. The other Kraken generations are Disabled candidates of the [Kraken Windows HID draft](cooler-nzxt-kraken-windows-hid.md). | #2527 | Implementation-ready (rev 2) |
| [`fan-controller-arctic-linux-hwmon.md`](fan-controller-arctic-linux-hwmon.md) | Experimental Linux fan RPM of the ten channels of the ARCTIC Fan Controller through the already bound `arctic_fan` hwmon endpoint on USB `3904:F001`, keyed by USB identity, bound driver, hwmon kind and channel set (ADR 0031). No host-to-device transaction occurs on this path. The driver facts are lead-only (ADR 0023); identity, cadence and encoding come from the ARCTIC-authored kernel documentation and the ARCTIC manual. Reuses the Kraken resume and first-observation rule and adds a 1.5 s stop rule, a 3 s per-sample deadline and one outstanding off-UI sample per endpoint for reads waiting behind other processes' `pwmN` writes. `pwmN` and `hidraw` stay Unsupported. Windows is covered by the passive Windows HID specification. Ranks and dispositions every #2530 target: Corsair Commander Pro and Core, Razer PWM PC Fan Controller and AeroCool P7-H1 are follow-ups; Heatmaster and T-Balancer are Unsupported because detection writes to generic USB-serial identities. | #2530 | Implementation-ready (rev 2) |
| [`cooler-aquacomputer-linux-hwmon.md`](cooler-aquacomputer-linux-hwmon.md) | Experimental Linux temperatures, pump and fan RPM and coolant flow through the already bound `aquacomputer_d5next` hwmon endpoint on the USB `0C70` identities whose devices push their status report: D5 NEXT `F00E`, QUADRO `F00D`, OCTO `F011`, high flow NEXT `F012` and farbwerk 360 `F010`. Keyed by USB identity, bound driver, hwmon kind and channel labels (ADR 0031). Reads are served from the driver's cache, so no host-to-device transaction occurs. Flow is in deciliters per hour and never treated as RPM. Software sensors, power, voltage, current, water-quality readings and the device-querying `pwmN`, `tempN_offset` and `fanN_pulses` attributes are not read. Driver and protocol facts are lead-only (ADR 0023). The Kraken resume rule is reused. aquastream XT, the MPS family and poweradjust 3 stay Unsupported because each read queries the device; farbwerk stays Unsupported because its inputs can be resistance or voltage; aquaero, aquastream ULTIMATE and LEAKSHIELD are Deferred. Windows is covered by the passive Windows HID specification. | #2528 | Implementation-ready (rev 2) |
| [`cooling-devices-passive-windows-hid.md`](cooling-devices-passive-windows-hid.md) | Experimental Windows temperatures, pump and fan RPM and coolant flow of Aqua Computer D5 NEXT, QUADRO, OCTO, high flow NEXT and farbwerk 360, and fan RPM of the ARCTIC Fan Controller, through a passive, shared read-only HID read. The devices push their reports, so the application sends nothing. The Aqua Computer layout is lead-only (ADR 0023). aquasuite's access mode is an open question | #2528, #2530 | Implementation-ready (rev 1) |
| [`cooler-asus-ryujin-gigabyte-waterforce-linux-hwmon.md`](cooler-asus-ryujin-gigabyte-waterforce-linux-hwmon.md) | Experimental Linux coolant temperature, pump RPM and fan RPM through two already bound hwmon endpoints, keyed by USB identity, bound driver, hwmon kind and channel labels (ADR 0031): `rog_ryujin` on ASUS ROG Ryujin `0B05:1988` (RYUJIN II layout; the four controller fans in a separate row) and `0B05:1BCB`, `1ADE`, `1ADA`, `1AA2` (RYUJIN III layout), and `waterforce` on Gigabyte AORUS Waterforce X `1044:7A4D`. Each read past a short driver cache (1.5 s Ryujin, 2 s Waterforce) makes the kernel driver send a refresh: on Ryujin the cooler status and cooler duty queries, plus the controller speed and controller duty queries on `0B05:1988`; on Waterforce one status query. The application never writes `pwmN`. Protocol and driver facts are lead-only (ADR 0023). The Kraken rev 2 resume and first-observation rule applies. Duty, LCD, lighting, debugfs, `hidraw` and Windows stay out of scope or Unsupported; every Ryujin and Waterforce identity found is ranked by Linux installed base and dispositioned. | #2510 (untracked group) | Implementation-ready (rev 1) |
| [`superio-nuvoton-nct6686-asrock-linux-hwmon.md`](superio-nuvoton-nct6686-asrock-linux-hwmon.md) | Experimental Linux hwmon readings through the bound native `nct6686` endpoint on two board profiles: ASRock B650 Steel Legend WiFi (`Thermistor 14` and `Thermistor 15` on `temp1`/`temp2`, fan inputs 1–6) and, from rev 2, ASRock AMD BC-250 (`Thermistor 14` and `Thermistor 15` on `temp2`/`temp3` after the AMD TSI source, fan inputs 1–5). Board identity selects the EC channel assignment and the audited non-Intel input refresh (ADR 0031). Customer admission, endpoint and refresh facts are lead-only (ADR 0023). | #2696 | Implementation-ready (rev 2) |
| [`superio-nuvoton-nct6775-nct6776-nct610x.md`](superio-nuvoton-nct6775-nct6776-nct610x.md) | Early Nuvoton parts with six source-selected temperature slots. Experimental NCT6776F/NCT6776D raw `0xC330`-`0xC337` SYSTIN/CPUTIN/AUXTIN and five direct RPM fans, all from the vendor datasheet, behind `CR26` LOCKREG, LDN B, aligned-base, vendor-ID, monitoring-start, per-slot source/STOP and per-fan pin-routing gates, with a `0x00A4` stopped-fan floor. Lead-only (ADR 0023) Experimental NCT6775F/NCT6771F `0xB470`-`0xB477` temperatures. NCT6775-family fans, PECI and other non-diode slot sources, and every NCT6102D/NCT6104D/NCT6106D ID (datasheet `0x1061` conflicts with lead `0xC452`) stay disabled. No `CR28` lock gate; read-to-clear status registers listed. Rev 2 adopts the shared rediscovery cadence: an unconfirmed exit and an HM vendor-ID port failure are eligible for rediscovery. | #2521, #2821 | Implementation-ready (rev 2) |
| [`psu-corsair-hxi-rmi-linux-hwmon.md`](psu-corsair-hxi-rmi-linux-hwmon.md) | Experimental Linux PSU telemetry through the already bound `corsair-psu` hwmon endpoint on 15 Corsair HXi/RMi USB identities (`1B1C`), keyed by USB identity, bound driver, hwmon kind `corsairpsu` and channel labels (ADR 0031): VRM and case temperatures, fan RPM (0 RPM is Inactive), AC input voltage and total DC output power, plus a separate rail row for +12 V, +5 V and +3.3 V voltage, current and power. Every read is a live PSU query issued by the kernel driver; the rail row also causes the driver's rail-selection write, the only write on the path. Protocol facts are lead-only (ADR 0023). Input current, derived input power and efficiency, `hidraw`, Windows direct HID (iCUE arbitration unknown), AXi and Corsair Link controller PSUs stay Unsupported. | #2531 | Implementation-ready (rev 1) |
| [`fan-controller-corsair-commander-pro-linux-hwmon.md`](fan-controller-corsair-commander-pro-linux-hwmon.md) | Experimental Linux readings through the already bound `corsair-cpro` hwmon endpoint on the Corsair Commander PRO and the Obsidian 1000D controller (USB `1B1C:0C10`, `1B1C:1D00`), keyed by USB identity, bound driver, hwmon kind `corsaircpro`, attribute set and fan labels (ADR 0031): four probe temperatures and six fan RPM channels for the headers the device detected at power-on (0 RPM is Inactive), plus a separate row for the 12 V, 5 V and 3.3 V SATA input voltages. Every read is a live device query issued by the kernel driver, with a 300 ms timeout, a per-sample timeout and 1.5 s time limit, and no resume hold because nothing is cached. Replies carry no request echo, so a concurrent `hidraw` user (OpenRGB, liquidctl commands) can switch replies; that residual is accepted. A kernel-release safety gate (6.9 or later) excludes drivers that let such a reply overwrite the outgoing request. Protocol facts are lead-only (ADR 0023). `pwmN`, `fanN_target`, `hidraw`, Windows direct HID (iCUE arbitration unknown) and the Lighting Node devices stay Unsupported. | #2530 | Implementation-ready (rev 1) |
| [`superio-fintek-f71882-f71889.md`](superio-fintek-f71882-f71889.md) | Experimental Fintek temperatures and fan RPM through PawnIO `LpcIO` on exact raw IDs `0x0541` (F71882: TEMP1–3, FAN1–4) and `0x0723` (F71889: TEMP1–3, FAN1–3), all from the vendor datasheets. Gates: chip ID, `CR23/24` vendor ID, `CR25` HM power-down, LDN 4 active, a base whose low bits are `000b` or `101b`, the F71889 HM vendor ID, HM start and power-down bits, per-input diode-open, TEMP1 source select and per-fan pin routing. The HM index/data port derivation is lead-only (ADR 0023). F71882 bytes above `0x7D` are withheld because their encoding is not stated. No HM register clears on read; write-1-to-clear registers are never read. Every #2522 target has a ranked disposition; F71869, F71889A, F71868A and F71858 are recorded candidates. Rev 2 adopts the shared rediscovery cadence: an unconfirmed exit and an F71889 HM vendor-ID port failure are eligible for rediscovery. | #2522, #2821 | Implementation-ready (rev 2) |
| [`bmc-ipmi-system-interface.md`](bmc-ipmi-system-interface.md) | Experimental local BMC temperatures and fan RPM through the operating system's IPMI driver. On Windows the path is the in-box `Microsoft_IPMI.RequestResponse` WMI method, called from the LocalSystem sensor service. On Linux it is the `ipmi_devintf` node, with ioctl ABI facts that are lead-only (ADR 0023). Only Get Device ID, Get SDR Repository Info, Get SDR at offset 0 without a reservation, and Get Sensor Reading are sent. Readings come only from threshold-based, linear Full Sensor Records owned by the BMC at LUN 0, with temperature in °C, °F or K and fans in RPM. Records use the S1 conversion, the reading-unavailable and scanning-disabled flags, a 5-second request bound, a 2-second pass interval and a discovery backoff. Compact, discrete, linearized and OEM records, other sensor types and owners, the Windows IPMI Provider classes, direct KCS access, reservations, OEM commands, the SEL and every control command are dispositioned as Unsupported, Deferred or excluded. | #2525 | Implementation-ready (rev 1) |
| [`superio-nuvoton-nct6796d-supply-voltages.md`](superio-nuvoton-nct6796d-supply-voltages.md) | Experimental Windows voltages of the four Super I/O supply pins with an integrated one-half divider (`AVSB`, `3VCC`, `3VSB`, `VBAT`) on exact raw ID `0xD421` (NCT6796D/-E), all from the vendor datasheet. Bank 4 `0x82`, `0x83`, `0x87` and `0x88` are read in the same cached-path sample transaction, after the existing `0xD421` temperature and fan reads, never inside discovery. The read is gated on bank 0 `0x40` `START`/`INT_Clear` and, for `VBAT`, `0x5D` `EN_VBAT_MNT`. Decode is raw × 16 mV with `0x00`/`0xFF` unavailable. Revision 2 publishes each voltage only after its gates have been observed satisfied for at least 704 ms across samples, which reduces the risk of publishing a `VBAT` byte not yet updated after an observed battery-monitor enable, including at sampler start; it is not a guarantee, because the datasheet gives the 352 ms monitor cycle only as an example. A toggle or a short suspend and resume that a read-only sampler cannot observe remains a non-blocking Open question. Values are chip-pin voltages labelled with the pin mnemonic, never a motherboard rail name. Board-scaled inputs (`CPUVCORE`, `VIN0`–`VIN8`), `VTT` and every other chip or Linux hwmon route stay disabled. Records the voltage model the implementation needs and a disposition for every #2534 target. | #2534 | Implementation-ready (rev 2) |
| [`superio-winbond-w83627dhg.md`](superio-winbond-w83627dhg.md) | Experimental legacy Winbond W836xx temperatures and fan RPM through PawnIO `LpcIO`, all from vendor datasheets. Raw IDs `0xA020`–`0xA02F` (W83627DHG): SYSTIN, CPUTIN, AUXTIN and fans 1–5. Raw IDs `0xB070`–`0xB07F`, which W83627DHG-P and W83527HG share: SYSTIN, CPUTIN and fans 1, 2 and 4 only, because the ID cannot tell the parts apart. Gates: `CR26` LOCKREG, `CR22`/`CR23` power, LDN B active, an 8-byte-aligned base, HM vendor ID, Start/INT_Clear, per-input PECI source, `0x7C` MNTEMP, STOP and OVT# interrupt-mode bits, and per-fan pin routing. Fan RPM uses the firmware-selected divisor, and a saturated count is unavailable. Bank-select writes keep the BEEP bits and are restored. Interrupt status registers are read-to-clear and are never read. Every #2523 target is ranked: W83627HF, W83627THF and W83627EHF are deferred; W83667HG, W83667HG-B and W83687THF are Unsupported. | #2523 | Implementation-ready (rev 1) |
| [`superio-nuvoton-nct6793d-supply-voltages.md`](superio-nuvoton-nct6793d-supply-voltages.md) | Experimental Windows voltages of three Super I/O supply pins with an integrated one-half divider (`AVSB`, `3VCC`, `3VSB`) on exact raw ID `0xD121` (NCT6793D), all from the NCT6793D datasheet Revision 1.0. Bank 4 `0x82`, `0x83` and `0x87` are read in the cached-path sample transaction after the existing `0xD121` temperature and fan reads, never inside discovery, gated on bank 0 `0x40` `START`/`INT_Clear`. Decode is raw × 16 mV with `0x00`/`0xFF` unavailable. The datasheet states no monitor cycle time, so the NCT6796D 704 ms rule is not reused: the first sample of each monitor run is withheld, with no time bound, and `VBAT` stays disabled because its post-enable update delay has no stated duration. Values are chip-pin voltages labelled with the pin mnemonic, never a motherboard rail name. Records that no vendor datasheet could be retrieved for NCT6798D, NCT6799D, NCT6797D or NCT6795D, ranks every profiled Nuvoton part by estimated installed base with a disposition, and carries every other #2534 disposition unchanged. | #2534 | Implementation-ready (rev 1) |
| [`gpu-amd-adl-pmlog-windows.md`](gpu-amd-adl-pmlog-windows.md) | Experimental Windows readings of discrete AMD GPUs from one ADL PMLog snapshot per adapter and cycle: board power (ASIC power, labelled separately, only where board power is not supported), fan RPM and percent, hotspot and memory temperature, and core voltage with the Overdrive 5 query as the source for older GPUs. The units of the board-power and memory-temperature entries are lead-only (ADR 0023) | #2978, #2979, #2981, #2983 | Implementation-ready (rev 2) |
| [`gpu-nvidia-nvml.md`](gpu-nvidia-nvml.md) | Experimental NVIDIA GPU power and per-fan percent on Windows and Linux through the driver-installed NVML, all from the vendor header. NVML is the only fan source on Windows, replacing NVAPI. Fan RPM, hotspot and core voltage are Unsupported | #2978, #2979, #2983 | Implementation-ready (rev 3) |
| [`gpu-intel-igcl-windows.md`](gpu-intel-igcl-windows.md) | Experimental Windows GPU and memory temperature, card or GPU chip power, fan RPM and GPU voltage of discrete Intel GPUs through the driver-installed IGCL telemetry call, all from the vendor header. Integrated GPUs stay Unsupported | #2984, #2978, #2979, #2983 | Implementation-ready (rev 2) |
| [`cpu-temperature-linux-hwmon.md`](cpu-temperature-linux-hwmon.md) | Experimental Linux CPU package temperature (and Intel core temperatures) through the already bound `coretemp` or `k10temp` hwmon endpoint, keyed by hwmon name and channel label (ADR 0031). Kernels before v7.4 cannot signal an invalid Intel reading. CCD channels stay in the Vermeer draft | Linux CPU temperature (parent #2510) | Implementation-ready (rev 1) |
| [`gpu-linux-hwmon.md`](gpu-linux-hwmon.md) | Experimental Linux power, fan, temperatures and voltage of discrete AMD and Intel GPUs through the already bound `amdgpu`, `i915` or `xe` hwmon endpoint, read only while the GPU's runtime status is `active`, or `unsupported` (runtime power management disabled). AMD power is SoC power, not board power | #2978, #2979, #2981, #2984, #2983 | Implementation-ready (rev 2) |
| [`pc-hp-business-wmi-windows.md`](pc-hp-business-wmi-windows.md) | Experimental Windows temperatures and fan RPM of HP business desktops, workstations and notebooks from the properties of the HP BIOS WMI sensor class, documented by HP. No method is called. The numeric codes are lead-only (ADR 0023). Also records why MSI notebooks stay disabled and HP consumer, OMEN and Victus notebooks stay Unsupported | #2510 (untracked group) | Implementation-ready (rev 2) |
| [`pc-dell-wmi-windows.md`](pc-dell-wmi-windows.md) | Experimental Windows temperatures and fan RPM of Alienware, Dell G-Series and many newer Dell notebooks through two Dell firmware WMI classes, limited to a closed list of read operations. All interface facts are lead-only (ADR 0023). No Windows observation was found for the notebook route | #2510 (untracked group) | Implementation-ready (rev 1) |
| [`pc-lenovo-gaming-wmi-windows.md`](pc-lenovo-gaming-wmi-windows.md) | Experimental Windows fan RPM and CPU and GPU temperature of Lenovo Legion, LOQ and related notebooks through firmware WMI read methods: one selected by the firmware's capability data and, for older models without it, two selected by the firmware's fan table. All interface facts are lead-only (ADR 0023) | #2510 (untracked group) | Implementation-ready (rev 2) |
| [`pc-asus-notebook-atk-windows.md`](pc-asus-notebook-atk-windows.md) | Experimental Windows fan RPM and CPU and GPU temperature of ASUS notebooks through the read method of the ASUS driver that is already installed, limited to five device IDs and gated by the firmware's presence bit. All interface facts are lead-only (ADR 0023); the two temperature IDs rest on one source | #2510 (untracked group) | Implementation-ready (rev 1) |


The Nuvoton Phase 3 document is implementation-ready only for the scoped
`0xD802` / `NCT6799D` Verified path (whose seventh RPM pair and bank 4
`0x96` reads are Experimental sub-scopes), the exact `0xD421` / NCT6796D /
NCT6796D-E Experimental path, the lead-only Experimental chip-id rows
listed above, and the Experimental unrecognized-version range profiles;
the lead-only rows and range profiles rest on copyleft leads tagged
`lead-only (copyleft)` under ADR 0023 and can graduate to Verified when a
primary source or a maintainer-accepted independent hardware dump confirms
every fact each row depends on. Rev 8 applied
[ADR 0011](../../adr/0011-experimental-sensor-enablement.md) to reads
that rev 7 kept disabled only because they were unverified, and its
plausibility filter (bounds -55 to 125 °C from the NCT6796D datasheet
§8.6.3 p. 60, matching the ITE spec's existing plausibility policy;
maintainer decision of 2026-10-25) changes Verified `0xD802` output only
by hiding out-of-bounds temperatures; rev 9 adds the `CR28` bit 4 lock
gate, defined by the NCT6796D datasheet (S1) p. 376, to the exact
`0xD421` profile. The ITE Phase 4
document is implementation-ready only for the exact `0x8728` Experimental
temperature path; it does not make the broader IT86xx/IT87xx family or any
ITE fan path ready. The current `superio-access.md` readiness remains
intentionally limited to the Phase 2 raw chip-id diagnostic scope, the
slot-1 exit withhold, and the rev 5 sampling-path rediscovery cadence. The
cadence is product policy and adds no register access.

## Safety policy (applies to all documents and implementations)

- Read-only register access. No writes that alter chip configuration,
  fan control, limits, or power state in any phase of #1635.
- Audit the complete OS-owned sensor read path, including any shared cache
  refresh. Verify the exact controller's status-register semantics before
  enabling a profile that can acknowledge or clear hardware latches.
- When a scope depends on exclusive sensor ownership, require supported
  evidence that excludes a competing handler. An absent driver binding is
  insufficient when a handler can exist or persist independently of it.
- Honor the ecosystem mutex conventions
  (`Global\Access_ISABUS.HTP.Method`, `Global\Access_PCI`) so that
  concurrent monitors (HWiNFO, LibreHardwareMonitor, FanControl) do not
  corrupt each other's multi-step read transactions. Details in
  [`pawnio-interface.md`](pawnio-interface.md).
- When PawnIO is not installed, the application degrades gracefully to
  the ACPI thermal-zone path introduced by PR #1633.

## Draft expansion specifications

These drafts record exact candidates and the evidence still needed for safe
enablement. Their revisions remain outside the implementation gate.

| Document | Candidate scope | Issue |
| --- | --- | --- |
| [`cpu-amd-vermeer-linux-k10temp.md`](cpu-amd-vermeer-linux-k10temp.md) | Vermeer B0 Linux k10temp CCD evidence and the unresolved per-read validity gate | #2515 |
| [`superio-ite-gigabyte-secondary.md`](superio-ite-gigabyte-secondary.md) | Rev 9: a Disabled, mechanism-keyed Windows slot-1 candidate for TMPIN1–3 and FAN1–3 on pre-key raw `0x8733` and `0x8695`, with an independent AX370-Gaming K7 secondary dump. It is blocked by B1 (the `ioctl_find_bars` selector walk) and B2 (a competing configuration-space handler). The Linux alarm-refresh blocker L1 was rechecked on 2026-11-28. Also ECIO, ISA bridge, OEM WMI and SMM limits, and a disposition for every #2519 target | #2519 |
| [`superio-ite-trx50-secondary-linux-hwmon.md`](superio-ite-trx50-secondary-linux-hwmon.md) | Rev 4: Gigabyte TRX50 AI TOP IT87952E Linux hwmon alarm-status blocker, rechecked on 2026-11-28, which also reaches the temperature type attribute. Separate OEM F11 ACPI/WMI findings | #2519 |
| [`superio-ite-8s661fxmp-rz-f3-ownership.md`](superio-ite-8s661fxmp-rz-f3-ownership.md) | Gigabyte 8S661FXMP-RZ rev. 1.0 IT8705F/AF F3 ACPI monitor ownership and unresolved safe fan readback | #2518 |
| [`ec-asus-windows-transport.md`](ec-asus-windows-transport.md) | ASUS EC readings on Windows: raw EC ports through PawnIO `LpcACPIEC` rejected for lack of arbitration with Acpi.sys and firmware; the ASUS ACPI-WMI block EC read is the only candidate that could avoid racing, with its firmware arbitration unverified, and is blocked on `_WDG`, MOF, encoding, cost and polling-safety evidence | #2524 |
| [`superio-nuvoton-nct668x.md`](superio-nuvoton-nct668x.md) | MSI PRO B850-P WIFI direct EC Space evidence for raw ID `0xD592`, with open access and fan-validity questions. Rev 5 selects the bound Linux endpoint for ASRock NCT6686D, marks Intel NCT6683D Unsupported, and records the Windows chip-identity and selector blockers. Rev 6 ranks every #2696 target by Linux installed base with its first admitting kernel and a disposition. It selects the AMD BC-250 for the ASRock specification and records the blockers for the MSI B550-series and other remaining boards. | #2520, #2696 |
| [`psu-msi-meg-ai-usb-hid.md`](psu-msi-meg-ai-usb-hid.md) | Rev 1: no in-tree Linux driver exists for any MSI PSU. Two Disabled candidates on MEG Ai1300P and Ai1000P PCIE5 (`0DB0:56D4`, `0DB0:E749`) read PSU temperature, fan RPM, total DC output power, and combined +12 V, +5 V and +3.3 V voltage and current. Candidate L reads the bound out-of-tree `msi-psu` hwmon endpoint, which adds AC input voltage, and is blocked by L1 (admitting an unmerged out-of-tree driver as the ABI owner) and L2 (a stale-value residual from the driver's 50 ms reuse window). Candidate W is a Windows HID bulk query, defers AC input voltage, and is blocked by W1–W6: MSI Center coexistence, report delivery, the handshake, the application-originated request, the uncaptured report descriptor, and the provider design. Protocol and driver facts are lead-only (ADR 0023). Every #2532 target has a ranked disposition; MEG Ai1600T is Deferred, MPG Ai TS is Unsupported, and PSUs without USB have nothing to read | #2532 |
| [`cooler-msi-coreliquid-usb-hid.md`](cooler-msi-coreliquid-usb-hid.md) | Rev 1: the sources checked (kernel hwmon index, LKDDb for three identities, liquidtux) show no Linux hwmon endpoint for the listed MSI CoreLiquid identities. A Disabled candidate Experimental HID status exchange for radiator fan, water block or pump fan, and pump RPM on `0DB0:6A05` (MEG S360) and `0DB0:B130` (MPG K360), keyed by USB identity and its channel-role map, with lead-only (ADR 0023) protocol facts. It is blocked by B1–B7: MSI Center coexistence, report delivery to several handles, Linux requesters and `hidraw` permissions, the application-originated request, the uncaptured report descriptor, the decompilation origin of the liquidctl lead, and the Windows provider design. Liquid temperature is Unsupported. Every #2529 target has a ranked disposition | #2529 |
| [`cooler-nzxt-kraken-windows-hid.md`](cooler-nzxt-kraken-windows-hid.md) | Rev 1: Disabled candidates for coolant temperature, pump RPM and fan RPM on Windows of the other NZXT Kraken generations (X42 to X73, Z53 to Z73, 2023, 2024 Elite RGB, 2024 Plus) through a passive, shared read-only HID read. The report layouts are lead-only (ADR 0023). Blocked until a HID capability listing shows which collection carries the status report | #2527 |
| [`cpu-snapdragon-windows-on-arm.md`](cpu-snapdragon-windows-on-arm.md) | Disposition and evidence record for Windows on Arm hosts, including Snapdragon X Elite, X Plus, X2 and 8cx-class PCs. CPU die temperature is Unsupported and current behavior is unchanged (maintainer decision on PR #2804). The existing x64 build's PawnIO attempt is inferred, not observed on Arm hardware, to fail safely before any hardware access: the driver there is ARM64 and every module rejects a non-x86-64 architecture at load. The existing thermal-zone headline fallback is recorded as not attributed to the CPU die, with its risks accepted. Also records firmware evidence from seven Snapdragon ACPI dumps, the unblock evidence for the `SoCTj` and `TZ99` candidates, and native ARM64 build prerequisites. | #2516 |
| [`power-monitor-wireview-pro-ii.md`](power-monitor-wireview-pro-ii.md) | Rev 1: Thermal Grizzly WireView Pro II and Noctua Edition (identity reply `EF 05` or `EF 06`) on the generic STMicroelectronics CDC ACM ID `0483:5740`. Records the query protocol, the 100-byte sensor frame (pin voltage and current, total current and power, average voltage, four temperatures) and exclusive access on Windows and Linux. Three candidates are Unsupported: Windows direct serial (W1) and Linux direct serial (L3) are blocked by identity on the shared USB ID (B1) and lead weight (B2), and the Linux out-of-tree `wireview_hwmon` endpoint (L1) needs a maintainer decision on third-party daemon data (B3). WireView II, Phanteks and the earlier USB-less generations are dispositioned | #2533 |
