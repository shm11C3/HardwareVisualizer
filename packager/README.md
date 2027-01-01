# packager

Makes the packages of the GPUI app without the Tauri CLI. It calls `tauri-bundler`
as a library, with the identity of 1.x, so that a package replaces an installed 1.x
([ADR 0038](../docs/adr/0038-replace-tauri-and-react-with-gpui.md)). It is not part
of the app and has its own `Cargo.lock`.

| System  | Packages                       | Made by                              |
| ------- | ------------------------------ | ------------------------------------ |
| Windows | `.msi`                         | `src/main.rs`                        |
| macOS   | `.app`, `.dmg`                 | `src/main.rs`                        |
| Linux   | `.deb`, `.rpm`                 | `src/main.rs`                        |
| Linux   | AppImage, `PKGBUILD` and files | `linux/from-deb.sh`, from the `.deb` |

`.github/workflows/package.yml` runs all of it on the three systems.

## Use

```bash
cargo build --release -p hardviz-gpui
npm run gen:licenses:tmp
cargo run --manifest-path packager/Cargo.toml -- target/release
```

On Windows run `hardviz/sensor-service/build-bundle.ps1` first, because the MSI
installs the sensor service. On Linux continue with:

```bash
packager/linux/from-deb.sh target/release/bundle/deb/*.deb <URL of the release's files>
```

The packages are in `target/release/bundle/`. Installing one replaces the installed
HardwareVisualizer. Their version is that of `hardviz/gpui/Cargo.toml`, and
`set-version.ts` changes it before the app is built.

## Release

`.github/workflows/publish.yml` runs `package.yml` with the release profile and with
signatures, collects the files and puts them in a draft release when a tag is pushed.
Started by hand it keeps the files as an artifact and makes no release.

- `release/version.ts` turns the tag into a version that an MSI can have.
- `packager sign <file>...` signs what an installed version downloads as an update. It
  checks each signature with the key that 1.x has built in.
- `release/files.ts` names the files, stops when one is missing and writes
  `latest-v2.json`, in which 2.x and the last 1.x look for an update.
- Older versions look in the `latest.json` of the newest release, and may only update to
  the last 1.x, the bridge release of
  [ADR 0025](../docs/adr/0025-retire-sqlite-conversion-path-in-v2.md). A stable 2.x
  release therefore carries the `latest.json` of the bridge release, named by
  `BRIDGE_TAG` in `publish.yml`, and is not built before that one is published.

A prerelease has one of these tags. A version can leave out any of them.

| Tag              | Version in the packages | What it means                                                   |
| ---------------- | ----------------------- | --------------------------------------------------------------- |
| `v2.0.0-alpha.1` | 2.0.0-10001             | A planned feature is still missing                              |
| `v2.0.0-beta.1`  | 2.0.0-20001             | Every planned feature is in it, and only mistakes are corrected |
| `v2.0.0-rc.1`    | 2.0.0-30001             | It becomes the stable version unless somebody finds a problem   |

The number after the hyphen keeps their order in the MSI. Windows itself compares only
2.0.0, so to it a prerelease and the stable version are the same one, and the MSI replaces
one by the other. A `.deb` and an RPM have `2.0.0~10001` inside, because Linux takes
2.0.0-10001 for newer than 2.0.0. The names of the files have the hyphen everywhere.

GitHub does not show a prerelease as the latest release, `install.sh` does not find it and
WinGet does not get it. Whoever wants one downloads it from the list of releases.

The order for v2.0.0 is: publish the bridge release from `v1.x`, try the update to a
prerelease of 2.x, then tag v2.0.0 on `main`. Publishing the draft also submits the MSI
to WinGet, but not for a prerelease.

GitHub never calls a prerelease the latest one, so the published bridge release does not
find it. The trial needs a build of the bridge release with `HARDVIZ_V2_UPDATE_ENDPOINT`
set to the `latest-v2.json` of the prerelease, by its tag, when it is compiled.

A published release cannot be changed here (immutable releases), so both update files
have to be in the draft. The bridge release must never be deleted: its `latest.json` names
the files by their number.

A 1.x release after v2.0.0 must not become GitHub's latest release, because it has no
`latest-v2.json` and would stop the updates of 2.x. To hand it out, set `BRIDGE_TAG` to
it and publish the next 2.x.

On Windows and macOS the packager signs the packages when `ENABLE_WINDOWS_SIGNING` or
`APPLE_SIGNING_IDENTITY` is set.

## Checks

`package.yml` also installs the packages over v1.15.0 and over an earlier prerelease of
the same version, starts the app and removes it.
Both scripts change the system they run on, so they refuse to run outside a container
or a GitHub runner.

- `linux/check-package.sh`: Ubuntu, Fedora and Arch Linux in containers. Every library
  has to come with the package, and the app and the AppImage have to keep running.
- `windows/check-upgrade.ps1`: the MSI, also as the updater of 1.x starts it. Settings and history have to survive the upgrade and the uninstall. It
  also covers the PawnIO option of the MSI and the replacement of outdated PawnIO files,
  and the MSI over a 1.x that `setup.exe` has installed.

## The MSI over setup.exe

2.x has one installer for Windows ([ADR 0043](../docs/adr/0043-one-windows-installer.md)).
1.x also had `setup.exe`, which installs for one user in `%LOCALAPPDATA%`. The MSI does
not take over that folder. It installs in Program Files, and then the installed app
removes the files, the shortcuts and the entry in "Installed apps" of the former one
and lets the system start the new one, if it started the former one. Turned off in Task
Manager, it stays off. An installation that fails changes nothing. What cannot be
removed is tried again at the next start. See `replace-setup.wxs` and
`hardviz/gpui/src/startup/former_setup.rs`.

Installing on macOS is not checked.

## Why not the Tauri CLI

- `tauri bundle` makes the Linux packages depend on WebKit and GTK, which this app
  does not use, and its AppImage always carries GTK.
- `tauri-bundler` stays at 2.10.6 because the template of the MSI is a copy of its own.
  That version cannot make a package for pacman.

## Dependencies on Linux

The `.deb` and `.rpm` settings in `src/main.rs` and `linux/PKGBUILD.in` name the
libraries the executable is linked to (`ldd`) and those GPUI opens while it runs
(Vulkan and EGL). The AppImage carries the linked ones, except for those that
every desktop has.
