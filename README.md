# WarpOss

WarpOss is a local fork of the open-source Warp client with an experimental pane workflow for coding agents.

The goal is simple: when a lead Codex or Claude session delegates work to subagents, those subagents should open in real Warp split panes instead of disappearing into background-only tasks. The lead session can spawn agents, send follow-up instructions, read their reports, and keep the work visible while it runs.

Current version: `0.1.0`

## What This Adds

- A `warp-agent-panes` MCP server for spawning Codex or Claude subagents.
- Real Warp split panes for subagent sessions.
- A pane layout that opens the first subagent to the side of the lead session, then stacks additional subagents vertically.
- File-backed agent coordination through per-agent inboxes and reports.
- Defensive command normalization for Codex model and reasoning-effort arguments.
- A local WarpOss build path that avoids App Group secure-state lookup issues in the unsigned OSS bundle.

## Repository Layout

- `app/src/terminal/agent_pane_requests.rs`: parses pane request markers and loads pending agent pane requests.
- `app/src/terminal/view.rs`: detects pane request markers in agent terminal output.
- `app/src/pane_group/mod.rs`: opens requested subagents in split panes.
- `scripts/warp-agent-panes-mcp.py`: MCP server used by Codex or Claude to request new Warp agent panes.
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

## Agent Files

The MCP server writes coordination files under:

```text
~/.warp-agent-panes/
```

Important subdirectories:

- `requests/`: pending pane launch requests consumed by WarpOss.
- `agents/`: agent metadata.
- `inboxes/`: lead-to-agent follow-up instructions.
- `reports/`: final agent reports.

## Versioning

This repo uses semver tags.

- `v0.1.0`: first public release of the experimental agent-pane workflow.

## License

Warp's UI framework crates, `warpui_core` and `warpui`, are licensed under the MIT license in `LICENSE-MIT`.

The rest of the code is licensed under AGPL v3 in `LICENSE-AGPL`, matching the upstream Warp repository.
