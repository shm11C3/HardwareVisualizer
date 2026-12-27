# HardwareVisualizer Contributing Guide

[![Linted with Biome](https://img.shields.io/badge/Linted_with-Biome-60a5fa?style=flat&logo=biome)](https://biomejs.dev)

Thank you for your interest in contributing!  
HardwareVisualizer is an open-source project, and we welcome improvements from the community.

## How to Contribute

- **New features:** Please create an Issue before opening a Pull Request.
- **Small fixes / refactoring:** An Issue is optional.
- **Bug reports and ideas:** Opening an Issue is also a great contribution.

### Bug Report

[Create Issue](https://github.com/shm11C3/HardwareVisualizer/issues/new?template=bug_report.yml)

### Feature Request

[Create Issue](https://github.com/shm11C3/HardwareVisualizer/issues/new?template=feature_request.yml)

## Pull Request Guidelines

PR titles follow Conventional Commits: `<type>(<optional scope>): <summary>`.
Allowed types are `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `ci`, and
`chore`. The type sets the release-note label: `feat` sets `change:feature`,
`fix` sets `change:fix`, `refactor` sets `change:refactor`, `docs` sets
`change:docs`, `test` sets `change:test`, and `ci` sets `change:ci`; `perf` and
`chore` set no kind label. CI checks the title; if it fails, edit the PR title
(no new branch or PR is needed).

Recommended branch naming convention:

- Features: `feat/<short-description-or-issue-number>` or `feature/<short-description-or-issue-number>`
- Bug fixes: `fix/<short-description-or-issue-number>`
- Documentation: `docs/<short-description-or-issue-number>`
- Refactoring: `refactor/<short-description-or-issue-number>`
- Performance: `perf/<short-description-or-issue-number>`
- Other: `chore/<short-description-or-issue-number>`

CI warns, but does not fail, on other branch names. Tool-dependent prefixes
such as `codex/` or `claude/` should not be used; choose a project prefix that
matches the change type before pushing or opening the PR.

Labels are grouped by purpose. Use the
[GitHub label guide](docs/development/labels.md) when triaging issues or
checking pull request labels.

When submitting a Pull Request (PR), please:

- Provide a concise description of the change
- Link any related Issue (if applicable)
- Ensure CI checks pass

## Development Guide

Project documentation is indexed in [docs/README.md](docs/README.md).
Use the [documentation guide](docs/documentation-guide.md) when adding or
moving documentation.

### Setup

Development requires the following tools:

- [Node.js (LTS recommended)](https://nodejs.org/)
- [Rust Stable](https://www.rust-lang.org/)
- On Windows, [PowerShell 7 (`pwsh`)](https://learn.microsoft.com/powershell/scripting/install/installing-powershell-on-windows)
  for `npm run tauri build`, which bundles the sensor service with
  `hardviz/sensor-service/build-bundle.ps1`. Windows PowerShell 5.1 cannot run it.

In addition, you will need the [Tauri system dependencies](https://v2.tauri.app/start/prerequisites/#system-dependencies).
Please make sure to install these as well.

Rust tests run through [cargo-nextest](https://nexte.st), as in CI. Install it
once with `cargo install cargo-nextest --locked`.

Next, install the dependencies:

```bash
npm ci
```

### Run Development App

```bash
npm run tauri:dev
```

### Production Build

```bash
npm run tauri build
```

### Run linting, formatting, and tests locally before opening a PR

If there are errors in linting, formatting, or tests, the PR cannot be merged.  
Run these before opening a PR:

For JavaScript/TypeScript, YAML, and Markdown (Biome skips Markdown written for AI agents):

```bash
npm run lint
npm run format
npm test
```

For Rust:

```bash
cargo tauri-fmt
cargo tauri-lint
cargo tauri-test
```

> Note: We use Cargo aliases defined at the project root (`.cargo/config.toml`).

## Security

If you discover a vulnerability, do not open a public issue. Instead, please contact the maintainer directly via GitHub or via email at: `m11c3.sh@gmail.com`.

## License

HardwareVisualizer is licensed under the GNU General Public License v3.0 or later (GPL-3.0-or-later). By contributing to HardwareVisualizer, you agree that your contributions will be licensed under the [GPL-3.0-or-later](LICENSE).

Contributions merged before the relicense were accepted under the [MIT License](docs/licenses/MIT-pre-relicense.txt) and keep that license as part of this work. See [ADR 0020](docs/adr/0020-relicense-to-gpl-3.0-or-later.md) for the effective revision.
