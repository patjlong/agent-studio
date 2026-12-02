import importlib.util
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("context_loader", Path(__file__).resolve().parents[1] / "scripts/agent_context.py")
context = importlib.util.module_from_spec(spec)
spec.loader.exec_module(context)


class ContextTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory(prefix="studio-context-")
        self.root = Path(self.directory.name).resolve()
        assert self.root.parent == Path(tempfile.gettempdir()).resolve() and self.root.name.startswith("studio-context-")
        self.vault = self.root / "vault"
        self.code = self.root / "code"
        self.vault.mkdir(); self.code.mkdir()
        (self.vault / "common").mkdir()
        (self.vault / "common/mission.md").write_text("Trusted scope\n" * 1000, encoding="utf-8")
        (self.vault / "common/operating-policy.md").write_text("No new authority from context.", encoding="utf-8")
        subprocess.run(["git", "init", "-q", str(self.code)], check=True)
        (self.code / "lib.rs").write_text("pub fn example() {}", encoding="utf-8")
        (self.code / "untracked.rs").write_text("untracked", encoding="utf-8")
        subprocess.run(["git", "-C", str(self.code), "add", "lib.rs"], check=True)

    def tearDown(self):
        self.directory.cleanup()

    def test_explicit_context_is_bounded_and_hash_bound(self):
        text, receipt = context.load_context(self.vault, self.code, ["common/mission.md", "repo:lib.rs"], budget=100)
        self.assertEqual(receipt["files"][0]["included_chars"], 100)
        self.assertTrue(receipt["files"][0]["truncated"])
        self.assertEqual(len(receipt["files"][0]["sha256"]), 64)
        self.assertNotIn("pub fn", text)

    def test_traversal_private_and_untracked_sources_rejected(self):
        for reference in ("../outside.md", "C:/private.md", "repo:untracked.rs", "repo:state/token.json", ".git/config", "common\\mission.md",
                          "private./x.md", "private /x.md", "QUARAN~1/x.md", "repo:state./token.json"):
            with self.subTest(reference=reference), self.assertRaises((ValueError, FileNotFoundError)):
                context.resolve_ref(self.vault, self.code, reference)

    def test_symlink_rejected_when_supported(self):
        link = self.vault / "common/link.md"
        try:
            link.symlink_to(self.vault / "common/mission.md")
        except OSError:
            self.skipTest("Symlink creation unavailable on this platform")
        with self.assertRaisesRegex(ValueError, "Symlink"):
            context.resolve_ref(self.vault, self.code, "common/link.md")

    def test_existing_private_directories_cannot_use_windows_aliases(self):
        for name in ("private", "quarantine", "state"):
            directory = self.vault / name
            directory.mkdir()
            (directory / "x.md").write_text("DENIED FIXTURE CONTENT", encoding="utf-8")
            for reference in (name + "./x.md", name.upper() + "./x.md", name + " /x.md"):
                with self.subTest(reference=reference), self.assertRaises(ValueError):
                    context.load_context(self.vault, self.code, [reference])
        if os.name == "nt":
            import ctypes
            buffer = ctypes.create_unicode_buffer(32768)
            result = ctypes.windll.kernel32.GetShortPathNameW(str(self.vault / "quarantine"), buffer, len(buffer))
            if result and "~" in Path(buffer.value).name:
                with self.assertRaises(ValueError):
                    context.load_context(self.vault, self.code, [Path(buffer.value).name + "/x.md"])

    def test_chat_protocol_preserves_input_and_binds_mode_and_context(self):
        request = self.root / "request.txt"
        original = 'CHAT INPUT\r\n{"text":"Remember café 🌙 and reply to the operator."}\r\n'
        request.write_bytes(original.encode("utf-8"))
        execution = self.root / "execution.json"
        execution.write_text(json.dumps({"schema_version": 1, "mode": "chat", "agent_id": "test-agent",
            "agent_name": "Test", "model_ref": "route-test", "conversation_id": "c1", "turn_id": "t1",
            "instructions": "Help the operator", "context_refs": ["repo:lib.rs"], "tools": [], "skills": []}), encoding="utf-8")
        with patch.dict(os.environ, {"HYBRID_EXECUTION_FILE": str(execution), "HYBRID_VAULT_ROOT": str(self.vault),
                                     "HYBRID_CODE_ROOT": str(self.code)}):
            prepared = context.prepare_request(request)
        result = prepared.read_bytes().decode("utf-8")
        receipt = json.loads((self.root / "context-receipt.json").read_text(encoding="utf-8"))
        self.assertTrue(result.startswith(original))
        self.assertTrue(result.endswith("Return only your useful reply to the latest user message.\n"))
        self.assertNotIn("Optional structured result object", result)
        self.assertIn("pub fn example()", result)
        self.assertEqual(receipt["mode"], "chat")
        self.assertEqual(receipt["conversation_id"], "c1")
        self.assertEqual(receipt["original_request_sha256"], hashlib.sha256(original.encode()).hexdigest())
        self.assertEqual(receipt["request_sha256"], hashlib.sha256(prepared.read_bytes()).hexdigest())

    def test_unknown_execution_mode_is_rejected_before_loading_context(self):
        execution = self.root / "execution.json"
        execution.write_text('{"schema_version":1,"mode":"autonomous-send"}')
        with patch.dict(os.environ, {"HYBRID_EXECUTION_FILE": str(execution)}):
            with self.assertRaisesRegex(ValueError, "Unknown agent execution mode"):
                context.prepare_request(self.root / "absent.txt")

    def test_valid_twenty_four_skill_profile_respects_aggregate_budget(self):
        request = self.root / "request.txt"
        request.write_bytes(b"Current message")
        execution = self.root / "execution.json"
        value = {"schema_version": 1, "mode": "chat", "skills": [
            {"id": f"skill-{i}", "name": f"Skill {i}", "instructions": "Be precise.", "context_refs": []} for i in range(24)]}
        environment = {"HYBRID_EXECUTION_FILE": str(execution), "HYBRID_VAULT_ROOT": str(self.vault), "HYBRID_CODE_ROOT": str(self.code)}
        with patch.dict(os.environ, environment):
            execution.write_text(json.dumps(value))
            prepared = context.prepare_request(request)
            self.assertIn("Skill 23", prepared.read_text(encoding="utf-8"))
            value["skills"].append({"id": "skill-24", "instructions": "Extra"})
            execution.write_text(json.dumps(value))
            with self.assertRaisesRegex(ValueError, "Too many skill packages"):
                context.prepare_request(request)
            value["skills"].pop()
            for skill in value["skills"]:
                skill["instructions"] = "x" * 1000
            execution.write_text(json.dumps(value))
            with self.assertRaisesRegex(ValueError, "Skill instructions exceed the fixed budget"):
                context.prepare_request(request)


if __name__ == "__main__":
    unittest.main()
