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

## Branches And Releases

| Branch           | Holds                                                                                                        | Releases                                                                                                                   |
| ---------------- | ------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------- |
| `main` (default) | v2.0.0 ([#3303](https://github.com/shm11C3/HardwareVisualizer/issues/3303)) and everything 1.x and 2.x share | `v2.*` tags                                                                                                                |
| `v1.x`           | The Tauri application of 1.x                                                                                 | Every further `v1.*` tag, including the bridge release of [ADR 0025](docs/adr/0025-retire-sqlite-conversion-path-in-v2.md) |

Choose the base branch by the code the change touches:

- **Shared code** (`app/core/`, `app/sensor-service/`, the Windows
  installer): open the PR against `main`. If 1.x needs it too, cherry-pick it to
  `v1.x` before the next 1.x release.
- **Only in 1.x** (the React interface, the Tauri App, the SQLite conversion):
  open the PR against `v1.x`. Do not port it to `main`. If v2.0.0 has to behave
  the same way, record that in #3303.
- **Only in v2.0.0**, ADRs, design documents and sensor specifications: `main`.
- **User documentation** (`docs/user/`): the branch whose application it
  describes. The 1.x application opens the pages on `v1.x`.

Collect the cherry-picks for a release in one `chore/<version>-backports` branch
made from `v1.x`, use `git cherry-pick -x`, and merge that PR with a merge commit so
that each fix stays its own commit. Never merge `main` into `v1.x` or `v1.x`
into `main`.

The `app/` folder is called `hardviz/` on `v1.x`. Git follows the rename for files that
exist on both branches. For a commit that adds files, use
`git -c merge.directoryRenames=true cherry-pick -x <sha>`, or Git stops with a
"file location" conflict. Paths written inside files, such as in workflows, need an edit
by hand.

`develop` was renamed to `main`. Never create a branch with that name again:
released versions link to `blob/develop/...`, and GitHub redirects those links
only while no branch has it. The app on `v1.x` links to `blob/v1.x/...`, so
`v1.x` is never deleted.

## Development Guide

Project documentation is indexed in [docs/README.md](docs/README.md).
Use the [documentation guide](docs/documentation-guide.md) when adding or
moving documentation.

### Setup

Development requires the following tools:

- [Node.js (LTS recommended)](https://nodejs.org/)
- [Rust Stable](https://www.rust-lang.org/)
- On Windows, the [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)
  and, to make an installer, [PowerShell 7 (`pwsh`)](https://learn.microsoft.com/powershell/scripting/install/installing-powershell-on-windows).
  Windows PowerShell 5.1 cannot run `app/sensor-service/build-bundle.ps1`.
- On macOS, Xcode with its command line tools
- On Linux, a C++ compiler and the libraries that the app links. On Ubuntu:

  ```bash
  sudo apt-get install build-essential pkg-config libfontconfig-dev libwayland-dev libx11-xcb-dev libxcb1-dev libxkbcommon-x11-dev
  ```

Rust tests run through [cargo-nextest](https://nexte.st), as in CI. Install it
once with `cargo install cargo-nextest --locked`.

Next, install the tools that check scripts, workflows and Markdown:

```bash
npm ci
```

### Run Development App

```bash
cargo run -p hardviz-gpui            # this machine, with data of its own for development
cargo run -p hardviz-gpui -- --demo  # generated data, nothing is read or saved
```

The [guide of the app](app/gpui/README.md) describes its options, its data and its tests.

### Production Build

See [packager](packager/README.md).

### Run linting, formatting, and tests locally before opening a PR

If there are errors in linting, formatting, or tests, the PR cannot be merged.  
Run these before opening a PR:

For JavaScript/TypeScript, YAML, and Markdown (Biome skips Markdown written for AI agents):

```bash
npm run lint
npm run format
```

For Rust:

```bash
cargo fmt --all
cargo ws-lint
cargo ws-test
```

> Note: `ws-lint` and `ws-test` are Cargo aliases defined at the project root (`.cargo/config.toml`).

## Security

If you discover a vulnerability, do not open a public issue. Instead, please contact the maintainer directly via GitHub or via email at: `m11c3.sh@gmail.com`.

## License

HardwareVisualizer is licensed under the GNU General Public License v3.0 or later (GPL-3.0-or-later). By contributing to HardwareVisualizer, you agree that your contributions will be licensed under the [GPL-3.0-or-later](LICENSE).

Contributions merged before the relicense were accepted under the [MIT License](docs/licenses/MIT-pre-relicense.txt) and keep that license as part of this work. See [ADR 0020](docs/adr/0020-relicense-to-gpl-3.0-or-later.md) for the effective revision.
