"""Preserve the native harness verdict; confident prose is not completion."""
import json
import sys
from pathlib import Path


def configure_stdio():
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8", errors="replace")


def finish(result, request_file):
    receipt = {key: result.get(key) for key in
               ("completed", "failed", "partial", "interrupted", "turn_exit_reason", "api_calls", "model", "provider")}
    receipt["error"] = str(result["error"]) if result.get("error") else None
    Path(request_file).resolve().with_name("harness-receipt.json").write_text(json.dumps(receipt, indent=2), encoding="utf-8")
    print(result.get("final_response") or "")
    if result.get("error") or result.get("completed") is not True or any(result.get(k) for k in ("failed", "partial", "interrupted")):
        print(json.dumps({"error": receipt["error"] or "Hermes did not complete the turn", "verdict": receipt}), file=sys.stderr)
        return 1
    return 0
