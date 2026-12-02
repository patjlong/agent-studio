"""A lost finish response must not replace a retained result or trigger a replay."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import threading

root = Path(__file__).resolve().parents[1]
binary = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else root / "target/debug" / ("hybrid.exe" if os.name == "nt" else "hybrid")
finishes = []
job = {"id": "fixture-job", "spec": {"key": "fixture-key", "title": "Receipt fixture", "prompt": "No model invocation", "runtime": "fixture"},
       "state": "running", "worker": "test-worker", "lease": "test-lease", "expires": 9999999999, "output": None, "error": None, "created": 1, "updated": 1}


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.path == "/api/finish":
            finishes.append(body)
            self.connection.shutdown(socket.SHUT_RDWR)
            self.connection.close()
            return
        result = {"job": job} if self.path == "/api/claim" else {"active": True}
        data = json.dumps(result).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


with tempfile.TemporaryDirectory(prefix="hybrid-delivery-") as directory:
    state = Path(directory)
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        fixture = state / "fixture.py"
        fixture.write_text("print('RETAIN-THIS-RESULT')\n")
        config = {"endpoint": f"http://127.0.0.1:{server.server_port}", "token": "fixture-token", "worker": "test-worker",
                  "node": "fixture", "resource": "fixture", "state": str(state), "targets": {"fixture": {
                      "program": sys.executable, "args": [str(fixture)], "cwd": str(state), "timeout_seconds": 30}}}
        path = state / "worker.json"
        path.write_text(json.dumps(config))
        result = subprocess.run([str(binary), "worker", "--config", str(path), "--once"], capture_output=True, timeout=20)
        assert result.returncode == 0, result.stderr
        assert len(finishes) == 1, finishes
        assert finishes[0]["error"] is None and finishes[0]["output"].strip() == "RETAIN-THIS-RESULT", finishes
        receipt = state / "runs/fixture-job/receipt.json"
        assert json.loads(receipt.read_text()) == finishes[0]
        assert receipt.with_name("delivery-uncertain.txt").exists()
        assert not receipt.with_name("recorded").exists()
        print(json.dumps({"passed": True, "finish_submissions": len(finishes), "original_result_retained": True, "automatic_replay": False}))
    finally:
        server.shutdown()
        server.server_close()
