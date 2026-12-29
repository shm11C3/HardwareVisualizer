# HardvizAPI and a Local MCP Server

Status: accepted

Nothing described here is implemented. The record covers Phases 0 to 2 of
[#3246](https://github.com/shm11C3/HardwareVisualizer/issues/3246). Phase 3
waits for [#3214](https://github.com/shm11C3/HardwareVisualizer/issues/3214).
It assumes the single GPUI process of v2.0.0
([#3304](https://github.com/shm11C3/HardwareVisualizer/pull/3304), ADR 0038,
not merged yet). The queries, the threats and the work order are in the
[Design Doc](../design/hardviz-api.md).

The maintainer decided the scope on 2026-12-29: v2.0.0 aims to include Phases 0
to 2, but does not wait for them. What is not ready when the GPUI application
passes its release gates follows in a later 2.x release. In v2.0.0 the MCP server
comes before the API: HardvizAPI is built only as far as the MCP server needs it,
and opening it to other programs comes later.

## Context

Users want to ask their own AI client about their PC. Readings and history exist only inside the running
application. It owns the only collector, and the native database allows one owner
([ADR 0022](0022-prioritize-native-duckdb-archive-qualification.md)). Another
process therefore has to ask the application.

The Model Context Protocol (MCP) starts a local server as a child process of the
AI client and talks to it over standard input and output. That child runs as the
user, and its lifetime belongs to the client, not to HardwareVisualizer.

## Decision

1. **HardvizAPI is a read-only query boundary inside the running application.** It
   has fixed, typed queries. There is no SQL, no file access, no command and no
   write. It never starts a collector, wakes a sensor, elevates or creates
   demand for a reading. If the application is not running, there is no answer.
2. **The transport is local IPC for the same OS user.** A named pipe on Windows
   and a Unix domain socket on macOS and Linux. Both ends check that the other
   one belongs to the same user. There is no TCP port, not even on loopback.
3. **The MCP server is a mode of the application's own executable.** The AI
   client starts it with `--mcp`. That mode runs before any window, GPU,
   settings or database code, translates MCP tools to HardvizAPI queries, and
   exits when its input closes. It has no data of its own.
4. **External Access is off by default.** While it is off, the endpoint does not
   exist. Turning it off closes the endpoint and every open connection at once.
   The application enforces access, not the MCP server.
5. **One switch covers everything Phases 0 to 2 return**, process names included.
   The maintainer decided this on 2026-12-29. Process names show what a person does
   on the PC, so the text beside the switch names them, also in a release that does
   not return them yet. A kind of data beyond that text, such as Analysis Runs in
   Phase 3, needs its own decision on how to ask users who already turned it on.
6. **The application does not tell programs of the same user apart.** Any program
   running as the user can read what is switched on. A key in the client's
   configuration file would be readable by the same programs, so it would promise
   protection it cannot give. The setting says this in plain words.
7. **HardwareVisualizer still sends nothing off the machine** (DP-01). The user's
   AI client may forward what it reads to its provider. The setting says so
   before it can be turned on.
8. **The MCP tools are the public interface in v2.0.0; HardvizAPI is internal.** Its
   only client is the MCP server, which is the same executable. It is not
   documented for other programs, carries no compatibility promise, and can change
   in any release. Publishing it for scripts and other tools is a later decision
   with its own versioning rules, once the MCP server shows which queries are used.
9. **One new crate outside Core.** `hardviz/mcp/` holds the query types, the
   transport and the MCP adapter. It depends on no other crate in the workspace,
   so the compiler prevents it from reaching Core or the database. The
   application maps Core's data to the query types. Core does not know the crate.
10. **It ships in 2.x only.** Building it for the 1.x interface would mean writing
    the settings and the application side twice.

## Alternatives

| Alternative                                        | Why not selected                                                                                                                                                                                                                                |
| -------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| HTTP server on loopback                            | Other users and web pages opened on the machine can try the port. It needs a secret, origin checks and a port choice, all of which the OS already solves for a pipe or socket.                                                                  |
| MCP server inside the application, without a child | Local clients start a child process. A listening MCP endpoint would be the loopback server above.                                                                                                                                               |
| A separate companion executable                    | One more file to sign, install, update and find on three platforms. Inside an AppImage it has no stable path. It stays the fallback if the `--mcp` mode misses its start time or memory budget, and the crate boundary keeps that change small. |
| The MCP server opens the database read-only        | It would be a second owner beside the live one, which the project forbids, and it has no current readings.                                                                                                                                      |
| Serve from the Windows sensor service              | It is privileged, Windows only, and must not hold user data ([ADR 0029](0029-windows-sensor-service.md)).                                                                                                                                       |
| A headless background service that always answers  | It moves collection and the database out of the application, which is a much larger change. Close to Tray already keeps the application running.                                                                                                |
| Publish HardvizAPI in v2.0.0 as well               | It needs version negotiation, documentation and long-term compatibility before anyone has asked for a query the MCP server lacks.                                                                                                               |
| A crate for the API and another for MCP            | They separate two consumers, and there is only one. The split stays easy, because the query types do not use the MCP library.                                                                                                                   |
| A second switch for process data                   | It protects users who want to share readings but not program names. The maintainer chose the simpler setting: many questions, such as what slowed the PC down, need process names.                                                              |
| Approve each client separately                     | See decision 6. The client's name is reported by the client itself. The setting shows it as information, not as an identity.                                                                                                                    |

## Consequences

- The names and results of the MCP tools are what users and their clients come to
  rely on, so changing them needs care. The queries behind them can change freely.
- Scripts and other tools wait. They can use the MCP server meanwhile.
- Users see one more HardwareVisualizer process for each connected AI client.
- A running `--mcp` process keeps the installed executable in use. The updater
  has to end those processes before it starts the installer.
- A PC on which HardwareVisualizer is closed cannot be asked about yesterday.
- History queries share one database read lane with the Insights screens, so
  external queries need a limit and real cancellation before Phase 2 ships.
- The MCP library (`rmcp`) becomes a dependency of the application.
- When this is accepted, the network and permission notes in the README and the
  user documentation describe External Access before it ships.
