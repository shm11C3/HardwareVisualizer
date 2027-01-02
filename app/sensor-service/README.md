# Windows Sensor Service

This crate supplies the Windows service executable for
[ADR 0029](../../docs/adr/0029-windows-sensor-service.md). Core owns providers and
authenticated local IPC; the app owns collection policy, settings and all
history. The service has no archive database, interface or runtime downloads.

## Build and Packaging

`package.yml` runs `build-bundle.ps1` before it makes the Windows installers.
Use PowerShell for this Windows-only packaging work: it shares the environment
and exit-code conventions of the existing signing and MSI tools. This native packaging step does not need a JS wrapper
or an additional Go toolchain. A shared Unix build step may use `sh` separately.

```powershell
./app/sensor-service/build-bundle.ps1 -BuildProfile dev
./app/sensor-service/check-msi.ps1 target/debug/bundle/msi/HardwareVisualizer_0.1.0_x64_en-US.msi
```

Release is the default profile; CI passes `-BuildProfile ci`.
The script resolves Cargo's actual target directory, passes the version of the app
into the executable's version resource, stages the executable under the WiX
owner's ignored `generated/` directory and signs it when
`ENABLE_WINDOWS_SIGNING=true`. Both the MSI File and embedded directory
validator use those same bytes. The service is a standard MSI feature, not a
sidecar the app can accidentally execute from a writable installation.

The script also downloads the console executable of
[PresentMon](https://github.com/GameTechDev/PresentMon), with which the service will
record frames ([ADR 0036](../../docs/adr/0036-performance-capture-in-the-sensor-service.md)).
`app/core/src/sensor_service/presentmon.sha256` names the release and its hash, and a
different file stops the build. To change the version, change that file and
`docs/licenses/manual/presentmon.md`. The MSI installs the executable unchanged as
`PresentMon.exe`, in the same protected folder as the service.

`--validate-install-dir <directory>` performs read-only path/ACL validation
from the installer's embedded copy before `InstallFiles`. With no arguments,
the executable is started only by the Windows Service Control Manager.

Windows Installer owns service setup and repair. Runtime IPC accepts only
sensor requests and fixed read-only diagnostics.

The MSI also registers a bounded SCM recovery policy. SCM restarts a crashed
service after its first and second failure and takes no action after that:
the service then stays stopped until it is started again, for example by a
reboot or an MSI repair. A day without a failure resets the failure count; it
does not start a stopped service. A stop that reports an error is not a crash
and is not restarted.

New and upgraded protected MSI installations include it without an opt-in or
prior-selection registry marker. Its feature follows the required application
parent and exists as a repair boundary. `check-msi.ps1` verifies the compiled
tables and costs fresh/full-UI, silent, upgrade-property and unprotected plans
without executing installation. On a disposable GitHub-hosted Windows runner,
the installer job also uses `-VerifyRepair` to exercise the real install, SCM
recovery after the service process is terminated, standard MSI repair, and
uninstall. PawnIO driver setup remains a separate
choice.
