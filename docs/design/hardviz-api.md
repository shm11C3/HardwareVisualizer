# HardvizAPI and MCP Server Design

Status: decided under
[ADR 0039](../adr/0039-hardviz-api-and-local-mcp-server.md). The Phase 1 tools
and the [transport](#transport) exist in
[`app/mcp/`](../../app/mcp/README.md). The application answers them with
its own readings once External Access is turned on, and is the MCP server with
`--mcp`. Only development builds offer the switch until item 4 of the
[work order](#work-order) has dealt with updates.

Tracks [#3246](https://github.com/shm11C3/HardwareVisualizer/issues/3246), Phases 0
to 2.

## Product claim

A user can turn on External Access, connect an AI client they already use, and
get answers based on the same readings HardwareVisualizer shows, including when
a reading is missing, old or not supported.

The MCP server comes first. HardvizAPI is the internal boundary behind it and has
only the queries it needs. Opening it to scripts and other tools is later work.

## Processes

```mermaid
flowchart LR
  subgraph client["AI client, chosen by the user"]
    ai["Client"]
  end
  subgraph adapter["HardwareVisualizer --mcp, one per client"]
    mcp["MCP tools"] --> apiclient["Query client"]
  end
  subgraph app["HardwareVisualizer, one per user"]
    endpoint["HardvizAPI endpoint"] --> queries["Query service"]
    queries --> live["Latest snapshot"]
    queries --> facts["Hardware inventory"]
    queries --> db["Database dispatch"]
    collector["Core collector"] --> live
  end
  ai <-->|"MCP over stdio"| mcp
  apiclient <-->|"Pipe or socket, same user"| endpoint
```

| Concern                                                       | Owner                                   |
| ------------------------------------------------------------- | --------------------------------------- |
| Readings, history, analysis                                   | Core, unchanged                         |
| Mapping Core data to the query types, access policy, limits   | Application, outside its interface code |
| External Access preference                                    | Application, in `settings.json`         |
| MCP tools, query types, framing, endpoint, peer check, client | `app/mcp/`                              |
| Starting and ending the `--mcp` process                       | The AI client                           |

`app/mcp/` depends on no other crate in the workspace. The endpoint takes the
query service as a trait, so the tools, queries and transport can be built and
tested against generated data before the GPUI application is ready.

## Transport

**One connection carries one query.** The client connects, sends its query,
reads the answer and disconnects. This removes reconnection, multiplexing and
stale session state. Turning access off applies to the next query without extra
work, and closing the connection is the cancellation signal.

Messages are a 32-bit length followed by JSON, the framing the sensor service
already uses. The length is checked before memory is allocated.

| Platform | Endpoint                                                                              | Who may connect                                                                                                                                                                             |
| -------- | ------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Windows  | Named pipe whose name contains the application identifier and the user's SID          | An explicit ACL for that SID only, network callers denied, `PIPE_REJECT_REMOTE_CLIENTS`, first-instance protection, medium integrity label that refuses lower ones both reading and writing |
| Linux    | Socket in `/run/user/<uid>/<identifier>/`, otherwise in `~/.config/<identifier>/run/` | Directory mode 0700, and the peer's user id must match                                                                                                                                      |
| macOS    | Socket in `~/Library/Application Support/<identifier>/run/`                           | Directory mode 0700, and the peer's user id must match                                                                                                                                      |

Details that are easy to get wrong:

- **The client checks the server too.** Another user could create the pipe name
  first and return invented readings. On Windows the pipe's owner must be the
  user's own SID, which the endpoint sets explicitly. This works when the
  application is elevated, where opening its process would be refused. On Unix
  the client checks the peer's user id.
- **The path does not depend on environment variables.** AI clients start servers
  with a reduced environment. The MCP TypeScript SDK 1.32.3 passes only `HOME`,
  `LOGNAME`, `PATH`, `SHELL`, `TERM` and `USER` on Unix, so `XDG_RUNTIME_DIR` and
  `XDG_CONFIG_HOME` would be missing in the child. Both ends derive the path from
  the user id and home directory.
- **An elevated application stays reachable.** Without the explicit medium label,
  a pipe created by an elevated process
  ([ADR 0007](../adr/0007-elevated-startup-mode.md)) would refuse ordinary
  clients.
- **A socket left by a crash is removed at start**, only while holding the
  single-instance lock.
- **Socket paths are short.** macOS allows about 100 bytes. A longer path reports
  an error in Settings instead of listening elsewhere.

### Limits

Starting values, kept as constants in `app/mcp/` and confirmed by
measurement before release.

| Limit                                 | Value                                        |
| ------------------------------------- | -------------------------------------------- |
| Query size / answer size              | 16 KiB / 2 MiB                               |
| Queries at once                       | 8, further ones get `busy`                   |
| Time to send a query after connecting | 2 seconds                                    |
| Time for one answer                   | 10 seconds                                   |
| Time to read a finished answer        | 2 seconds                                    |
| History queries running at once       | 1, further ones wait within their 10 seconds |
| Points per series                     | 120 by default, 1,000 at most                |
| Series per query                      | 8                                            |
| Programs or periods per answer        | 20 by default, 100 at most                   |
| Time range for programs and periods   | 31 days at most                              |

## Queries and results

### Compatibility

The MCP tools are the public side, and they start as a preview. A preview tool can
change its name or fields in any release. The settings, the user guide and the
server's own description say "preview", and the release notes list each change. A
later decision ends the preview and promises compatibility. Golden files of every
tool's schema and result are checked in CI, so a change is visible in review.

HardvizAPI has one version number and no compatibility rules. Both ends are the same
executable, so they differ only when an adapter keeps running across an update.
The endpoint then answers `incompatible_version`, and the adapter tells the user to
restart the AI client. The endpoint refuses a query field it does not know, because
an ignored filter would return a wrong answer that looks right.

### Queries

| Query              | Answer                                                                                            | Phase |
| ------------------ | ------------------------------------------------------------------------------------------------- | ----- |
| `capabilities`     | Versions, platform, available queries, metrics with their support state, history range and limits | 1     |
| `inventory`        | CPU, memory, GPUs, motherboard, drives                                                            | 1     |
| `current`          | Latest value of the chosen metrics                                                                | 1     |
| `metric_history`   | Series for chosen metrics over an explicit time range                                             | 2     |
| `cooling_insight`  | The Cooling Insight verdict with its baseline, comparison dates and limits                        | 2     |
| `process_usage`    | Top programs, now or over a time range                                                            | 2     |
| `workload_periods` | Workload Periods in a time range                                                                  | 2     |

### Metrics

The unit is part of the metric and never follows a display setting. Temperatures
are always Celsius.

| Metric                                    | Unit        | Subject | History |
| ----------------------------------------- | ----------- | ------- | ------- |
| `cpu.usage`, `memory.usage`               | percent     | Machine | Yes     |
| `cpu.temperature`                         | celsius     | Machine | Yes     |
| `cpu.power`, `ane.power`, `package.power` | watt        | Machine | Yes     |
| `gpu.power`                               | watt        | GPU     | No      |
| `gpu.usage`                               | percent     | GPU     | Yes     |
| `gpu.temperature`                         | celsius     | GPU     | Yes     |
| `gpu.memory.dedicated`                    | byte        | GPU     | Yes     |
| `gpu.clock.core`, `gpu.clock.memory`      | megahertz   | GPU     | Yes     |
| `gpu.fan.level`                           | percent     | GPU     | No      |
| `gpu.clock.limits`                        | reason list | GPU     | No      |
| `motherboard.temperature`                 | celsius     | Sensor  | No      |
| `motherboard.fan`                         | rpm         | Sensor  | Yes     |

On macOS, `gpu.power` has the machine as its subject and a history, because Core
reads the GPU power there for the whole PC.

`package.power` is Core's sum of CPU, GPU and ANE power, not the CPU package
sensor. Its description says so, because the name invites the wrong reading.

### Missing is a state, not a value

Each reading has a state. Only `available` carries a value, and zero is a value.

| State         | Meaning                                                       |
| ------------- | ------------------------------------------------------------- |
| `available`   | A value was read                                              |
| `unavailable` | This hardware supports the reading, but there is no value now |
| `unsupported` | Core knows that this hardware or platform cannot provide it   |
| `unknown`     | There is no value, and Core cannot tell why                   |

Core has a support state for CPU power, GPU power, motherboard fans and GPU clocks
only. A missing CPU temperature is therefore `unknown` at first. It is not reported
as unsupported until Core can say so.

### Time

- All times in an answer are UTC in RFC 3339 form. `capabilities` also returns the
  PC's IANA time zone name, so a client can work out the start and end of a local
  day such as "yesterday". One current offset would be wrong for a day on the other
  side of a daylight-saving change. If the name cannot be read, it is null.
- A query's start and end carry their own UTC offset.
- `current` has the time of the snapshot and its age in milliseconds. The
  application computes the age, so clocks do not have to agree.
- A snapshot older than 5 seconds is marked `stale`. This happens after sleep or
  when the collector is stuck. The values stay, with their age.
- `MetricsSnapshot` has no time today, so the query service stamps it on arrival.
  On Windows, readings from the sensor service can be up to 5 seconds older than
  the snapshot. The description of those metrics says so until Core carries the
  time of each reading.

### History

- A query names its start, its end and the number of points it wants. The
  application picks the bucket width. The answer states the width, which is never
  below the archive's one minute. A GPU metric has one series for each GPU and the
  fan metric one for each fan, so a query can name one device.
- Each point has the average, minimum and maximum of its bucket, and how many of
  its minutes were recorded. A gap stays a gap. The archive keeps only the average
  for motherboard fans, so their points have no minimum or maximum.
- The answer says when recording is off, when the range starts before the oldest
  record, and when the history is unavailable. None of these is an empty series.
- Minute data cannot show short stalls or frame times. The tool description says
  so, because an AI client would otherwise try.

### Programs

- All processes of one name are one program. Core's list of names that host
  unrelated programs, such as `java.exe`, marks those names in the answer.
- The archive keeps only the top programs of each minute, so a use over a time range
  is at least what the answer says. CPU and GPU use are added up over the range, and
  that sum decides the order, not the average.
- For now, CPU and memory come from the collector. The GPU use of programs is the last
  one measured for the archive, at most 30 seconds old. It is null while recording is
  off, because a query starts no measurement.
- A Workload Period is an observation at minute resolution, not the time a program
  ran. The latest come first. The answer leaves out the readings of the whole PC in a
  period: `metric_history` has them for the same start and end.
- On generated data, a year of minutes with 40 processes each, 31 days took about 1.0
  second for the programs and 1.4 seconds for the periods in a cloud container. The
  limit of 31 days leaves a slower PC room within the 10 seconds.

### Cooling Insight

- The answer is the verdict of the Cooling tab, from the same read: what was compared,
  the baseline, the recent days, the same weeks a year ago, and the difference.
- It has the limits of the verdict as codes: no room temperature was compared, and, only
  then, there are no records from a year ago. A client is told to repeat them.
- A baseline that is still being collected, too little recent idle time and a PC
  without a CPU temperature are results of their own, never a verdict.
- Of the last Hardware Change only the date is returned, because nothing before it is
  compared. Its parts and its note are not.

### Device identity

Live GPU ids and the archive use different keys
([ADR 0016](../adr/0016-gpu-attribution-on-the-performance-screen.md)): the live
stream has ids such as a Windows device instance path, and the archive selects
by name.

- Results do not contain internal ids. They change with the driver path and
  describe the machine more than a client needs. In the current values, the
  application gives each GPU a short id such as `gpu-1`, valid until it restarts.
  `inventory` has no ids, because a client would join the two by them.
- Every GPU also has its name. History is keyed by that name. When two GPUs share
  one name, the archive has one combined record for both, and the tool says so.
- `inventory` and `current` are not joined for the client. Their GPUs match only
  by a name that is unique on both sides, the rule of ADR 0016.
- A motherboard sensor is identified by its source and its name together.

### Errors

| Code                   | Meaning                                                          |
| ---------------------- | ---------------------------------------------------------------- |
| `not_ready`            | The application is starting and has no snapshot yet              |
| `invalid_query`        | Unknown metric, reversed range, too many points; names the field |
| `incompatible_version` | See [Compatibility](#compatibility)                              |
| `history_unavailable`  | The database is closed, converting or failed                     |
| `busy`, `timeout`      | A limit was reached                                              |
| `internal`             | Logged in the application; the answer has no internal text       |

The client adds `app_unavailable` when it cannot connect. That means the
application is not running or External Access is off. The endpoint does not exist
in either case, so the message names both and mentions Close to Tray, which keeps
the application running. History is not available while the application is closed.

## Access and privacy

### Settings

One section, with the name MCP, because users know that name from their AI client.
This document and the code call the setting External Access, because an interface
for scripts may follow. It has:

- one switch, marked as a preview;
- the last query time and the name the client gave itself, kept in memory only. No
  history of queries is stored. The name travels with each query, and any program
  can claim any name, so it is only shown;
- setup text with the correct path filled in, and a copy button: a command for
  Claude Code, one for Codex, and the JSON that other clients read. It is offered
  while the switch is on. The application does not edit other programs'
  configuration.

Turning the switch on for the first time opens a confirmation. The endpoint is
created only after the user confirms; closing the dialog leaves External Access
off. The dialog says:

1. what can be read: hardware, current readings, recorded history, and which
   programs were used and when. Data that this release does not return yet is
   marked as such;
2. who can read it: every program running under this account, not only the AI
   client that is set up;
3. where it may go: External Access itself sends nothing off the PC, but an AI
   client may send what it reads to its provider, and that cannot be undone. The
   text does not say that the application sends nothing at all, because a user may
   have consented to Product Analytics.

Turning the switch off takes effect even when the settings file cannot be written.
The application then says that the change was not saved. A restored backup never
changes this setting. An application started with `--data-dir` has no External
Access, because programs that ask reach the usual instance.

The same text stays readable in the section afterwards. The application remembers
that the user confirmed, and which version of the text. If a later release returns
data that the confirmed text did not name, that data needs its own decision (ADR
0039, decision 5).

### What is never returned

| Data                                                      | Reason                                                          |
| --------------------------------------------------------- | --------------------------------------------------------------- |
| Serial numbers, MAC and IP addresses, host and user names | Identify the machine or person and explain no reading           |
| Process paths and command lines                           | Can contain names, tokens and document titles                   |
| Mount points and volume labels                            | Can contain user names; drives have a kind, size and free space |
| Internal device ids, Bluetooth device handles             | See [Device identity](#device-identity)                         |
| Notes of a Hardware Change                                | Free text the user wrote for themselves                         |
| Settings, logs, raw register values                       | Not observations                                                |

The mapping lists the fields it returns. A new field in Core stays private until
someone adds it.

Process names and device names come from other programs. They are shortened to 128
characters, stripped of control characters and returned only as data. The adapter
never places them in a tool description or an instruction.

### Threats

| Threat                                         | Handling                                                                                                     |
| ---------------------------------------------- | ------------------------------------------------------------------------------------------------------------ |
| Another user on the PC reads data              | ACL or directory mode, and the peer check                                                                    |
| Another user imitates the application          | The client checks the owner of the endpoint                                                                  |
| A web page or another machine connects         | No network endpoint exists                                                                                   |
| A sandboxed or low-integrity program connects  | Refused by the medium label on Windows. On macOS and Linux it depends on the sandbox                         |
| Another program of the same user reads data    | Accepted and stated in the confirmation. Such a program can already list processes and read the user's files |
| A client floods the endpoint                   | The [limits](#limits); the collector and database writes do not wait for a query                             |
| A process name carries instructions for the AI | Returned as data only. The user's AI client must handle it                                                   |
| A broken query crashes the application         | Size checked first, strict parsing, fuzz tests of the decoder, a failed query ends only its connection       |

## MCP adapter

One tool per query, with the prefix-free names from the issue: `get_capabilities`,
`get_hardware_info`, `get_current_metrics`, then `get_metric_history`,
`get_cooling_insight`, `get_process_usage` and `get_workload_periods`.

- All tools are marked read-only. The adapter offers no prompts, resources or
  server-side sampling.
- The tool list is fixed for a version. It does not depend on External Access or on
  the application running, so the client connects in any order. A call that cannot
  be answered returns a tool error with the code and a sentence the user can act
  on.
- Results are structured and have an output schema. The same JSON is in the text
  part for older clients.
- Diagnostics go to standard error. Nothing else may write to standard output.

**Both generations of MCP are needed.** The
[2026-07-28 specification](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning)
removed the `initialize` handshake, and a client that knows only older versions
cannot talk to a server that knows only the new one. `rmcp`, the official Rust SDK
(Apache-2.0), serves both. In a trial on Linux, one stdio
server answered an `initialize` client on 2025-06-18, a `server/discover` client,
and a direct call without either. The optimized trial binary was 1.8 MB, used
about 1.9 MB of private memory and exited when its input closed. The trial had no
IPC and was not part of the application's executable, so these numbers are a
lower bound. `rmcp` releases often and breaks its API in major versions, so it is
pinned and kept behind `app/mcp/`.

## Packaging and updates

- Setup text uses the installed executable's path. For an AppImage it uses the
  path of the AppImage file, because the inner path changes at every start. On
  macOS it is not offered while the application runs from a temporary quarantine
  path.
- An adapter keeps the executable in use, which can block an installer on
  Windows. The MCP specification tells clients to restart a server that exits, so
  ending the adapters once is not enough. The updater first writes an
  update-in-progress marker, then ends the `--mcp` processes of the same
  executable, then starts the installer. An `--mcp` process that finds the marker
  exits at once. The marker expires after 10 minutes and the application removes it
  at start, so a failed update does not block the adapter for good. A client that
  restarts the adapter in a loop can still hold the file for a moment. That case,
  and an installer run by hand, which has no such step, must be tested.
- Uninstalling leaves a dead entry in the AI client's configuration. The user
  guide explains how to remove it.

## Cost

Off means no endpoint, no event subscription and no stored snapshot. On and idle
means one listener and one reference to the latest snapshot. `current` reads
memory. `inventory` runs the existing inventory read once and keeps the result;
a second caller waits for the first. Only the drives are read each time, because
their free space changes.

History is the risk. The native database has one read lane, so a long external
query would delay the Insights screens. Each series is therefore up to three short
reads of its own, and the screens get their turn in between. Dropping the future of
a read cancels it in the database, so a client that leaves or runs out of time
stops its query.

Measure before release on each platform: application CPU and memory with External
Access off, on and under eight clients; collector interval and archive write time
under repeated maximum-size history queries; Insights load time beside one; and
start time and memory of the `--mcp` mode. With External Access off, the release
gates of [#3303](https://github.com/shm11C3/HardwareVisualizer/issues/3303) apply
unchanged.

## Work order

Each item is one issue and usually one pull request. The first two do not need the
GPUI application.

Item 1 also settles the condition in ADR 0039, decision 3. A small Windows GUI
executable that serves the item 1 tools over stdio is started by real AI clients.
Item 3 starts once the result is known. If the trial passes, item 3 adds the
`--mcp` mode. If it fails, item 3 builds a separate executable from the same crate,
and item 4 signs, installs and updates it.

| #   | Work                                                                                                                    | Needs                                       |
| --- | ----------------------------------------------------------------------------------------------------------------------- | ------------------------------------------- |
| 1   | `app/mcp/`: Phase 1 tools in both MCP generations with their queries, answered from generated data; the Windows trial   | This decision                               |
| 2   | The endpoint and its client on three platforms, peer checks and limits                                                  | 1                                           |
| 3   | Query service for `capabilities`, `inventory` and `current`; External Access settings; the `--mcp` mode or its fallback | 1 with the trial result, 2, GPUI foundation |
| 4   | Packages, updater, user guide in English and Japanese, README notes, tests with real clients on real machines           | 3, GPUI installers and updater              |
| 5   | Persistence: cancellation and recorded minutes; then `metric_history`                                                   | 3                                           |
| 6   | `process_usage` and `workload_periods`                                                                                  | 5, #3312                                    |
| 7   | `cooling_insight`                                                                                                       | 3, 5, the new Cooling verdict in #3303      |

Items 1 to 4 deliver Phases 0 and 1. Items 5 to 7 deliver Phase 2.
All seven are planned for v2.0.0, but none is a release gate: if GPUI and its
gates are ready first, the rest follows in 2.x.
Current readings alone answer few of the questions in the issue; history is what
an AI client cannot get elsewhere.

After that, and outside v2.0.0: decide from use of the MCP server whether to publish
HardvizAPI, and add version negotiation and documentation then.

## Not verified yet

- On Windows, a GUI executable answered one real AI client, the command line of
  Codex ([#3340](https://github.com/shm11C3/HardwareVisualizer/issues/3340)). That
  settled the condition in ADR 0039, decision 3. Claude Code and desktop clients,
  and whether a console window appears for a moment, must be tried before a release
  offers the switch.
- Sandboxed AI clients, such as Flatpak or macOS App Sandbox builds, may be unable
  to start the adapter or reach the socket.
- Whether Windows Installer closes adapters by itself when an MSI is run by hand.
- Which clients to list as supported. A client is named only after a test on that
  platform.

## References

- [MCP 2026-07-28, stdio transport](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio)
- [MCP 2026-07-28, versioning](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning)
- [Windows sensor service design](windows-sensor-service.md), the existing local
  IPC boundary
- [Microsoft: named pipe security](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights)
