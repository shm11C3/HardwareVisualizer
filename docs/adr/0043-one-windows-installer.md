# One Windows Installer, the MSI

Status: accepted

Decided by the maintainer on 2026-12-31. It applies to v2.0.0 only
([ADR 0038](0038-replace-tauri-and-react-with-gpui.md)).
[#3531](https://github.com/shm11C3/HardwareVisualizer/issues/3531) has the numbers.

## Context

1.x is released as an MSI and as `setup.exe` (NSIS). Almost every user installs the MSI.

- The signing service bills every signature. A release with both installers needs ten,
  and seven of them are only for `setup.exe`.
- `setup.exe` installs into a folder of the user, where any other program of the user can
  change the app. So the app is never started as administrator there, and neither PawnIO
  nor the sensor service can be installed ([ADR 0024](0024-external-component-setup.md),
  [ADR 0029](0029-windows-sensor-service.md)).
- Two installers mean two ways to update, which both have to be tested.

## Decision

1. **v2.0.0 has no `setup.exe`.** The MSI is the only installer for Windows.
2. **An update moves users of `setup.exe` to the MSI.** `latest-v2.json` has no
   `windows-x86_64-nsis`, so the updater of 1.x takes the MSI. It installs in Program
   Files and not in the folder of `setup.exe`.
3. **The installed app removes the former installation**, as the user and only after the
   MSI has succeeded. If the user refuses the administrator rights, 1.x stays as it was.
   Settings and history are not touched, and an entry for starting with the system keeps
   its state.
4. **`uninstall.exe` of 1.x is not started for this.** It deletes the entry for starting
   with the system, and it lies in a folder that any program of the user can write to.

## Alternatives

- **Keep both until later.** Every release would go on spending the signatures, and the
  move would come as a second large change after v2.0.0.
- **A last `setup.exe` that only tells users to change.** Most of the work for the users,
  and it needs signatures as well.
- **Put the move into the last 1.x.** It would then be in the release that converts the
  history, which should do nothing else that can fail.

## Consequences

- Without administrator rights 2.x cannot be installed. These users can stay on 1.x.
- A user of `setup.exe` who has deleted the desktop shortcut gets a new one from the MSI.
- A user of `setup.exe` is asked for administrator rights at an update, as every user of
  the MSI is.
