# WarpOss

WarpOss is a local fork of the open-source Warp client with an experimental pane workflow for coding agents.

The goal is simple: when a lead Codex or Claude session delegates work to subagents, those subagents should open in real Warp split panes instead of disappearing into background-only tasks. The lead session can spawn agents, send follow-up instructions, read their reports, and keep the work visible while it runs.

Current version: `0.2.2`

## What This Adds

- A `warp-agent-panes` MCP server for spawning Codex or Claude subagents through a Unix domain socket.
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

Then start Codex inside the WarpOss build and ask it to spawn subagents in separate panes.

Example prompt:

```text
We are working in /path/to/project.

Act as team lead. Spawn two independent subagents in separate Warp panes and coordinate with them through follow-ups.

Subagent 1: Researcher
Task: inspect the repo and produce exactly 5 top-priority product/features this project needs next. Include evidence from the repo and rank by impact.

Subagent 2: Reviewer
Task: audit the repo and produce exactly 10 important fixes. Order by severity then impact. For each fix include severity, issue, evidence, recommendation, validation steps, and user-facing consequence.

Wait for both reports, send follow-up questions if needed, then give me one consolidated prioritized summary.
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

The MCP helper also exposes `send_lead_message`, which lets a subagent send a question, permission request, or status update directly back into the lead pane instead of writing request files.

`spawn_agent_pane` identifies the active lead pane before launching subagents when `WARPOSS_PANE_ID` is not already available in the lead process environment. Subagents are instructed to write every mid-task checkpoint to their report file before pausing, so the lead can poll reports without scraping pane output.

## Agent Files

The MCP server writes coordination files under:

```text
~/.warp-agent-panes/
```

Important subdirectories:

- `agents/`: agent metadata.
- `inboxes/`: lead-to-agent follow-up instructions.
- `reports/`: checkpoint and final agent reports.

## Versioning

This repo uses semver tags.

- `v0.2.2`: fixes pane-agent coordination by identifying the active lead pane and requiring checkpoint reports to be written to report files.
- `v0.2.1`: adds direct subagent-to-lead messaging over the socket-backed MCP helper.
- `v0.2.0`: replaces file-based pane spawning with a Unix domain socket transport.
- `v0.1.0`: first public release of the experimental agent-pane workflow.

## License

Warp's UI framework crates, `warpui_core` and `warpui`, are licensed under the MIT license in `LICENSE-MIT`.

The rest of the code is licensed under AGPL v3 in `LICENSE-AGPL`, matching the upstream Warp repository.
