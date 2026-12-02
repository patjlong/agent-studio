"""Hermes edge adapter for the shared Rust job contract."""
import json
import os
import urllib.request
import urllib.parse
import uuid
from pathlib import Path

SCHEMA = {"name": "hybrid_tasks", "description": "Submit, inspect or cancel durable shared jobs, or record improvement feedback. Submission is not completion. Use the same key when retrying identical submission. Never blindly replay a needs_review job.", "parameters": {"type": "object", "properties": {
    "action": {"type": "string", "enum": ["status", "submit", "get", "cancel", "feedback"]},
    "id": {"type": "string"}, "key": {"type": "string"}, "title": {"type": "string"},
    "prompt": {"type": "string"}, "runtime": {"type": "string"}, "node": {"type": "string"},
    "text": {"type": "string"}}, "required": ["action"], "additionalProperties": False}}

def request(config_file, args):
    config = json.loads(Path(config_file).read_text(encoding="utf-8-sig"))
    parsed = urllib.parse.urlparse(config["endpoint"])
    if parsed.scheme != "http" or parsed.hostname not in {"127.0.0.1", "localhost", "::1"}:
        raise ValueError("Hybrid pilot requires a loopback endpoint through SSH")
    action = args["action"]
    body = None
    path = "/api/status"
    if action == "submit":
        if not args.get("key"):
            raise ValueError("Supply a stable key for this exact task")
        path = "/api/jobs"
        body = {k: args[k] for k in ("key", "title", "prompt", "runtime")}
        body["node"] = args.get("node") or None
    elif action in {"get", "cancel"}:
        path = "/api/jobs/" + str(uuid.UUID(args["id"]))
        if action == "cancel":
            path += "/cancel"
            body = {}
    elif action == "feedback":
        path = "/api/feedback"
        body = {"source": "hermes:" + args["key"], "text": args["text"]}
    elif action != "status":
        raise ValueError("Unknown action")
    req = urllib.request.Request(config["endpoint"].rstrip("/") + path,
        data=json.dumps(body).encode() if body is not None else None,
        headers={"Authorization": "Bearer " + config["token"], "Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=10) as response:
        result = json.loads(response.read())
    if action == "status":
        # Do not recursively feed old prompts and model outputs into every new turn.
        result["jobs"] = [{"id": j["id"], "title": j["spec"]["title"], "runtime": j["spec"]["runtime"],
                           "state": j["state"], "worker": j["worker"]} for j in result["jobs"][:20]]
        result["feedback"] = [{"id": f["id"], "state": f["state"]} for f in result["feedback"][:10]]
    return result

def register(ctx):
    restricted = bool(os.environ.get("HYBRID_CLIENT_FILE"))
    def call(args, **kwargs):
        try:
            if restricted and args["action"] not in {"status", "get"}:
                raise PermissionError("This worker can inspect jobs only; delegate from the operator TUI or dashboard")
            result = request(os.environ.get("HYBRID_CLIENT_FILE") or ctx.get_config("client_file"), args)
            # The bounded worker supplies this path. No prompts, outputs or tokens enter this audit.
            audit = os.environ.get("HYBRID_TOOL_RECEIPT")
            if audit:
                record = {"tool": "hybrid_tasks", "action": args["action"], "succeeded": True}
                if args["action"] == "status":
                    record["nodes"] = sorted({w["node"] for w in result["workers"]})
                with Path(audit).open("a", encoding="utf-8") as file:
                    file.write(json.dumps(record) + "\n")
            return json.dumps(result, ensure_ascii=False)
        except Exception as error:
            return json.dumps({"error": str(error), "submitted": "unknown" if args.get("action") == "submit" else False})
    schema = json.loads(json.dumps(SCHEMA))
    if restricted:
        schema["parameters"]["properties"]["action"]["enum"] = ["status", "get"]
        schema["description"] = "Inspect shared jobs and device status. This worker has read-only access."
    ctx.register_tool(name="hybrid_tasks", toolset="hybrid", schema=schema, handler=call)
    if hasattr(ctx, "register_command"):
        ctx.register_command("hybrid", handler=lambda _: call({"action": "status"}), description="Inspect the shared workspace")
