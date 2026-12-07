# opensolar-mcp-server — read-only MCP server (voice AI, Phase A)

A stdio sidecar that wraps the daemon's existing `GET /api/v1/*` routes as
MCP tools, so any MCP client (Claude, Grok, ChatGPT, Muse) can read the
system. No write tool exists in this server at all.

## Tools (exactly eight — pinned by test)

| Tool | Daemon route |
|---|---|
| `get_metrics` | `GET /api/v1/metrics` |
| `get_totals` | `GET /api/v1/totals` |
| `get_history` | `GET /api/v1/history` (+ optional `from`/`to`/`step`) |
| `get_forecast` | `GET /api/v1/forecast` |
| `get_settings` | `GET /api/v1/settings` (read-only copy) |
| `get_alerts` | `GET /api/v1/alerts/events` (up to 50) |
| `get_sys_status` | `GET /api/v1/sys/status` |
| `switch_view` | no daemon call — validates the view and returns a `/?layout=1&view=<name>` deep link for the client to open |

## Read-only by construction

- The daemon client has exactly one HTTP helper and it can only issue
  GET. There is no POST/PUT/DELETE helper anywhere in this crate.
- `switch_view` performs no I/O: it is a UI navigation instruction.
- The integration test (`tests/mcp_stdio.rs`) records every HTTP request
  the server makes and asserts all of them are GETs, and pins the exact
  eight-tool list.

## Staleness

`get_metrics` surfaces the daemon's `stale` / `age_seconds` fields as a
plain-language header. A stale snapshot's readings are unknown, never a
frozen number read as live.

## Run

```sh
cargo run -p opensolar-mcp-server -- --daemon-url http://127.0.0.1:18081
```

Also honours `OPENSOLAR_DAEMON_URL`. Speaks MCP `2024-11-05` over stdio
(newline-delimited JSON-RPC 2.0). Configure any MCP client with the
command above as a stdio server.
