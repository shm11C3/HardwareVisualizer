# Backup and Restore of the History

Status: accepted

Decided by the maintainer on 2026-12-30. It applies to v2.0.0 only
([ADR 0038](0038-replace-tauri-and-react-with-gpui.md)). The screens are not
implemented yet.

Tracking issue: [#3314](https://github.com/shm11C3/HardwareVisualizer/issues/3314).

## Context

A user can collect years of history, but 1.x has no way to save it, to move it to
another PC or to go back after a problem. An update can also change the schema of the
native database. The version before cannot open such a database, and v2.0.0 updates
itself from its first day.

## Decision

1. **A Backup is one file with the whole history and the settings.** It also holds the
   order and visibility of the Performance panels. It is not encrypted and contains
   process names and drive information, which the app says when it makes one.
2. **A restore replaces the history.** It does not merge. The replaced history stays on
   the PC as a Backup until the user removes it.
3. **The app makes a Backup by itself only before an update changes the format of the
   history**, and keeps only the newest of these. When it cannot be made, for example
   on a full disk, the update of the history goes on.
4. **A restore brings back every setting except those that belong to one PC**: consent
   to Product Analytics, starting as administrator, the room sensor, the tray widget
   and the background image. This is the same on the PC that made the Backup, because
   the app does not try to recognize it.
5. **An Archive Export is CSV only.** Another format can be added later.

## Alternatives

- **Merging on a restore** would show the records of two PCs together. It has to decide
  between minutes that both have recorded, and drives would appear twice, because each
  PC records them under its own identity key. Replacing is enough for moving to a new
  PC and for going back.
- **A periodic Backup** would limit the loss when the database is damaged, at the cost
  of a second copy of the history that is written again and again. It would be on the
  same disk, so it does not help when the disk fails.
- **No automatic Backup** leaves nobody a way back after an update, unless they thought
  of it before.
- **Restoring every setting** would carry consent and administrator rights to another
  PC without asking there.

## Consequences

- The automatic Backup needs as much free space as the history. A year of history took
  about 200 MB in the measurements of
  [ADR 0022](0022-prioritize-native-duckdb-archive-qualification.md).
- The start after such an update takes longer, because the database is copied first.
- What was recorded between the Backup and the restore is only in the replaced history.
- 1.x has no restore, so the automatic Backup does not help to go back from v2.0.0 to
  1.x. It helps between versions of 2.x.
