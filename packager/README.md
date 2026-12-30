# packager

Makes the packages of the GPUI app without the Tauri CLI. It calls `tauri-bundler`
as a library, with the identity of 1.x, so that a package replaces an installed 1.x
([ADR 0038](../docs/adr/0038-replace-tauri-and-react-with-gpui.md)). It is not part
of the app and has its own `Cargo.lock`.

| System  | Packages                       | Made by                              |
| ------- | ------------------------------ | ------------------------------------ |
| Windows | `.msi`, `-setup.exe`           | `src/main.rs`                        |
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

The packages are in `target/release/bundle/`. Their version is that of
`hardviz/gpui/Cargo.toml`. Installing one replaces the installed HardwareVisualizer.

## Why not the Tauri CLI

- `tauri bundle` makes the Linux packages depend on WebKit and GTK, which this app
  does not use, and its AppImage always carries GTK.
- `tauri-bundler` stays at 2.10.6 because later versions bring an NSIS plugin that
  the signing service refuses. That version cannot make a package for pacman.

## Dependencies on Linux

The `.deb` and `.rpm` settings in `src/main.rs` and `linux/PKGBUILD.in` name the
libraries the executable is linked to (`ldd`) and those GPUI opens while it runs
(Vulkan and EGL). The AppImage carries the linked ones, except for those that
every desktop has.
