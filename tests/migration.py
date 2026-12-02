"""Migrate a copy of a v0.1 database, retaining exact legacy rows."""
import hashlib
from contextlib import closing
import json
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

root = Path(__file__).resolve().parents[1]
binary, source = (Path(argument).resolve() for argument in sys.argv[1:3])


def legacy(path):
    with closing(sqlite3.connect(path)) as connection:
        result = {}
        for table in ("jobs", "events", "feedback"):
            rows = connection.execute("SELECT * FROM " + table + " ORDER BY rowid").fetchall()
            result[table] = {"rows": len(rows), "sha256": hashlib.sha256(json.dumps(rows, sort_keys=True).encode()).hexdigest()}
        return result


with tempfile.TemporaryDirectory(prefix="hybrid-migration-") as directory:
    state = Path(directory)
    database = state / "hybrid.db"
    shutil.copy2(source, database)
    before = legacy(database)
    sock = socket.socket()
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
    sock.close()
    process = subprocess.Popen([str(binary), "serve", "--state", str(state), "--port", str(port), "--ui", str(root / "ui/index.html")], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    try:
        for _ in range(50):
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=.2):
                    break
            except OSError:
                time.sleep(.1)
        else:
            raise RuntimeError("Migration server failed readiness")
        tokens = json.loads((state / "tokens.json").read_text())
        request = urllib.request.Request(f"http://127.0.0.1:{port}/api/studio", headers={"Authorization": "Bearer " + tokens["client"]})
        with urllib.request.urlopen(request, timeout=5) as response:
            snapshot = json.load(response)
        assert snapshot["schema_version"] == 2 and len(snapshot["agents"]) == 9
        after = legacy(database)
        assert before == after, (before, after)
        evidence = {"passed": True, "source_sha256": hashlib.sha256(source.read_bytes()).hexdigest(), "legacy_tables": after,
                    "seed_agents": len(snapshot["agents"]), "schema_version": snapshot["schema_version"], "platform": sys.platform}
        (root / "evidence" / ("studio-migration-" + sys.platform + ".json")).write_text(json.dumps(evidence, indent=2))
        print(json.dumps(evidence))
    finally:
        process.terminate()
        process.wait(timeout=10)
