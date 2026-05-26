#!/usr/bin/env python3
import errno
import json
import os
import shlex
import socket
import stat
import sys
import time
import uuid
from pathlib import Path


DEFAULT_SOCKET_PATH = "/tmp/warposs.sock"
SOCKET_ENV_VAR = "WARPOSS_SOCKET_PATH"
PANE_ID_ENV_VAR = "WARPOSS_PANE_ID"
ROOT = Path.home() / ".warp-agent-panes"
AGENTS = ROOT / "agents"
REPORTS = ROOT / "reports"
INBOXES = ROOT / "inboxes"
OUTPUT_FRAMING = "headers"


def ensure_dirs():
    for path in (AGENTS, REPORTS, INBOXES):
        path.mkdir(parents=True, exist_ok=True)


def socket_path():
    path = os.environ.get(SOCKET_ENV_VAR, "").strip()
    return path or DEFAULT_SOCKET_PATH


def validate_socket_path(path):
    st = os.stat(path)
    if not stat.S_ISSOCK(st.st_mode):
        raise RuntimeError(f"Path exists at {path} but is not a Unix socket")
    if st.st_uid != os.getuid():
        raise RuntimeError(f"Socket at {path} is not owned by the current user")
    if st.st_mode & 0o077:
        raise RuntimeError(f"Socket at {path} is not owner-only")


def connect_socket_with_retry(path):
    last_error = None
    for attempt in range(10):
        try:
            validate_socket_path(path)
            client = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            try:
                client.connect(path)
                return client
            except OSError:
                client.close()
                raise
        except OSError as exc:
            last_error = exc
            if exc.errno in {
                errno.ENOENT,
                errno.ECONNREFUSED,
                errno.EAGAIN,
                errno.EWOULDBLOCK,
            } and attempt < 9:
                time.sleep(0.2)
                continue
            raise RuntimeError(f"Failed to connect to WarpOss socket at {path}: {exc}") from exc
        except RuntimeError:
            raise
    raise RuntimeError(f"Failed to connect to WarpOss socket at {path}: {last_error}")


def warposs_rpc(method, params):
    request_id = str(uuid.uuid4())
    request = {"id": request_id, "method": method, "params": params}
    path = socket_path()

    with connect_socket_with_retry(path) as client:
        payload = json.dumps(request, separators=(",", ":")).encode("utf-8") + b"\n"
        client.sendall(payload)
        response = b""
        while not response.endswith(b"\n"):
            chunk = client.recv(65536)
            if not chunk:
                break
            response += chunk

    if not response:
        raise RuntimeError("WarpOss socket closed before sending a response")

    message = json.loads(response.decode("utf-8"))
    if message.get("id") != request_id:
        raise RuntimeError("WarpOss socket returned a mismatched response id")
    if not message.get("ok"):
        error = message.get("error") or {}
        code = error.get("code") or "unknown_error"
        text = error.get("message") or "Unknown WarpOss socket error"
        raise RuntimeError(f"{code}: {text}")
    return message.get("result") or {}


def shell_join(parts):
    return " ".join(shlex.quote(str(part)) for part in parts if part is not None and str(part) != "")


def codex_model_and_effort(raw_model):
    raw_model = (raw_model or "").strip()
    if not raw_model:
        return "gpt-5.3-codex", "medium"

    parts = raw_model.split()
    if len(parts) > 1 and parts[-1] in {"none", "minimal", "low", "medium", "high", "xhigh"}:
        return " ".join(parts[:-1]), parts[-1]
    return raw_model, None


def agent_prompt(
    agent_id,
    role,
    task,
    cwd,
    report_file,
    inbox_file,
    lead_pane_id,
    extra_instructions,
):
    pieces = [
        "You are an independent coding subagent running in your own Warp pane.",
        f"Agent id: {agent_id}",
        f"Role: {role}",
        f"Working directory: {cwd}",
        f"Team lead pane id: {lead_pane_id or 'unavailable'}",
        "",
        "Task:",
        task.strip(),
        "",
        "Operating rules:",
        "- Work independently and show useful progress in this pane.",
        f"- Write every status update, checkpoint report, permission request, and final report to {report_file} before pausing.",
        "- Append checkpoint sections to the report file so the lead can read progress without scraping pane output.",
        f"- Check {inbox_file} before major decisions and when blocked; it may contain follow-up instructions from the lead.",
        "- If you need permission, clarification, or escalation from the lead, call the warp-agent-panes send_lead_message tool with your agent_id and message.",
        "- Do not create or use request files or request directories for lead communication.",
        "- If you make code changes, verify them when practical and include exact commands/results in the final report.",
        "- Do not claim completion until the final report file has been written.",
    ]
    if extra_instructions:
        pieces.extend(["", "Extra instructions:", extra_instructions.strip()])
    return "\n".join(pieces)


