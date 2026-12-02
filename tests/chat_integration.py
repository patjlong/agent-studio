"""Real HTTP/process/restart chat qualification with synthetic replies, no model calls."""
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
BINARY = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else ROOT / "target/debug" / ("hybrid.exe" if os.name == "nt" else "hybrid")


def main():
    with tempfile.TemporaryDirectory(prefix="hybrid-chat-") as directory:
        state = Path(directory).resolve()
        assert state.parent == Path(tempfile.gettempdir()).resolve() and state.name.startswith("hybrid-chat-")
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        base = f"http://127.0.0.1:{port}"
        processes = []
        bindings = []

        def start():
            process = subprocess.Popen([str(BINARY), "serve", "--state", str(state / "server"), "--port", str(port),
                                        "--ui", str(ROOT / "ui/index.html")], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            processes.append(process)
            for _ in range(80):
                try:
                    with urllib.request.urlopen(base + "/health", timeout=.3):
                        return process
                except OSError:
                    time.sleep(.1)
            raise AssertionError("Fixture coordinator did not start")

        def api(path, body=None, role="client"):
            data = json.dumps(body, ensure_ascii=False, separators=(",", ":"), sort_keys=True).encode() if body is not None else None
            if path.endswith("/chats/turns") and body is not None:
                # Inspect the final immutable payload after serialization, then send these same bytes.
                final = json.loads(data)
                assert final == body
                assert all(agent in {"chat-fixture-a", "chat-fixture-b", "missing-agent"} for agent in final["agent_ids"])
                bindings.append({"destination": base + path, "key": final["key"], "agent_ids": final["agent_ids"],
                                 "payload_sha256": hashlib.sha256(data).hexdigest()})
            request = urllib.request.Request(base + path, data=data,
                headers={"Authorization": "Bearer " + tokens[role], "Content-Type": "application/json"})
            with urllib.request.urlopen(request, timeout=10) as response:
                return json.load(response)

        def rejected(path, body, status=409, role="client"):
            try:
                api(path, body, role)
            except urllib.error.HTTPError as error:
                assert error.code == status, (path, error.code, error.read())
                return
            raise AssertionError("Expected rejection: " + path)

        def get_chat(conversation):
            return api("/api/studio/chats/" + conversation["id"])

        def settled(conversation):
            for _ in range(100):
                current = get_chat(conversation)
                if current["state"] == "idle":
                    return current
                time.sleep(.1)
            raise AssertionError("Chat did not settle")

        try:
            server = start()
            tokens = json.loads((state / "server/tokens.json").read_text())
            snapshot = api("/api/studio")
            assert snapshot["schema_version"] == 2 and snapshot["chat_version"] == 1
            assert snapshot["chats"] == []
            model = {"id": "chat-fixture-route", "label": "Synthetic chat fixture", "model": "fixture-v1", "provider": "fixture",
                     "node": "test-node", "runtime": "fixture", "harness": "openclaw", "availability": "ready", "notes": "No model"}
            api("/api/studio/catalog", {"source": "chat-fixture", "models": [model], "tools": []}, "worker")
            for agent_id in ("chat-fixture-a", "chat-fixture-b"):
                api("/api/studio/agents", {"id": agent_id, "name": agent_id, "role": "Synthetic fixture", "mission": "Verify persistence",
                    "instructions": "Fixture only", "character": "fox", "accent": "teal", "model_ref": model["id"], "harness": "openclaw",
                    "team_id": "core-resources", "reports_to": "human:operator", "tool_ids": [], "skill_ids": [], "context_refs": [], "revision": 0})
            turn = {"key": "chat-http-first", "conversation_id": None, "expected_revision": 0,
                    "agent_ids": ["chat-fixture-a", "chat-fixture-b"], "text": "Remember café 🌙; exact spacing.  \nSecond line."}
            rejected("/api/studio/chats/turns", turn, 401, "observer")
            rejected("/api/studio/chats/turns", turn, 401, "worker")
            rejected("/api/studio/chats/turns", {**turn, "agent_ids": ["chat-fixture-a", "missing-agent"]})
            assert api("/api/status")["jobs"] == [] and api("/api/studio")["chats"] == []
            conversation = api("/api/studio/chats/turns", turn)
            assert conversation["payload_sha256"] == bindings[-1]["payload_sha256"]
            assert conversation["turns"][0]["text"] == turn["text"]
            assert api("/api/studio/chats/turns", turn) == conversation
            rejected("/api/studio/chats/turns", {**turn, "text": "Changed text"})
            rejected("/api/studio/chats/turns", {**turn, "key": "active-rejected", "conversation_id": conversation["id"],
                                               "expected_revision": conversation["revision"]})
            assert len(api("/api/status")["jobs"]) == 2
            assert api("/api/studio/chats/" + conversation["id"], role="observer")["id"] == conversation["id"]
            server.terminate(); server.wait(timeout=10)
            server = start()
            assert get_chat(conversation)["turns"][0]["text"] == turn["text"]

            fixture = state / "fixture.py"
            fixture.write_text("import os,json,pathlib,sys\n"
                "request=pathlib.Path(sys.argv[1]).read_text(encoding='utf-8')\n"
                "execution=json.loads(pathlib.Path(os.environ['HYBRID_EXECUTION_FILE']).read_text())\n"
                "assert execution['mode']=='chat'\n"
                "assert 'café' in request\n"
                "if execution['agent_id'].endswith('-b'):\n"
                " print('Deliberate fixture failure',file=sys.stderr);sys.exit(1)\n"
                "print(json.dumps({'payloads':[{'text':'Synthetic reply: café recalled.'}],'meta':{'private_prompt':'MUST-NOT-RENDER'}}))\n",
                encoding="utf-8")
            catalog = state / "catalog.json"
            catalog.write_text(json.dumps({"models": [model]}))
            config = {"endpoint": base, "token": tokens["worker"], "worker": "chat-process", "node": "test-node", "resource": "fixture",
                      "state": str(state / "worker"), "targets": {"fixture": {"program": sys.executable, "args": [str(fixture), "{prompt_file}"],
                          "cwd": str(state), "catalog_file": str(catalog), "timeout_seconds": 30}}}
            config_file = state / "worker.json"
            config_file.write_text(json.dumps(config))
            for _ in range(2):
                worker = subprocess.run([str(BINARY), "worker", "--config", str(config_file), "--once"], capture_output=True, timeout=30)
                assert worker.returncode == 0, worker.stderr
            first = settled(conversation)
            replies = first["turns"][0]["replies"]
            assert first["turns"][0]["state"] == "partial", first
            assert {r["state"] for r in replies} == {"completed", "failed"}
            answer = next(r for r in replies if r["state"] == "completed")
            assert answer["text"].strip() == "Synthetic reply: café recalled."
            assert "MUST-NOT-RENDER" not in json.dumps(first)
            followup = {"key": "chat-http-followup", "conversation_id": first["id"], "expected_revision": first["revision"],
                        "agent_ids": ["chat-fixture-a"], "text": "What phrase did I ask you to remember?"}
            rejected("/api/studio/chats/turns", {**followup, "expected_revision": 0})
            second = api("/api/studio/chats/turns", followup)
            assert second["payload_sha256"] == bindings[-1]["payload_sha256"]
            job = api("/api/jobs/" + second["turns"][-1]["replies"][0]["job_id"])
            assert "café" in job["spec"]["prompt"] and "Synthetic reply" in job["spec"]["prompt"]
            assert job["spec"]["execution"]["mode"] == "chat"
            assert len(job["spec"]["prompt"].encode()) <= 32000
            worker = subprocess.run([str(BINARY), "worker", "--config", str(config_file), "--once"], capture_output=True, timeout=30)
            assert worker.returncode == 0, worker.stderr
            second = settled(second)
            assert second["turns"][-1]["state"] == "completed"
            third = api("/api/studio/chats/turns", {**followup, "key": "chat-http-cancel", "expected_revision": second["revision"], "text": "Queued cancellation."})
            cancel = {"key": "chat-http-stop", "turn_id": third["turns"][-1]["id"], "expected_revision": third["revision"]}
            rejected("/api/studio/chats/" + third["id"] + "/cancel", cancel, 401, "observer")
            cancelled = api("/api/studio/chats/" + third["id"] + "/cancel", cancel)
            assert cancelled["turns"][-1]["state"] == "cancelled"
            assert api("/api/studio/chats/" + third["id"] + "/cancel", cancel) == cancelled
            assert api("/api/studio/chats/turns", turn) == conversation
            assert len(api("/api/status")["jobs"]) == 4
            server.terminate(); server.wait(timeout=10)
            server = start()
            final = get_chat(third)
            assert final["turns"] == cancelled["turns"]
            assert len(api("/api/status")["jobs"]) == 4
            snapshot = api("/api/studio")
            assert snapshot["messages"] == [] and snapshot["memory_notes"] == [] and snapshot["proposals"] == []
            assert len(snapshot["agents"]) == 11 and len(snapshot["chats"]) == 1
            with closing(sqlite3.connect(state / "server/hybrid.db")) as database:
                assert database.execute("PRAGMA integrity_check").fetchone()[0] == "ok"
            evidence = {"passed": True, "platform": sys.platform, "binary_sha256": hashlib.sha256(BINARY.read_bytes()).hexdigest(),
                        "model_calls": 0, "durable_jobs": 4, "request_bindings": bindings, "checks": ["client-only mutations", "atomic recipient rejection", "exact Unicode text", "canonical wire hash matches receipt",
                        "immutable submission replay", "no active-turn overlap", "queued and completed restart", "real worker route/context",
                        "visible envelope extraction", "partial failure retained", "follow-up shared history", "stale revision rejection",
                        "cancel with immutable replay", "no duplicate jobs after restart/replay", "no workflow side effects", "SQLite integrity"]}
            artifacts = Path(os.environ.get("HYBRID_TEST_ARTIFACTS", ROOT / "evidence"))
            artifacts.mkdir(parents=True, exist_ok=True)
            (artifacts / f"chat-integration-{sys.platform}.json").write_text(json.dumps(evidence, indent=2), encoding="utf-8", newline="\n")
            print(json.dumps(evidence))
        finally:
            for process in reversed(processes):
                if process.poll() is None:
                    process.terminate(); process.wait(timeout=10)


if __name__ == "__main__":
    main()
