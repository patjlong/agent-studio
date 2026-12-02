"""Qualify an additive v0.2-to-v0.3 migration on a disposable database copy."""
from contextlib import closing
import hashlib
import json
from pathlib import Path
import re
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
binary, source = [Path(value).resolve() for value in sys.argv[1:3]]


def rows(path):
    with closing(sqlite3.connect(path)) as connection:
        names = [row[0] for row in connection.execute("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")]
        assert all(re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]*", name) for name in names)
        return {name: connection.execute('SELECT * FROM "' + name + '" ORDER BY rowid').fetchall() for name in names}


with tempfile.TemporaryDirectory(prefix="hybrid-chat-migration-") as directory:
    state = Path(directory)
    database = state / "hybrid.db"
    shutil.copy2(source, database)
    before = rows(database)
    assert "studio_chats" not in before, "This fixture must be a preserved pre-chat database"
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0)); port = sock.getsockname()[1]
    process = subprocess.Popen([str(binary), "serve", "--state", str(state), "--port", str(port), "--ui", str(ROOT / "ui/index.html")],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(60):
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=.2):
                    break
            except OSError:
                time.sleep(.1)
        else:
            raise RuntimeError("Migration fixture did not start")
        tokens = json.loads((state / "tokens.json").read_text())
        request = urllib.request.Request(f"http://127.0.0.1:{port}/api/studio", headers={"Authorization": "Bearer " + tokens["client"]})
        with urllib.request.urlopen(request, timeout=5) as response:
            snapshot = json.load(response)
        assert snapshot["schema_version"] == 2 and snapshot["chat_version"] == 1 and snapshot["chats"] == []
        after = rows(database)
        for name, original in before.items():
            if name == "studio_migrations":
                assert all(row in after[name] for row in original), name
            else:
                assert after[name] == original, f"Pre-existing table changed: {name}"
        assert set(after) - set(before) == {"studio_chats", "studio_chat_turns", "studio_chat_actions"}
        evidence = {"passed": True, "platform": sys.platform, "source_sha256": hashlib.sha256(source.read_bytes()).hexdigest(),
                    "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(), "preserved_tables": {
                    name: {"rows": len(value), "sha256": hashlib.sha256(json.dumps(value, sort_keys=True).encode()).hexdigest()}
                    for name, value in before.items()}, "added_tables": sorted(set(after) - set(before)),
                    "schema_version": snapshot["schema_version"], "chat_version": snapshot["chat_version"]}
        (ROOT / "evidence" / f"chat-migration-{sys.platform}.json").write_text(json.dumps(evidence, indent=2), encoding="utf-8", newline="\n")
        print(json.dumps({"passed": True, "platform": sys.platform, "preserved_table_count": len(before),
                          "preserved_jobs": len(before["jobs"]), "added_tables": evidence["added_tables"]}))
    finally:
        process.terminate(); process.wait(timeout=10)
