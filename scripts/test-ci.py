"""Release and test inputs shared by the platform jobs."""
from pathlib import Path
import os
import subprocess
import unittest

root = Path(__file__).resolve().parents[1]
workflow = (root / ".github/workflows/ci.yml").read_text(encoding="utf-8")


class Pipeline(unittest.TestCase):
    def test_all_test_jobs_use_the_recorded_server(self):
        self.assertEqual(workflow.count("ref: dev\n"), 1)
        for name in ("linux", "windows", "macos"):
            section = workflow.split(f"\n  {name}:\n")[1].split("\n  #")[0]
            checkout = section.split("/hermod-server\n", 1)[1].split("path: hermod-server", 1)[0]
            self.assertIn("ref: $" + "{{ needs.changes.outputs.server }}", checkout)
        self.assertIn("name: hermod-tested-revisions", workflow)
        self.assertIn("path: TESTED-REVISIONS.txt", workflow)
        self.assertEqual(workflow.count("test -s dist/TESTED-REVISIONS.txt"), 2)

    def test_manifest_uses_checkouts_and_the_pinned_protocol(self):
        script = root / "scripts/tested-revisions.sh"
        self.assertTrue(script.is_file())
        # Two different Git revisions, even on a shallow checkout.
        peer = root / "protocol"
        result = subprocess.check_output([os.environ.get("BASH_EXE", "bash"), "scripts/tested-revisions.sh", "protocol"], cwd=root, text=True)
        fields = dict(line.split() for line in result.splitlines())
        self.assertEqual(set(fields), {"client", "server", "protocol"})
        for key, repo, ref in (("client", root, "HEAD"), ("server", peer, "HEAD"),
                               ("protocol", root, "HEAD:protocol")):
            expected = subprocess.check_output(["git", "rev-parse", ref], cwd=repo, text=True).strip()
            self.assertEqual(fields[key], expected)
            self.assertRegex(fields[key], r"^[0-9a-f]{40}$")

    def test_image_is_verified_before_publication_and_on_the_checklist(self):
        build = (root / "scripts/package-macos.sh").read_text(encoding="utf-8")
        self.assertIn('hdiutil verify "dist/$name.dmg"', build)
        self.assertIn("codesign --verify --strict", build)
        checklist = (root / "CONTRIBUTING.md").read_text(encoding="utf-8").split("### A stable release")[1]
        for step in ("-macos.dmg", "hdiutil verify", "shasum -a 256", "gh attestation verify"):
            self.assertIn(step, checklist)


if __name__ == "__main__":
    unittest.main()
