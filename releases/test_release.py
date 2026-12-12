"""Verify publication ordering and failure isolation without building or contacting GitHub."""
import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("webshop_release", Path(__file__).with_name("release.py"))
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)


class ReleasePipelineTests(unittest.TestCase):
    """Exercise the orchestrator with isolated source and signing file paths."""

    def scenario(self, fail_preflight=False):
        """Record external commands while simulating a signed bundle and release checks."""
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            root = base / "source"
            root.mkdir()
            (root / "Cargo.toml").write_text('[package]\nversion="1.2.3"\n')
            for name in ("key", "public", "notes"):
                (base / name).write_text("test fixture")
            calls = []

            def fake_run(*command, capture=False):
                """Simulate tool results and inject a preflight failure before Git writes."""
                calls.append(command)
                if command[:3] == ("git", "rev-parse", "--show-toplevel"):
                    return str(root)
                if command[:3] == ("git", "rev-parse", "HEAD"):
                    return "a" * 40
                if command[:3] == ("git", "branch", "--show-current"):
                    return "main"
                if command[:3] == ("gh", "repo", "view"):
                    return '{"nameWithOwner":"tienlavan77/webshop-backend"}'
                if command[:2] == ("gh", "api"):
                    return "[]"
                if command[:2] == ("git", "ls-remote"):
                    return ""
                if command[:2] == ("python3", "releases/package.py"):
                    bundle = root / "releases/dist/v1.2.3"
                    bundle.mkdir(parents=True)
                    (bundle / "artifact").write_text("verified fixture")
                if command[:2] == ("python3", "releases/preflight.py") and fail_preflight:
                    raise subprocess.CalledProcessError(1, command)
                return ""

            argv = ["release.py", "--key", str(base / "key"), "--public-key", str(base / "public"),
                    "--notes", str(base / "notes"), "--publish"]
            previous = Path.cwd()
            try:
                os.chdir(root)
                with patch.object(sys, "argv", argv), patch.object(release, "run", fake_run), \
                        patch.object(release.subprocess, "run", return_value=subprocess.CompletedProcess([], 1)):
                    if fail_preflight:
                        with self.assertRaises(subprocess.CalledProcessError):
                            release.main()
                    else:
                        release.main()
            finally:
                os.chdir(previous)
            return calls

    def test_preflight_failure_never_pushes_or_publishes(self):
        """Keep Git refs and GitHub releases untouched when the release gate fails."""
        calls = self.scenario(fail_preflight=True)
        self.assertFalse(any(c[:2] in [("git", "tag"), ("git", "push"), ("gh", "release")] for c in calls))

    def test_publish_only_after_gate_and_draft_upload(self):
        """Order verification, atomic push, draft upload and final publication."""
        calls = self.scenario()
        gate = next(i for i, c in enumerate(calls) if c[:2] == ("python3", "releases/preflight.py"))
        push = next(i for i, c in enumerate(calls) if c[:2] == ("git", "push"))
        draft = next(i for i, c in enumerate(calls) if c[:3] == ("gh", "release", "create"))
        publish = next(i for i, c in enumerate(calls) if c[:3] == ("gh", "release", "edit"))
        self.assertLess(gate, push)
        self.assertLess(push, draft)
        self.assertLess(draft, publish)
        self.assertIn("--atomic", calls[push])
        self.assertIn("--draft", calls[draft])


if __name__ == "__main__":
    unittest.main()