def build_command(args, agent_id, report_file, inbox_file):
    agent = args.get("agent", "codex")
    cwd = os.path.abspath(os.path.expanduser(args.get("cwd") or os.getcwd()))
    role = args.get("role") or "worker"
    task = args["task"]
    extra = args.get("extra_instructions") or ""
    lead_pane_id = args.get("_lead_pane_id") or os.environ.get(PANE_ID_ENV_VAR)

    if args.get("launch_command"):
        return args["launch_command"], cwd, role, agent

    prompt = agent_prompt(agent_id, role, task, cwd, report_file, inbox_file, lead_pane_id, extra)
    model = args.get("model") or ("gpt-5.3-codex" if agent == "codex" else "")

    if agent == "claude":
        command = f"cd {shlex.quote(cwd)} && " + shell_join(
            ["claude", "--model", model if model else None, prompt]
        )
    else:
        model, effort = codex_model_and_effort(args.get("model"))
        sandbox = args.get("sandbox") or "danger-full-access"
        approval = args.get("approval_policy") or "never"
        command = shell_join(
            [
                "codex",
                "-C",
                cwd,
                "-m",
                model,
                "-c",
                f"model_reasoning_effort={json.dumps(effort)}" if effort else None,
                "-s",
                sandbox,
                "-a",
                approval,
                prompt,
            ]
        )
    return command, cwd, role, agent


def write_json(path, payload):
    path.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def spawn_agent_pane(args):
    ensure_dirs()
    agent_id = args.get("agent_id") or f"agent_{uuid.uuid4().hex[:12]}"
    if not all(ch.isalnum() or ch in "-_" for ch in agent_id):
        raise ValueError("agent_id may only contain letters, numbers, '-' and '_'")

    report_file = Path(args.get("report_file") or (REPORTS / f"{agent_id}.md")).expanduser()
    inbox_file = Path(args.get("inbox_file") or (INBOXES / f"{agent_id}.md")).expanduser()
    report_file.parent.mkdir(parents=True, exist_ok=True)
    inbox_file.parent.mkdir(parents=True, exist_ok=True)
    if not inbox_file.exists():
        inbox_file.write_text("# Follow-up instructions\n\n", encoding="utf-8")

    lead_pane_id = os.environ.get(PANE_ID_ENV_VAR)
    if not lead_pane_id:
        lead_pane_id = warposs_rpc("pane.identify_active", {}).get("pane_id")
    args["_lead_pane_id"] = lead_pane_id
    command, cwd, role, agent = build_command(args, agent_id, report_file, inbox_file)
    result = warposs_rpc(
        "pane.split",
        {
            "command": command,
            "cwd": cwd,
            "caller_pane_id": lead_pane_id,
        },
    )
    pane_id = result.get("pane_id")
    lead_pane_id = result.get("caller_pane_id") or lead_pane_id

    registry = {
        "id": agent_id,
        "agent": agent,
        "role": role,
        "cwd": cwd,
        "lead_pane_id": lead_pane_id,
        "pane_id": pane_id,
        "report_file": str(report_file),
        "inbox_file": str(inbox_file),
        "task": args["task"],
        "created_at": int(time.time()),
    }
    write_json(AGENTS / f"{agent_id}.json", registry)

    return (
        f"Warp opened a real {agent} subagent pane for {agent_id}.\n"
        f"Pane id: {pane_id}\n"
        f"Report file: {report_file}\n"
        f"Inbox file: {inbox_file}"
    )


def read_agent_report(args):
    agent_id = args["agent_id"]
    registry_path = AGENTS / f"{agent_id}.json"
    if not registry_path.exists():
        raise ValueError(f"unknown agent_id: {agent_id}")
    registry = json.loads(registry_path.read_text(encoding="utf-8"))
    report_file = Path(registry["report_file"])
    if not report_file.exists():
        return f"No report has been written yet for {agent_id}. Expected: {report_file}"
    return report_file.read_text(encoding="utf-8")


def send_agent_followup(args):
    agent_id = args["agent_id"]
    registry_path = AGENTS / f"{agent_id}.json"
    if not registry_path.exists():
        raise ValueError(f"unknown agent_id: {agent_id}")
    registry = json.loads(registry_path.read_text(encoding="utf-8"))
    inbox_file = Path(registry["inbox_file"])
    inbox_file.parent.mkdir(parents=True, exist_ok=True)
    with inbox_file.open("a", encoding="utf-8") as handle:
        handle.write(f"\n## {time.strftime('%Y-%m-%d %H:%M:%S')}\n\n{args['message'].strip()}\n")
    pane_id = registry.get("pane_id")
    if pane_id:
        warposs_rpc(
            "pane.send_keys",
            {
                "pane_id": pane_id,
                "keys": "Check your WarpOss inbox for new lead follow-up instructions.\r",
            },
        )
    return f"Appended follow-up for {agent_id} to {inbox_file}."


def send_lead_message(args):
    agent_id = args["agent_id"]
    registry_path = AGENTS / f"{agent_id}.json"
    if not registry_path.exists():
        raise ValueError(f"unknown agent_id: {agent_id}")
    registry = json.loads(registry_path.read_text(encoding="utf-8"))
    lead_pane_id = registry.get("lead_pane_id") or os.environ.get(PANE_ID_ENV_VAR)
    if not lead_pane_id:
        raise ValueError(f"agent {agent_id} has no recorded lead pane id")

    message = " ".join(args["message"].strip().split())
    if not message:
        raise ValueError("message may not be empty")
    text = f"[WarpOss agent message from {agent_id}] {message}\r"
    warposs_rpc("pane.send_keys", {"pane_id": lead_pane_id, "keys": text})
    return f"Sent message from {agent_id} to lead pane {lead_pane_id}."


