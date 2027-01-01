# hardviz-mcp

The local MCP server and the HardvizAPI query types behind it.

- Decisions: [ADR 0039](../../docs/adr/0039-hardviz-api-and-local-mcp-server.md)
- Design and work order: [Design Doc](../../docs/design/hardviz-api.md)

| Path                           | Owns                                                                                       |
| ------------------------------ | ------------------------------------------------------------------------------------------ |
| `src/query.rs`                 | The queries, their results, and `QueryService`, which the application implements           |
| `src/wire.rs`                  | The message format between the two ends, its version and size limits                       |
| `src/endpoint.rs`              | The application's end: limits on time and connections                                      |
| `src/client.rs`                | The MCP server's end                                                                       |
| `src/ipc/`                     | The Windows pipe and the Unix socket, and the check that both ends belong to the same user |
| `src/server.rs`                | The MCP tools                                                                              |
| `src/bin/hardviz-mcp-trial.rs` | The tools with generated data, to try AI clients. In no package                            |

This crate depends on no other crate in the workspace. The application maps Core's
data to the query types, so a new field in Core stays private until someone adds it
there.

Doc comments on the query types become the descriptions an AI client reads. Write
them for that reader.

## Tests

```bash
cargo nextest run -p hardviz-mcp
```

`tests/golden/` records each tool's schema and result. A difference there is a
change that users' AI clients see, and it also needs a new `VERSION` in
`src/wire.rs`. After an intended change, run the tests with
`UPDATE_GOLDEN=1` and review the diff.

## Try it with an AI client

```bash
cargo build -p hardviz-mcp --release
```

Register `target/release/hardviz-mcp-trial` as a local (stdio) MCP server without
arguments. All values are generated and named "Sample".

To include the connection to the application, start `hardviz-mcp-trial serve`,
which stands for the application, and register the server with the argument
`connect`.

For the readings of this PC, start a development build of the application, turn on
External Access in its settings, and register the server with the arguments
`connect HardwareVisualizerDev`.
