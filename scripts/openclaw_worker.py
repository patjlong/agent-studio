"""Per-job OpenClaw model/profile overlay; the shared installation stays pinned."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
from agent_context import prepare_request
from harness_verdict import configure_stdio

configure_stdio()
p = argparse.ArgumentParser()
for name in ("node", "cli", "config", "model", "request", "job"):
    p.add_argument("--" + name, required=True)
a = p.parse_args()
prepared = prepare_request(a.request)
config = json.loads(Path(a.config).read_text(encoding="utf-8"))
config["agents"]["defaults"]["model"] = {"primary": "ollama/" + a.model, "fallbacks": []}
template = config["models"]["providers"]["ollama"]["models"][0]
config["models"]["providers"]["ollama"]["models"] = [{**template, "id": a.model, "name": a.model}]
overlay = Path(a.request).with_name("openclaw-job.json")
overlay.write_text(json.dumps(config), encoding="utf-8")
overlay.chmod(0o600)
env = {**os.environ, "OPENCLAW_CONFIG_PATH": str(overlay)}
result = subprocess.run([a.node, a.cli, "agent", "--local", "--agent", "main", "--session-id", a.job,
    "--message-file", str(prepared), "--json", "--timeout", "180"], env=env)
sys.exit(result.returncode)