def list_agents(_args):
    ensure_dirs()
    agents = []
    for path in sorted(AGENTS.glob("*.json")):
        try:
            agents.append(json.loads(path.read_text(encoding="utf-8")))
        except Exception:
            continue
    if not agents:
        return "No Warp pane agents have been registered."
    return json.dumps(agents, indent=2, sort_keys=True)


TOOLS = {
    "spawn_agent_pane": {
        "fn": spawn_agent_pane,
        "description": "Open a real Warp split pane running an independent Codex or Claude subagent.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "task": {"type": "string"},
                "role": {"type": "string"},
                "agent": {"type": "string", "enum": ["codex", "claude"], "default": "codex"},
                "model": {"type": "string"},
                "cwd": {"type": "string"},
                "approval_policy": {"type": "string", "default": "never"},
                "sandbox": {"type": "string", "default": "danger-full-access"},
                "extra_instructions": {"type": "string"},
                "agent_id": {"type": "string"},
                "report_file": {"type": "string"},
                "inbox_file": {"type": "string"},
                "launch_command": {"type": "string"},
            },
            "required": ["task"],
        },
    },
    "read_agent_report": {
        "fn": read_agent_report,
        "description": "Read the final report file for a Warp pane agent.",
        "inputSchema": {
            "type": "object",
            "properties": {"agent_id": {"type": "string"}},
            "required": ["agent_id"],
        },
    },
    "send_agent_followup": {
        "fn": send_agent_followup,
        "description": "Append follow-up instructions to a Warp pane agent's inbox file.",
        "inputSchema": {
            "type": "object",
            "properties": {"agent_id": {"type": "string"}, "message": {"type": "string"}},
            "required": ["agent_id", "message"],
        },
    },
    "send_lead_message": {
        "fn": send_lead_message,
        "description": "Send a question, permission request, or status update directly into the lead agent pane.",
        "inputSchema": {
            "type": "object",
            "properties": {"agent_id": {"type": "string"}, "message": {"type": "string"}},
            "required": ["agent_id", "message"],
        },
    },
    "list_agents": {
        "fn": list_agents,
        "description": "List Warp pane agents and their report/inbox files.",
        "inputSchema": {"type": "object", "properties": {}},
    },
}


def read_message():
    global OUTPUT_FRAMING
    first = sys.stdin.buffer.readline()
    if not first:
        return None
    if first.lower().startswith(b"content-length:"):
        OUTPUT_FRAMING = "headers"
        length = int(first.split(b":", 1)[1].strip())
        while True:
            line = sys.stdin.buffer.readline()
            if line in (b"\r\n", b"\n", b""):
                break
        body = sys.stdin.buffer.read(length)
        return json.loads(body.decode("utf-8"))
    if first.strip():
        OUTPUT_FRAMING = "lines"
        return json.loads(first.decode("utf-8"))
    return read_message()


def send_message(message):
    body = json.dumps(message, separators=(",", ":")).encode("utf-8")
    if OUTPUT_FRAMING == "lines":
        sys.stdout.buffer.write(body + b"\n")
    else:
        sys.stdout.buffer.write(f"Content-Length: {len(body)}\r\n\r\n".encode("ascii"))
        sys.stdout.buffer.write(body)
    sys.stdout.buffer.flush()


def result(request_id, payload):
    send_message({"jsonrpc": "2.0", "id": request_id, "result": payload})


def error(request_id, code, message):
    send_message({"jsonrpc": "2.0", "id": request_id, "error": {"code": code, "message": message}})


def handle(message):
    method = message.get("method")
    request_id = message.get("id")
    try:
        if method == "initialize":
            protocol_version = (message.get("params") or {}).get("protocolVersion") or "2025-06-18"
            result(
                request_id,
                {
                    "protocolVersion": protocol_version,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "warp-agent-panes", "version": "0.2.2"},
                },
            )
        elif method == "tools/list":
            result(
                request_id,
                {
                    "tools": [
                        {
                            "name": name,
                            "description": spec["description"],
                            "inputSchema": spec["inputSchema"],
                        }
                        for name, spec in TOOLS.items()
                    ]
                },
            )
        elif method == "tools/call":
            params = message.get("params") or {}
            name = params.get("name")
            arguments = params.get("arguments") or {}
            if name not in TOOLS:
                raise ValueError(f"unknown tool: {name}")
            text = TOOLS[name]["fn"](arguments)
            result(request_id, {"content": [{"type": "text", "text": text}], "isError": False})
        elif request_id is not None:
            error(request_id, -32601, f"method not found: {method}")
    except Exception as exc:
        if request_id is not None:
            result(
                request_id,
                {"content": [{"type": "text", "text": str(exc)}], "isError": True},
            )


def main():
    ensure_dirs()
    while True:
        message = read_message()
        if message is None:
            break
        handle(message)


if __name__ == "__main__":
    main()
