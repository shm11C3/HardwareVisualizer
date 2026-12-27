# Storage Insight Design

Status: reviewed. Slices 1 to 3 are implemented; slice 4, the projected
lines, is in progress. The maintainer's answers are recorded in
[Review Decisions](#review-decisions), and no question is open.

Storage Insight is a historical view on the Insights Screen that shows how a
storage device wears over time and how full each volume has become. Half of
its data already exists: the daily Storage Health Record has been written
since Storage Health shipped and is kept for three years, but nothing reads it
back as history. The other half, used space over time, is not persisted
anywhere today.

## Product Claim and Scope

A user opens the Insights Screen and, on a Storage tab, sees for a chosen
period:

1. for each storage device, how its health changed from day to day: its daily
   status, Storage Wear, how much the host wrote each day (Host Writes), and
   the error and sector counters with the days they rose, as far as the device
   reports them, plus the latest total written, available spare and power-on
   hours;
2. for each volume, how its used space changed, in detail over the last month
   and day by day before that, with a projected line showing where the recent
   trend would lead.

The two stay separate subjects (DP-05, DP-08). A device is a physical drive
identified by the Storage Health device identity
([ADR 0003](../adr/0003-storage-health-device-identity.md)); a volume is a
mounted filesystem as Storage Monitoring lists it. The app has no reliable
volume-to-device mapping on every platform, and Storage Wear is explicitly not
capacity usage in [CONTEXT.md](../../CONTEXT.md#storage-health), so the view
never merges them into one "disk" line.

Out of scope for these slices: alerts and notifications, SMART signals beyond
Host Writes, per-folder or per-file usage, and the Hardware Dashboard.

Design principles served: DP-05 (detailed, daily and live values keep their
own lifetimes), DP-02 (gaps, unsupported signals and the projection's limits
stay visible), DP-04 (capacity sampling is cheap and serves an explicit
background history), DP-01 (history stays local).

## What Exists

| Piece                          | Today                                                                                                                                                                                                                     |
| ------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `storage_devices`              | One row per device: keyed id, display name, model, protocol, `capacity_bytes`, first and last seen, `is_active`. Both engines.                                                                                            |
| `storage_health_daily_records` | One row per device per local date, `UNIQUE(device_id, date)`, written by `StorageHealthController` at startup and on date change, and updated by Storage Device Refresh. Both engines.                                    |
| `StorageHealthController`      | A background task that ticks every 60 seconds and writes the daily record when the local date changes.                                                                                                                    |
| Retention                      | `storageHealth.retentionDays`, default 1,095 days, separate from the Hardware Archive ([ADR 0004](../adr/0004-separate-storage-health-history.md)).                                                                       |
| Read path                      | `get_storage_health_latest_records` only. No range query, no historical display.                                                                                                                                          |
| Volume capacity                | `StorageInfo` from `sysinfo::Disks`: mount point, size and free space already formatted as GB `f32`, disk kind, filesystem. Live only, never persisted.                                                                   |
| Insights Screen                | Tabs `main`, `cooling`, `gpu`, `process`, `snapshot`. Cooling Insight routes its 90-day and 1-year periods to a daily rollup derived from shorter-lived rows ([ADR 0018](../adr/0018-cooling-daily-rollup-retention.md)). |

## Proposed Approach

### Device health history (existing family)

Add a range query over `storage_health_daily_records` joined with
`storage_devices`, on both engines because the table already exists
([ADR 0030](../adr/0030-native-only-persistence-for-new-families.md)
decision 2). It returns one series per device for a date range, with each
signal nullable per day.

Each record also gains Host Writes: the cumulative bytes the host has written
to the device, from the NVMe Data Units Written counter (thousands of 512-byte
units). It is added on both engines for the same reason, as SQLite migration
24 and native schema version 3; records kept before keep `NULL`. ATA write
counters are left out, because their unit differs by vendor.

The Storage tab lists every device with records in the period, one row each:
its status, name, protocol or last seen date, a Storage Wear sparkline, its
latest Storage Wear and the counters that rose. One row is open at a time,
with the full history of that device. The open row is the Selected Storage
Device when that id still has records in the period, otherwise the Focus
Storage Device, the same fallback the dashboard summary uses (DP-06). Opening
another row selects that device, so the choice is shared with the dashboard
rather than becoming a second preference; closing the open row only hides it.

The open row shows:

- the daily status as one cell per date, with the day a warning began;
- Storage Wear as a stepped line, because devices report it in whole percent,
  on an axis fitted to the recorded range so a few points a year stay visible;
- Host Writes per day as bars, each the rise from the previous date's record;
- the latest total written, available spare and power-on hours as values;
- the counters, with their first and last values and the days they rose.

Temperature and power-on hours are not charted. A daily record holds the last
reading of the day, so its temperature says nothing about health over time,
and power-on hours only climb. Available spare stays flat until it crosses its
threshold, which the daily status already shows.

Presentation rules:

- A day with no record is a gap, never an interpolated or repeated value. The
  app writes a record only on days it ran. A day's writes need the previous
  date's record too; without it the rise spans days the app did not see and
  is left out rather than given to one day. A day with a value but none on
  either side is drawn as a dot, since a line has nothing to join it to.
- A signal the device never reported is "not reported", not zero (DP-02).
  NVMe and ATA expose different counters, so the chart set is chosen per
  device from the signals present in the range.
- Counters such as media errors are shown as values per day, with their
  increases marked, because a rising counter is the part a user needs to see.
- Warning and critical days reuse the existing `warning_level` and
  `warning_reasons`; the view does not invent new thresholds.
- Devices that are no longer active keep their history and are labelled with
  their last seen date.

### Volume capacity history (new families)

Capacity history has two tiers, the same shape as the Hardware Archive and
the cooling daily rollup:

| Tier                   | Row                                                                                                                                          | Kept for                                               |
| ---------------------- | -------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------ |
| Volume Capacity Sample | One volume's total and used bytes at one instant                                                                                             | 30 days                                                |
| Volume Capacity Record | One volume's total bytes and the used bytes at the start, end, minimum and maximum of one local date, with the number of samples behind them | `storageHealth.retentionDays` (three years by default) |

**Sampling.** `StorageHealthController` already wakes every 60 seconds. It
also reads `sysinfo::Disks` once every 10 minutes and writes one sample per
fixed local volume; removable and network volumes are left out. Storage
Device Refresh writes a sample as well. The read is a filesystem statistics
call per volume, with no SMART access or external process, so it can run
while the window is hidden: the history is its background value (DP-04). It
is not added to the metrics stream. Core needs to expose raw byte counts for
this, because `StorageInfo` carries rounded GB values for display.

**Rollup.** The daily record for a completed local date is derived from that
date's samples, like the cooling daily rollup, and is written before those
samples become old enough to delete. Today's record is recomputed from today's
samples on each write, so the daily series also reaches the present. Start,
end, minimum and maximum together answer "what was it that day" without
choosing one sample for it.

**Engines.** Both tables are native-only under ADR 0030:

- They are their own tables, not new columns on an existing one (decision 3).
- They arrive as one native schema upgrade step and are listed in
  `NATIVE_ONLY_TABLES`, so conversion creates them empty (decisions 5 and 7).
- On SQLite and in builds without `duckdb-archive`, the capacity section shows
  the "needs the native database" state with a pointer to the existing
  Settings conversion action, distinct from empty data and from a read failure
  (decisions 4 and 6). The health section still works there, so the tab
  degrades to its existing part rather than becoming unavailable as a whole.

**Identity.** A volume is a keyed id derived with the existing Storage Health
identity key from the mount point, filesystem and total bytes, plus the mount
point stored as the display name, because the view has to show which volume a
line is and the data stays local. Mount point and filesystem alone would merge
two volumes mounted at the same path one after the other, such as two USB
drives at the same drive letter, and the chart would read the swap as growth
or shrinkage. Total bytes separates volumes of different sizes; a resized
volume therefore starts a new history instead of joining the old one. Two
same-sized volumes with the same filesystem at the same path still share one
key, and only a platform volume id would separate them. With removable volumes
left out, that swap is not a realistic case, so no platform volume id is read.

### Projected line

The capacity chart extends the used-space line past today as a grey dotted
projected line, in the same chart and visibly distinct from recorded data: the
recorded line already breaks into dashes wherever the PC slept, so a dashed
line in the same colour would read as more of it.
Only a volume that is still mounted draws one: a past volume's trend does not
continue from today.

- It is fitted to daily records only, so one busy day of samples does not
  outweigh a month of ordinary days. The fit window is the 30 calendar days
  ending today, whatever period is on screen (Q8), so switching periods does
  not change the line. Records older than the window are never used, so a
  past trend is not extended from today. There is no separate age limit on
  the newest record: the line starts from the volume's newest point, and a
  mounted volume is sampled whenever the app runs, so that point is from
  today. The capacity answer carries the window's records on every period.
- It is drawn only when there are at least 14 daily records in that window
  and used space grew over it. A flat or shrinking trend draws no line rather
  than a line that never ends (DP-02).
- A chart that draws a projected line reaches past now by a quarter of the
  period on screen: six hours on 24 hours, a week and a half on 30 days,
  about three months on a year. A chart without one ends at now.
- It ends at the right edge of the chart or where it reaches the volume's
  total size, whichever comes first. Reaching the total is marked on the
  chart, but no "full on" date appears outside it, because the fit only covers
  days the app ran and cannot promise a date.
- The tooltip and legend call it a projection of the recent trend, never a
  prediction.

The Storage Wear chart draws the same kind of line (Q9), by the same rules:
fitted to the daily wear values of the 30 calendar days ending today,
drawn only with at least 14 of them and when wear grew, and ending at the
right edge or at 100%, which is marked. Only a device that is still present
draws one, and a record that does not report wear does not count toward the
14, since health signals are nullable per day. A drive past its rated
endurance reports more than 100%, so when the newest wear value is already at
or past 100% the line has no end left to reach and none is drawn, even if
wear is still growing; the recorded line already shows it. The wear axis,
which follows the recorded range so that small changes stay visible, also
covers the projected values, so the line's end stays on the chart. Storage
Wear is reported in whole percent, so most windows see no step and draw no
line. The health periods are 30 days and longer, so the window's records are
always part of the read.

### Ownership

| Concern                                                                   | Owner                                      |
| ------------------------------------------------------------------------- | ------------------------------------------ |
| Raw volume capacity reading                                               | `hardviz-core` provider (`sysinfo`)        |
| Volume identity derivation                                                | `hardviz-core`, beside `storage_device_id` |
| Sampling cadence, sample and daily writes, rollup, cleanup, range queries | `hardviz-persistence`                      |
| Commands, DTOs, the native-only unavailable state                         | App                                        |
| Storage tab, period selection, subject choice, projected line             | Frontend                                   |

The projection is presentation over daily records the capacity query returns
(see Period and retention), so it stays in the frontend unless a second
consumer appears.

### Period and retention

Periods are 24 hours, 7 days, 30 days, 90 days, 1 year and the whole retained
range. For capacity, periods up to 30 days read samples and longer ones read
daily records, the same split Cooling Insight makes between archive rows and
its daily rollup. On the sample periods the capacity query also returns the
daily records of the projection's fit window, so the 24-hour, 7-day and 30-day
views can draw the projection without fitting it to samples. Device health
has only daily records, so health offers 30 days, 90 days, 1 year and all records,
and is not offered on 24 hours and 7 days.

Samples are kept for a fixed 30 days, a Core constant. Daily records use the
same `storageHealth.retentionDays` setting and the same cleanup site as the
Storage Health Record, unless the maintainer prefers a fixed Core constant as
in ADR 0018 (Q4).

## Vocabulary

Proposed additions to `CONTEXT.md`, landing with the first slice:

- **Storage Insight**: a historical view on the Insights Screen of Storage
  Health Records and volume capacity history. _Avoid_: Storage Health Display
  (which also covers the dashboard), disk history.
- **Host Writes**: the cumulative amount of data the host has written to a
  storage device, as the device reports it. _Avoid_: TBW (an endurance
  rating), disk I/O, write throughput.
- **Volume Capacity Sample**: one volume's total and used space at one
  instant, kept for a month. _Avoid_: Storage Monitoring, Hardware Archive.
- **Volume Capacity Record**: one volume's total space and the range of its
  used space on one local date, derived from that date's samples. _Avoid_:
  Storage Wear, Storage Health Record.
- **Capacity Projection**: the dotted line that extends a volume's recent
  used-space trend on the chart. _Avoid_: prediction, forecast, time to full.

## Alternatives Considered

| Alternative                                           | Why not                                                                                                                                                                                                 |
| ----------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Add used space to `storage_health_daily_records`      | Wrong subject (device, not volume), and ADR 0030 forbids native-only columns on existing tables before v2.0.0.                                                                                          |
| Record used space in the Hardware Archive minute rows | Couples capacity history to the archive's switch and Retention Period, and adds a value to every archive minute that changes over hours; ADR 0004 already keeps storage history apart from the archive. |
| Sample capacity on the metrics stream                 | Ties the cadence to the monitor interval and the stream's consumers, for a value nobody watches second by second.                                                                                       |
| One daily sample only                                 | The first proposal. The maintainer asked for detail over the last month.                                                                                                                                |
| Keep every sample for the whole retention             | About 144 rows per volume per day for three years, when the long view only needs one row per day.                                                                                                       |
| Write the capacity tables on both engines             | Doubles persistence work for an engine scheduled for removal (ADR 0030).                                                                                                                                |
| Merge device and volume into one "disk" chart         | Needs a volume-to-device mapping the app does not have on every platform, and would blur Storage Wear with capacity usage.                                                                              |
| Show a "full in N days" date                          | Reads as a prediction the data cannot support (DP-02). The projected line shows the same trend without a date.                                                                                          |
| Fit the projection to samples                         | Short bursts such as a large download would swing the line.                                                                                                                                             |

## Verification

| Claim                                                              | Evidence                                                                                                                                                                                                                                                      |
| ------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Health range query returns gaps, not fills                         | Persistence tests on both engines with a range that has missing dates and missing signals; differential test, since the family is two-engine.                                                                                                                 |
| Host Writes survive both engines and the upgrade                   | Parity test with a non-null value; upgrade test that records kept before version 3 read back `NULL`; NVMe health log parsing test.                                                                                                                            |
| A day's writes need the previous date                              | Unit test: the day after a missing date has no writes.                                                                                                                                                                                                        |
| Capacity tables are native-only and survive conversion as empty    | Native schema upgrade test from the previous version; conversion test that both tables exist empty and are not reconciled.                                                                                                                                    |
| SQLite shows the unavailable state for capacity only               | App command test on a SQLite-selected database; component test for the three states (unavailable, empty, failed).                                                                                                                                             |
| One volume read per sampling interval and per refresh              | Worker test with a fake disk source and a paused clock.                                                                                                                                                                                                       |
| A day's record is written before its samples are deleted           | Persistence test that runs cleanup on samples older than 30 days whose day has no record yet, and finds the record afterwards.                                                                                                                                |
| Daily start, end, minimum and maximum come from that day's samples | Rollup test with samples across a local midnight.                                                                                                                                                                                                             |
| Projection rules                                                   | Unit tests: fewer than 14 days in the window draws nothing, records older than the window draw nothing, a shrinking trend draws nothing, the line stops at total size. Persistence test: a 24-hour capacity read also returns the fit window's daily records. |
| Swapped volumes stay apart                                         | Identity test: the same mount point and filesystem with a different total size give different ids.                                                                                                                                                            |
| Subject fallback keeps the explicit choice                         | Hook test: a stored Selected Storage Device that is inactive still selects its history; an unknown id falls back to the Focus Storage Device.                                                                                                                 |
| Rendered result                                                    | E2E mock captures of the Storage tab at desktop and compact widths, light and dark, including an NVMe device, an ATA device, a volume with a projected line and a SQLite install.                                                                             |

## Implementation Slices

1. Health history: range query on both engines, command and DTOs, Host Writes
   on both engines, the Storage tab with the device list, `CONTEXT.md`
   entries. Useful on every install, because the records already exist; Host
   Writes start from the version that records them.
2. Capacity collection: raw byte reading, volume identity, native schema
   upgrade with both tables, sampling, rollup and cleanup.
3. Capacity display: range queries, the capacity section, the unavailable
   state on SQLite.
4. Projected lines on the capacity and Storage Wear charts, with the trend
   window's daily records added to the capacity answer.

Slice 1 is independent of 2 to 4.

## Review Decisions

Maintainer answers of 2026-12-04 (JST):

1. Capacity history is in scope.
2. Capacity keeps detailed samples for one month and one record per day after
   that.
3. Forecasting is shown as a projected line on the line chart. The maintainer
   gave this as a leaning rather than a final answer, so the shape in
   [Projected line](#projected-line) is still to confirm (Q5).
4. The Storage tab lists every device, with one row open at a time; the open
   row is the Selected Storage Device shared with the dashboard.
5. Only Storage Wear and Host Writes per day are charted. Host Writes were
   added to the slice after comparing with what CrystalDiskInfo shows, since
   they explain how fast a drive wears.
6. Host Writes go on both engines. The SQLite side is one migration and one
   column, so it costs less than a native-only table with its own retention
   and an unavailable state.
7. Health is not offered on 24 hours and 7 days (Q10).
8. The `storage` Product Analytics event is a later change: the analytics
   service rejects event names it does not know. The service accepts
   `capability.insight_opened.storage` first
   ([shm11C3/hardviz-product-analytics#21](https://github.com/shm11C3/hardviz-product-analytics/pull/21)),
   and the app starts recording the Storage tab only after that is deployed.

Maintainer answers of 2026-12-05 (JST):

1. Only fixed local volumes are recorded; removable and network volumes are
   left out (Q3).
2. The mount point is stored as the volume's display name (Q2).
3. Turning off Storage Health (`storageHealth.enabled`) also stops capacity
   history. There is no separate switch (Q6).
4. The sampling interval is 10 minutes (Q7).
5. No platform volume id is read (Q11). With removable volumes left out, two
   same-sized volumes swapped at one mount point is not a realistic case.
6. Daily capacity records share `storageHealth.retentionDays` (three years by
   default) with the Storage Health Record (Q4).

Maintainer answers of 2026-12-06 (JST):

1. The name is "Storage Insight", matching Cooling Insight and Process Insight
   (Q1).
2. The projected line takes the shape in [Projected line](#projected-line)
   (Q5).
3. The fit window is the 30 calendar days ending today, not the period on
   screen (Q8).
4. Storage Wear gets a projected line too, by the same rules (Q9).
5. A chart with a projected line reaches past now by a quarter of the period
   on screen.
