"""Promotion gate tests use only a new isolated Git repository."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("promotion", Path(__file__).resolve().parents[1] / "scripts/promote_candidate.py")
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class PromotionTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="hybrid-promotion-")
        self.repo = Path(self.temp.name).resolve()
        assert self.repo.parent == Path(tempfile.gettempdir()).resolve()
        assert self.repo.name.startswith("hybrid-promotion-")
        self.git = lambda *args: module.git(self.repo, *args)
        self.git("init", "-q")
        self.git("config", "user.name", "Test fixture")
        self.git("config", "user.email", "fixture@localhost")
        (self.repo / ".gitattributes").write_bytes(b"* text=auto eol=lf\n")
        (self.repo / "ui").mkdir()
        self.ui = self.repo / "ui/index.html"
        self.ui.write_bytes(b"before\n")
        self.git("add", ".")
        self.git("commit", "-qm", "fixture base")
        self.base = self.git("rev-parse", "HEAD")
        self.ui.write_bytes(b"after\n")
        patch = self.git("diff") + "\n"
        self.git("restore", "ui/index.html")
        self.candidate = self.repo / "candidate"
        self.candidate.mkdir()
        (self.candidate / "candidate.patch").write_bytes(patch.encode())
        self.receipt = {"base": self.base, "candidate": "fixture", "state": "review_required", "paths": ["ui/index.html"],
                        "patch_sha256": module.digest(self.candidate / "candidate.patch"), "checks": [{"passed": True}]}
        (self.repo / "fixture-evidence.json").write_text('{"test_fixture":true}')
        evidence = [{"path": "fixture-evidence.json", "sha256": module.digest(self.repo / "fixture-evidence.json")}]
        self.review = {"patch_sha256": self.receipt["patch_sha256"], "exact_patch_reviewed": True, "reviewed_by": "test fixture only",
                       "behavior_checks": [{"passed": True, "evidence": evidence}], "visual_review": {"passed": True, "evidence": evidence}}
        self.write()

    def write(self):
        (self.candidate / "receipt.json").write_text(json.dumps(self.receipt))
        self.review_path = self.candidate / "review.json"
        self.review_path.write_text(json.dumps(self.review))

    def tearDown(self):
        self.temp.cleanup()

    def test_exact_patch_promotes_once_with_rollback_reference(self):
        result = module.promote(self.repo, self.candidate, self.review_path)
        self.assertEqual(self.ui.read_text(), "after\n")
        self.assertEqual(result["rollback_base"], self.base)
        self.assertFalse(result["deployed"])
        with self.assertRaisesRegex(ValueError, "stale"):
            module.verify(self.repo, self.candidate, self.review_path)

    def test_changed_patch_is_rejected(self):
        with (self.candidate / "candidate.patch").open("a") as file:
            file.write("changed")
        with self.assertRaisesRegex(ValueError, "Patch changed"):
            module.verify(self.repo, self.candidate, self.review_path)
        self.assertEqual(self.ui.read_text(), "before\n")

    def test_missing_visual_and_changed_evidence_are_rejected(self):
        self.review["visual_review"]["passed"] = False
        self.write()
        with self.assertRaisesRegex(ValueError, "visual"):
            module.verify(self.repo, self.candidate, self.review_path)
        self.review["visual_review"]["passed"] = True
        self.write()
        (self.repo / "fixture-evidence.json").write_text("changed")
        with self.assertRaisesRegex(ValueError, "evidence"):
            module.verify(self.repo, self.candidate, self.review_path)

    def test_dirty_worktree_and_mismatched_paths_are_rejected(self):
        self.ui.write_text("user changes\n")
        with self.assertRaisesRegex(ValueError, "worktree"):
            module.verify(self.repo, self.candidate, self.review_path)
        self.git("restore", "ui/index.html")
        self.receipt["paths"] = ["src/server.rs"]
        self.write()
        with self.assertRaisesRegex(ValueError, "paths"):
            module.verify(self.repo, self.candidate, self.review_path)


if __name__ == "__main__":
    unittest.main()
