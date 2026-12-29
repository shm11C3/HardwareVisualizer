# HardvizAPI and MCP Server Design

Status: proposed under
[ADR 0039](../adr/0039-hardviz-api-and-local-mcp-server.md). Nothing is
implemented. Tracks [#3246](https://github.com/shm11C3/HardwareVisualizer/issues/3246),
Phases 0 to 2.

## Product claim

A user can turn on External Access, connect an AI client they already use, and
get answers based on the same readings HardwareVisualizer shows, including when
a reading is missing, old or not supported.

## Processes

```mermaid
flowchart LR
  subgraph client["AI client, chosen by the user"]
    ai["Client"]
  end
  subgraph adapter["HardwareVisualizer --mcp, one per client"]
    mcp["hardviz/mcp"] --> apiclient["hardviz/api client"]
  end
  subgraph app["HardwareVisualizer, one per user"]
    endpoint["hardviz/api endpoint"] --> queries["Query service"]
    queries --> live["Latest snapshot"]
    queries --> facts["Hardware inventory"]
    queries --> db["Database dispatch"]
    collector["Core collector"] --> live
  end
  script["Script or CLI, later"] -.-> endpoint
  ai <-->|"MCP over stdio"| mcp
  apiclient <-->|"Pipe or socket, same user"| endpoint
```

| Concern                                                  | Owner                                   |
| -------------------------------------------------------- | --------------------------------------- |
| Readings, history, analysis                              | Core, unchanged                         |
| Contract types, framing, endpoint, peer check, client    | `hardviz/api/`                          |
| Mapping Core data to the contract, access policy, limits | Application, outside its interface code |
| External Access preference                               | Application, in `settings.json`         |
| MCP protocol, tool names and descriptions                | `hardviz/mcp/`                          |
| Starting and ending the `--mcp` process                  | The AI client                           |

`hardviz/api/` depends on no other crate in the workspace. The endpoint takes the
query service as a trait, so the contract, transport and adapter can be built and
tested against generated data before the GPUI application is ready.

## Transport

**One connection carries one query.** The client connects, sends its query,
reads the answer and disconnects. This removes reconnection, multiplexing and
stale session state. Turning access off applies to the next query without extra
work, and closing the connection is the cancellation signal.

Messages are a 32-bit length followed by JSON, the framing the sensor service
already uses. The length is checked before memory is allocated.

| Platform | Endpoint                                                                              | Who may connect                                                                                                                            |
| -------- | ------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| Windows  | Named pipe whose name contains the application identifier and the user's SID          | An explicit ACL for that SID only, network callers denied, `PIPE_REJECT_REMOTE_CLIENTS`, first-instance protection, medium integrity label |
| Linux    | Socket in `/run/user/<uid>/<identifier>/`, otherwise in `~/.config/<identifier>/run/` | Directory mode 0700, and the peer's user id must match                                                                                     |
| macOS    | Socket in `~/Library/Application Support/<identifier>/run/`                           | Directory mode 0700, and the peer's user id must match                                                                                     |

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

Starting values, kept as constants in `hardviz/api/` and confirmed by
measurement before release.

| Limit                                 | Value                                        |
| ------------------------------------- | -------------------------------------------- |
| Query size / answer size              | 16 KiB / 1 MiB                               |
| Connections at once                   | 8, further ones get `busy`                   |
| Time to send a query after connecting | 2 seconds                                    |
| Time for one answer                   | 10 seconds                                   |
| History queries running at once       | 1, further ones wait within their 10 seconds |
| Points per series                     | 120 by default, 1,000 at most                |
| Series per query                      | 8                                            |
| Processes or periods per answer       | 20 by default, 100 at most                   |

## Contract

### Versions

Every query carries the contract version as `major.minor`, and every answer
carries the application version and its contract version.

- A different major version is refused with `incompatible_version`, naming both
  versions. The adapter tells the user to restart the AI client, because the
  usual cause is an adapter that is older than the updated application.
- A minor version only adds: queries, optional fields, metrics or enum values. A
  client ignores fields it does not know and reads an unknown enum value as
  `unknown`.
- The endpoint refuses a query field it does not know instead of ignoring it. An
  ignored filter would return a wrong answer that looks right.

Golden files of every query and answer are checked in CI, so a contract change
is visible in review.

### Queries

| Query              | Answer                                                                                                    | Switch    | Phase |
| ------------------ | --------------------------------------------------------------------------------------------------------- | --------- | ----- |
| `capabilities`     | Versions, platform, which data is switched on, metrics with their support state, history range and limits | Main      | 1     |
| `inventory`        | CPU, memory, GPUs, motherboard, drives                                                                    | Main      | 1     |
| `current`          | Latest value of the chosen metrics                                                                        | Main      | 1     |
| `metric_history`   | Series for chosen metrics over an explicit time range                                                     | Main      | 2     |
| `cooling_insight`  | The Cooling Insight verdict with its baseline, comparison dates and limits                                | Main      | 2     |
| `process_usage`    | Top processes, now or over a time range                                                                   | Processes | 2     |
| `workload_periods` | Workload Periods in a time range                                                                          | Processes | 2     |

### Metrics

The unit is part of the metric and never follows a display setting. Temperatures
are always Celsius.

| Metric                                                 | Unit        | Subject | History |
| ------------------------------------------------------ | ----------- | ------- | ------- |
| `cpu.usage`, `memory.usage`                            | percent     | Machine | Yes     |
| `cpu.temperature`                                      | celsius     | Machine | Yes     |
| `cpu.power`, `gpu.power`, `ane.power`, `package.power` | watt        | Machine | Yes     |
| `gpu.usage`                                            | percent     | GPU     | Yes     |
| `gpu.temperature`                                      | celsius     | GPU     | Yes     |
| `gpu.memory.dedicated`                                 | byte        | GPU     | Yes     |
| `gpu.clock.core`, `gpu.clock.memory`                   | megahertz   | GPU     | Yes     |
| `gpu.fan.level`                                        | percent     | GPU     | No      |
| `gpu.clock.limits`                                     | reason list | GPU     | No      |
| `motherboard.temperature`                              | celsius     | Sensor  | No      |
| `motherboard.fan`                                      | rpm         | Sensor  | Yes     |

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

Core has a support state for CPU power, motherboard fans and GPU clocks only. A
missing CPU temperature is therefore `unknown` at first. It is not reported as
unsupported until Core can say so.

### Time

- All times are UTC in RFC 3339 form. The answer also names the PC's time zone
  offset, so a client can understand "yesterday".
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
  below the archive's one minute.
- Each point has the average, minimum and maximum of its bucket, and how many of
  its minutes were recorded. A gap stays a gap. The archive keeps only the average
  for motherboard fans, so their points have no minimum or maximum.
- The answer says when recording is off, when the range starts before the oldest
  record, and when the history is unavailable. None of these is an empty series.
- Minute data cannot show short stalls or frame times. The tool description says
  so, because an AI client would otherwise try.
- A Workload Period is an observation at minute resolution, not the time a
  program ran.

### Device identity

Live GPU ids and the archive use different keys
([ADR 0016](../adr/0016-gpu-attribution-on-the-performance-screen.md)): the live
stream has ids such as a Windows device instance path, and the archive selects
by name.

- The contract does not expose internal ids. They change with the driver path and
  describe the machine more than a client needs. The application gives each GPU a
  short id such as `gpu-1`, valid until it restarts.
- Every GPU also has its name. History is keyed by that name. When two GPUs share
  one name, the answer says that their history is combined.
- `inventory` and `current` are not joined for the client. Their GPUs match only
  by a name that is unique on both sides, the rule of ADR 0016.
- A motherboard sensor is identified by its source and its name together.

### Errors

| Code                   | Meaning                                                          |
| ---------------------- | ---------------------------------------------------------------- |
| `not_ready`            | The application is starting and has no snapshot yet              |
| `access_denied`        | The data is not switched on; names the switch                    |
| `invalid_query`        | Unknown metric, reversed range, too many points; names the field |
| `incompatible_version` | See [Versions](#versions)                                        |
| `history_unavailable`  | The database is closed, converting or failed                     |
| `busy`, `timeout`      | A limit was reached                                              |
| `internal`             | Logged in the application; the answer has no internal text       |

The client adds `app_unavailable` when it cannot connect. That means the
application is not running or External Access is off. The endpoint does not exist
in either case, so the message names both.

## Access and privacy

### Settings

One section, External Access, with:

- the main switch. The text beside it says that programs running under this
  account can read the data, and that an AI client may send it to its provider;
- the process switch, available only while the main switch is on;
- the last query time and the name the client gave itself, kept in memory only;
- setup text for supported clients with the correct path filled in, and a copy
  button. The application does not edit other programs' configuration.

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

| Threat                                         | Handling                                                                                                |
| ---------------------------------------------- | ------------------------------------------------------------------------------------------------------- |
| Another user on the PC reads data              | ACL or directory mode, and the peer check                                                               |
| Another user imitates the application          | The client checks the owner of the endpoint                                                             |
| A web page or another machine connects         | No network endpoint exists                                                                              |
| A sandboxed or low-integrity program connects  | Refused by the medium label on Windows. On macOS and Linux it depends on the sandbox                    |
| Another program of the same user reads data    | Accepted and stated in the setting. Such a program can already list processes and read the user's files |
| A client floods the endpoint                   | The [limits](#limits); the collector and database writes do not wait for a query                        |
| A process name carries instructions for the AI | Returned as data only. The user's AI client must handle it; the process switch is off by default        |
| A broken query crashes the application         | Size checked first, strict parsing, fuzz tests of the decoder, a failed query ends only its connection  |

## MCP adapter

One tool per query, with the prefix-free names from the issue: `get_capabilities`,
`get_hardware_info`, `get_current_metrics`, then `get_metric_history`,
`get_cooling_insight`, `get_process_usage` and `get_workload_periods`.

- All tools are marked read-only. The adapter offers no prompts, resources or
  server-side sampling.
- The tool list is fixed for a version. It does not depend on the switches or on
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
(Apache-2.0), serves both. In a trial with version 3.17.1 on Linux, one stdio
server answered an `initialize` client on 2025-06-18, a `server/discover` client,
and a direct call without either. The optimized trial binary was 1.8 MB, used
about 1.9 MB of private memory and exited when its input closed. The trial had no
IPC and was not part of the application's executable, so these numbers are a
lower bound. `rmcp` releases often and breaks its API in major versions, so it is
pinned and kept behind `hardviz/mcp/`.

## Packaging and updates

- Setup text uses the installed executable's path. For an AppImage it uses the
  path of the AppImage file, because the inner path changes at every start. On
  macOS it is not offered while the application runs from a temporary quarantine
  path.
- An adapter keeps the executable in use, which can block an installer on
  Windows. Before the updater starts an installer, it ends the `--mcp` processes
  of the same executable. The MCP specification tells clients to restart a server
  that exits. An installer run by hand has no such step and must be tested.
- Uninstalling leaves a dead entry in the AI client's configuration. The user
  guide explains how to remove it.

## Cost

Off means no endpoint, no event subscription and no stored snapshot. On and idle
means one listener and one reference to the latest snapshot. `current` reads
memory. `inventory` runs the existing inventory read once and keeps the result;
a second caller waits for the first.

History is the risk. The native database has one read lane, so a long external
query delays the Insights screens. The dispatch functions create their own
cancellation tokens, so a caller cannot stop a query today. Phase 2 therefore
starts with two changes to persistence: pass a cancellation token through
dispatch, and return the number of recorded minutes, which the queries compute
and then drop.

Measure before release on each platform: application CPU and memory with External
Access off, on and under eight clients; collector interval and archive write time
under repeated maximum-size history queries; Insights load time beside one; and
start time and memory of the `--mcp` mode. With External Access off, the release
gates of [#3303](https://github.com/shm11C3/HardwareVisualizer/issues/3303) apply
unchanged.

## Work order

Each item is one issue and usually one pull request. The first two do not need the
GPUI application.

| #   | Work                                                                                                                       | Needs                               |
| --- | -------------------------------------------------------------------------------------------------------------------------- | ----------------------------------- |
| 1   | `hardviz/api/`: contract, golden files, endpoint and client on three platforms, peer checks, limits, generated data source | This decision                       |
| 2   | `hardviz/mcp/`: Phase 1 tools, both MCP generations, tested against the generated source                                   | 1                                   |
| 3   | Query service for `capabilities`, `inventory` and `current`; External Access settings; the `--mcp` mode                    | 2, GPUI foundation                  |
| 4   | Packages, updater, user guide in English and Japanese, README notes, tests with real clients on real machines              | 3, GPUI installers and updater      |
| 5   | Persistence: cancellation and recorded minutes; then `metric_history`                                                      | 3                                   |
| 6   | `process_usage` and `workload_periods` with the process switch                                                             | 5, #3312                            |
| 7   | `cooling_insight`                                                                                                          | 3, the new Cooling verdict in #3303 |

Items 1 to 4 deliver Phases 0 and 1. Items 5 to 7 deliver Phase 2.
The recommendation is to include all seven in v2.0.0 without making them a
release gate: if GPUI and its gates are ready first, items 5 to 7 follow in 2.x.
Current readings alone answer few of the questions in the issue; history is what
an AI client cannot get elsewhere.

## Not verified yet

- The application is a Windows GUI executable. It should use the pipes its parent
  gives it, but this has not been tried with real clients.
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
