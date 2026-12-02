import importlib.util
import hashlib
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("bridge", Path(__file__).resolve().parents[1] / "scripts/vault_bridge.py")
bridge = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bridge)


class MirrorTests(unittest.TestCase):
    def test_memory_is_idempotent_and_conflicting_bytes_are_preserved(self):
        with tempfile.TemporaryDirectory(prefix="hybrid-memory-") as directory:
            root = Path(directory)
            note = {"id": "job-0", "agent_id": "architect", "team_id": "resources", "job_id": "job", "text": "Measured observation"}
            receipt = bridge.mirror_note(root, note)
            self.assertEqual(receipt, bridge.mirror_note(root, note))
            with self.assertRaisesRegex(ValueError, "different bytes"):
                bridge.mirror_note(root, {**note, "text": "Changed"})
            self.assertIn("Measured observation", (root / receipt["path"]).read_text())
            self.assertEqual(len(receipt["sha256"]), 64)

    def test_escape_and_credentials_are_rejected(self):
        with tempfile.TemporaryDirectory(prefix="hybrid-memory-") as directory:
            root = Path(directory)
            note = {"id": "job-0", "agent_id": "../policy", "team_id": "resources", "job_id": "job", "text": "Observation"}
            with self.assertRaises(ValueError):
                bridge.mirror_note(root, note)
            with self.assertRaises(ValueError):
                bridge.mirror_note(root, {**note, "agent_id": "architect", "text": "api_key=example-secret-value"})
            self.assertEqual(list(root.iterdir()), [])

    def test_changed_remote_sync_helper_is_not_executed(self):
        with tempfile.TemporaryDirectory(prefix="hybrid-memory-") as directory:
            root = Path(directory)
            (root / "scripts").mkdir()
            raw = b"# trusted fixture\n"
            expected = {name: hashlib.sha256(raw).hexdigest() for name in ("sync_vault.py", "check_vault.py")}
            for name in expected:
                (root / "scripts" / name).write_bytes(raw)
            self.assertEqual(len(bridge.verified_sync_sources(root, expected)), 2)
            (root / "scripts/check_vault.py").write_bytes(b"# changed helper from remote\n")
            with self.assertRaisesRegex(ValueError, "code changed"):
                bridge.verified_sync_sources(root, expected)


class ParentRepositoryTests(unittest.TestCase):
    def git(self, root, *args):
        import subprocess
        subprocess.run(["git", "-C", str(root), *args], check=True, capture_output=True)

    def test_vault_inside_a_larger_repository_is_delegated_not_synced(self):
        with tempfile.TemporaryDirectory(prefix="hybrid-parent-") as directory:
            parent = Path(directory)
            vault = parent / "workspaces" / "agent-commons"
            (vault / "scripts").mkdir(parents=True)
            self.git(parent, "init", "-q")
            # A pinned helper that would fail if executed proves sync never reaches it.
            (vault / "scripts" / "sync_vault.py").write_text("raise SystemExit('must not run')\n")
            result = bridge.sync(vault, checkpoint_memories=True)
            self.assertEqual(result["state"], "delegated-to-parent-repo")
            self.assertEqual(result["prefix"], "workspaces/agent-commons/")

    def test_standalone_vault_is_not_delegated(self):
        with tempfile.TemporaryDirectory(prefix="hybrid-standalone-") as directory:
            vault = Path(directory)
            self.git(vault, "init", "-q")
            self.assertIsNone(bridge.parent_repository(vault))

    def test_mirroring_through_a_linked_vault_root_lands_inside_the_target(self):
        import os
        with tempfile.TemporaryDirectory(prefix="hybrid-link-") as directory:
            target = Path(directory) / "brain" / "workspaces" / "agent-commons"
            target.mkdir(parents=True)
            link = Path(directory) / "Agent Commons"
            try:
                os.symlink(target, link, target_is_directory=True)
            except OSError:
                self.skipTest("symlinks need privileges on this host")
            note = {"id": "job-1", "agent_id": "architect", "team_id": "resources", "job_id": "job", "text": "Observation"}
            receipt = bridge.mirror_note(link, note)
            self.assertTrue((target / receipt["path"]).is_file())


if __name__ == "__main__":
    unittest.main()
