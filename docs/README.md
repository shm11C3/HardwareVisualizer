# Project Documentation

This directory contains project documentation that is not part of the primary
user-facing root README.

Start here when looking for development, architecture, release, or maintenance
documentation.

## Main Entry Points

- [Product and design principles](design-principles.md)
- [Performance Analysis destination decision](adr/0035-performance-analysis-destination.md)
- [Performance Analysis Design Doc](design/performance-analysis.md)
- [Backend architecture](architecture/backend.md)
- [Core crate split decision](adr/0033-split-core-into-base-and-feature-crates.md)
- [App code by feature (proposed)](adr/0037-group-app-code-by-feature.md)
- [External components](user/external-components.md) /
  [Japanese](user/external-components.ja.md)
- [Hardware Compatibility Reports](user/hardware-compatibility.md)
- [Windows sensor external components](architecture/windows-sensor-external-components.md)
- [Architecture decision records](adr/)
- [Lossless chunked Hardware Archive decision](adr/0019-lossless-chunked-hardware-archive.md)
- [Hardware Archive migration lifecycle proposal](adr/0021-hardware-archive-migration-lifecycle.md)
- [Native DuckDB direction decision](adr/0022-prioritize-native-duckdb-archive-qualification.md)
- [SQLite conversion path retirement decision](adr/0025-retire-sqlite-conversion-path-in-v2.md)
- [Native-only persistence for new families decision](adr/0030-native-only-persistence-for-new-families.md)
- [Native DuckDB Hardware Archive Design Doc](design/hardware-archive-duckdb.md)
- [One Windows installer decision](adr/0043-one-windows-installer.md)
- [External Component Setup decision](adr/0024-external-component-setup.md)
- [External Component Setup Design Doc](design/external-component-setup.md)
- [Windows sensor service decision](adr/0029-windows-sensor-service.md)
- [Performance capture in the sensor service (proposed)](adr/0036-performance-capture-in-the-sensor-service.md)
- [Windows sensor service Design Doc](design/windows-sensor-service.md)
- [External sensor devices Design Doc](design/external-sensor-devices.md)
- [HardvizAPI and local MCP server decision](adr/0039-hardviz-api-and-local-mcp-server.md)
- [HardvizAPI and MCP server Design Doc](design/hardviz-api.md)
- [Classic Navigation retirement decision](adr/0040-retire-classic-navigation-in-v2.md)
- [Insights history period decision](adr/0041-one-period-for-insights-history.md)
- [Backup and restore decision](adr/0042-backup-and-restore-of-the-history.md)
- [Storage Insight Design Doc (proposal)](design/storage-insight.md)
- [Windows sensor service release-note copy](release/windows-sensor-service.md) /
  [Japanese](release/windows-sensor-service.ja.md)
- [Opt-in Product Analytics decision](adr/0028-opt-in-product-analytics.md)
- [Opt-in Product Analytics Design Doc](design/product-analytics.md)
- [Product analytics and privacy (user notice and contract)](user/product-analytics.md)
- [Native DuckDB distribution and durability evidence](development/hardware-archive-duckdb-distribution-evidence.md)
- [Native DuckDB retention, checkpoint and reuse evidence](development/hardware-archive-duckdb-retention-evidence.md)
- [Earlier SQLite chunk candidate](development/hardware-archive-storage-design.md)
- [Hardware Archive investigation and work tracking](https://github.com/shm11C3/HardwareVisualizer/issues/2052)
- [Relicense to GPL-3.0-or-later decision](adr/0020-relicense-to-gpl-3.0-or-later.md)
- [Sensor hardware specs (clean-room)](specs/sensors/README.md), including
  specification revisions and model-specific enablement limits.
- [Frontend architecture](../hardviz/frontend/README.md)
- [Frontend layer boundaries decision](adr/0027-frontend-layer-boundaries-and-state-ownership.md)
- [Frontend architecture Design Doc](design/frontend-architecture.md)
- [Core crate guide](../hardviz/core/README.md)
- [Tauri app crate guide](../hardviz/app/README.md)
- [Add a new language](development/add-language.md)
- [E2E capture harness](development/e2e-captures.md)
- [Linux hardware captures](development/linux-hardware-captures.md)
- [Super I/O sensor work handoff](development/sensor-handoff/)
- [GitHub label guide](development/labels.md)
- [CI fast feedback](design/ci-fast-feedback.md)
- [Rust build cache (local and CI)](development/local-build-cache.md)
- [Mutation testing](development/mutation-testing.md)
- [macOS native window opacity evidence](agents/lessons/macos-native-window-opacity.md)
- [CI telemetry](development/ci-telemetry.md)
- [Download verification](download-verification.md)
- [Release vulnerability response](security/release-vulnerability-response.md)
- [Documentation guide](documentation-guide.md)
- [Shared agent rules](../.agents/rules/README.md)
- [AI learning records](agents/lessons/)

## Documentation Map

```text
docs/
├── README.md                       # Documentation index
├── design-principles.md            # Product and engineering decision lens
├── documentation-guide.md          # Documentation placement and naming rules
├── agents/                         # AI learning provenance and promotion records
├── adr/                            # Architecture decision records
├── architecture/                   # Architecture documents
├── development/                    # Developer task guides
├── specs/                          # Clean-room hardware specification documents
│   └── sensors/                    # Sensor specs for PawnIO-based monitoring
├── security/                       # Release security response and evidence policy
├── licenses/                       # License info, generated + manual third-party notices
│   ├── LICENSE_INFORMATION.md      # GPL relicensing / pre-relicense MIT notice
│   ├── MIT-pre-relicense.txt       # MIT text for code predating the relicense
│   ├── linux/                      # Generated Linux THIRD_PARTY_NOTICES.md
│   ├── windows/                    # Generated Windows THIRD_PARTY_NOTICES.md
│   ├── macos/                      # Generated macOS THIRD_PARTY_NOTICES.md
│   └── manual/                     # Manual third-party notice fragments
├── user/                           # User-facing guides published by the website
│   ├── external-components.md      # External component setup guide
│   └── external-components.ja.md   # Japanese external component setup guide
├── download-verification.md        # Download verification guide
├── download-verification.ja.md     # Japanese download verification guide
└── internal/                       # Maintainer/internal operations docs
```

## Current Layout Notes

- The Japanese user-facing README lives at [`../README.ja.md`](../README.ja.md)
  beside the English root README. It is not a translation of this documentation
  index.
- Documentation directories and handwritten Markdown files should use
  lowercase kebab-case. Generated legal notice files named
  `THIRD_PARTY_NOTICES.md` are the current exception.
- `tmp/` is ignored scratch output. The workflows generate
  `tmp/THIRD_PARTY_NOTICES.md` and [`packager/`](../packager/README.md) puts it
  in every package, so only builds started from source show the third-party
  notices as unavailable.

## Root-Level Documents

Some documents intentionally live at the repository root because GitHub or
contributors expect them there:

- [`README.md`](../README.md)
- [`CONTRIBUTING.md`](../CONTRIBUTING.md)
- [`SECURITY.md`](../SECURITY.md)
- [`CODE_SIGNING_POLICY.md`](../CODE_SIGNING_POLICY.md)
- [`LICENSE`](../LICENSE)
