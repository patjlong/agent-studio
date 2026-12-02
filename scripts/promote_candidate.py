"""Promote an exact, reviewed candidate locally. This never deploys or pushes it."""
import argparse
import hashlib
import json
import subprocess
from datetime import datetime, timezone
from pathlib import Path

ALLOWED = {"ui/index.html", "adapters/hermes/__init__.py", "adapters/openclaw/index.mjs",
           "desktop/src/theme.rs", "desktop/src/characters.rs", "desktop/src/views.rs", "desktop/src/editors.rs"}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def git(repo, *args, input=None):
    # Preserve the reviewed patch bytes; text-mode stdin rewrites LF on Windows.
    return subprocess.check_output(["git", "-C", str(repo), *args], input=input).decode("utf-8").strip()


def verify(repo, candidate, review_path):
    receipt = json.loads((candidate / "receipt.json").read_text())
    review = json.loads(review_path.read_text())
    patch_bytes = (candidate / "candidate.patch").read_bytes()
    patch = patch_bytes
    actual_hash = hashlib.sha256(patch_bytes).hexdigest()
    if actual_hash != receipt["patch_sha256"] or actual_hash != review.get("patch_sha256"):
        raise ValueError("Patch changed since generation or review")
    if receipt["state"] != "review_required" or not receipt["checks"] or not all(c["passed"] for c in receipt["checks"]):
        raise ValueError("Candidate did not pass generation checks")
    if git(repo, "rev-parse", "HEAD") != receipt["base"]:
        raise ValueError("Candidate base is stale; regenerate and retest")
    if git(repo, "status", "--porcelain", "--untracked-files=no"):
        raise ValueError("Tracked worktree/index changes must be resolved first")
    paths = set(receipt["paths"])
    actual_paths = {line.split("\t", 2)[2] for line in git(repo, "apply", "--numstat", "-", input=patch).splitlines()}
    if not paths or paths != actual_paths or not paths <= ALLOWED:
        raise ValueError("Candidate contains unapproved paths")
    if review.get("exact_patch_reviewed") is not True or not review.get("reviewed_by"):
        raise ValueError("Exact patch review is required")
    checks = review.get("behavior_checks", [])
    if not checks or not all(c.get("passed") is True for c in checks):
        raise ValueError("Behavioral checks are required")
    if "ui/index.html" in paths or any(path.startswith("desktop/") for path in paths):
        visual = review.get("visual_review", {})
        if visual.get("passed") is not True or not visual.get("evidence"):
            raise ValueError("UI visual review is required")
        checks = checks + [visual]
    for check in checks:
        for evidence in check.get("evidence", []):
            path = (repo / evidence["path"]).resolve()
            if not path.is_relative_to(repo.resolve()) or digest(path) != evidence["sha256"]:
                raise ValueError("Review evidence is missing, outside the repository, or changed")
        if not check.get("evidence"):
            raise ValueError("Each check must bind its evidence")
    git(repo, "apply", "--check", "-", input=patch)
    return receipt, paths, patch


def promote(repo, candidate, review_path):
    receipt, paths, patch = verify(repo, candidate, review_path)
    git(repo, "apply", "-", input=patch)
    if set(git(repo, "diff", "--name-only").splitlines()) != paths:
        raise RuntimeError("Unexpected changed paths; leave the worktree for inspection")
    subprocess.run(["git", "-C", str(repo), "add", "--", *sorted(paths)], check=True)
    subprocess.run(["git", "-C", str(repo), "commit", "-m",
                    "Apply reviewed candidate " + receipt["candidate"], "--", *sorted(paths)], check=True)
    result = {"candidate": receipt["candidate"], "patch_sha256": receipt["patch_sha256"],
              "rollback_base": receipt["base"], "commit": git(repo, "rev-parse", "HEAD"),
              "review_sha256": digest(review_path), "time": datetime.now(timezone.utc).isoformat(),
              "state": "promoted_locally", "deployed": False}
    (candidate / "promotion.json").write_text(json.dumps(result, indent=2) + "\n")
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument("--review-record", type=Path, required=True)
    args = parser.parse_args()
    print(json.dumps(promote(args.repo.resolve(), args.candidate.resolve(), args.review_record.resolve()), indent=2))
