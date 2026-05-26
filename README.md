# WarpOss

WarpOss is a local fork of the open-source Warp client with an experimental pane workflow for coding agents.

The goal is simple: when a lead Codex or Claude session delegates work to subagents, those subagents should open in real Warp split panes instead of disappearing into background-only tasks. The lead session can spawn agents, send follow-up instructions, read their reports, and keep the work visible while it runs.

Current version: `0.2.4`

## What This Adds

- A `warp-agent-panes` MCP server for spawning and coordinating Codex or Claude subagents through a Unix domain socket.
- Real Warp split panes for subagent sessions.
- A pane layout that opens the first subagent to the side of the lead session, then stacks additional subagents vertically.
- File-backed agent coordination through per-agent inboxes and reports.
- Defensive command normalization for Codex model and reasoning-effort arguments.
- A local WarpOss build path that avoids App Group secure-state lookup issues in the unsigned OSS bundle.

## Repository Layout

- `app/src/warposs_socket.rs`: runs the WarpOss Unix socket server and dispatches JSON-RPC pane requests.
- `app/src/pane_group/mod.rs`: opens requested subagents in split panes and tracks socket pane ids.
- `scripts/warp-agent-panes-mcp.py`: MCP server used by Codex or Claude to request new Warp agent panes through the socket.
- `crates/warp_core/src/paths.rs`: local OSS secure-state adjustment.

## Build

This fork follows the upstream Warp build requirements. On macOS, install Xcode and the Rust toolchain used by `rust-toolchain.toml`.

```sh
cargo build -p warp --bin warp-oss --features gui,local_claude_codex_child_harnesses
```

To run the local app bundle after building:

```sh
cp target/debug/warp-oss target/debug/bundle/osx/WarpOss.app/Contents/MacOS/warp-oss
codesign --force --deep --sign - target/debug/bundle/osx/WarpOss.app
open -n target/debug/bundle/osx/WarpOss.app
```

## MCP Setup

Add the MCP server to your Codex config:

```toml
[mcp_servers.warp-agent-panes]
command = "/absolute/path/to/warposs/scripts/warp-agent-panes-mcp.py"
```

Then start Codex inside the WarpOss build and ask it to use subagents when useful. The pane, checkpoint, polling, and follow-up mechanics are handled by the MCP helper and standing Codex instructions.

Example prompt:

```text
We are working in /path/to/project.

Analyze this repo and produce a prioritized implementation plan. Use subagents if useful.
```

## Socket API

WarpOss listens on `/tmp/warposs.sock` by default. The socket path is injected into every new pane as `WARPOSS_SOCKET_PATH`, and each pane also receives a stable `WARPOSS_PANE_ID`.

The socket uses newline-delimited JSON-RPC:

```json
{"id":"request-id","method":"pane.split","params":{"command":"echo hello","cwd":"/tmp","caller_pane_id":"pane-id"}}
```

Responses use this shape:

```json
{"id":"request-id","ok":true,"result":{"pane_id":"new-pane-id","caller_pane_id":"lead-pane-id"}}
```

Implemented methods:

- `pane.identify_active`: return a stable socket id for the active pane.
- `pane.split`: open a split pane with a command and working directory.
- `pane.send_keys`: send text to a pane.
- `pane.close`: close a pane.

The MCP helper exposes higher-level workflow tools on top of the socket:

- `spawn_agent_team`: start a lead-managed multi-agent workflow from a plain task.
- `wait_for_agent_reports`: poll agent report files and queued lead messages until checkpoint, final content, or an agent escalation is available.
- `send_agent_followups`: route lead answers to multiple agents and notify their panes.
- `send_lead_message`: queue a subagent question, permission request, or status update for the lead without typing raw text into the lead chat.
- `read_lead_messages`: read queued subagent-to-lead messages directly.

`spawn_agent_pane` identifies the active lead pane before launching subagents when `WARPOSS_PANE_ID` is not already available in the lead process environment. Subagents are instructed to write every mid-task checkpoint to their report file before pausing, so the lead can poll reports without scraping pane output.

## Agent Files

The MCP server writes coordination files under:

```text
~/.warp-agent-panes/
```

Important subdirectories:

- `agents/`: agent metadata.
- `inboxes/`: lead-to-agent follow-up instructions.
- `lead-messages/`: queued subagent-to-lead questions, permission requests, and status updates.
- `reports/`: checkpoint and final agent reports.

## Versioning

This repo uses semver tags.

- `v0.2.4`: routes subagent-to-lead messages through an internal queue instead of raw typed input in the lead pane.
- `v0.2.3`: bakes the multi-agent coordination loop into MCP tools and standing instructions so prompts can stay task-focused.
- `v0.2.2`: fixes pane-agent coordination by identifying the active lead pane and requiring checkpoint reports to be written to report files.
- `v0.2.1`: adds direct subagent-to-lead messaging over the socket-backed MCP helper.
- `v0.2.0`: replaces file-based pane spawning with a Unix domain socket transport.
- `v0.1.0`: first public release of the experimental agent-pane workflow.

## License

Warp's UI framework crates, `warpui_core` and `warpui`, are licensed under the MIT license in `LICENSE-MIT`.

The rest of the code is licensed under AGPL v3 in `LICENSE-AGPL`, matching the upstream Warp repository.
