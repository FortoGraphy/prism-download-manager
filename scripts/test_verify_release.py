import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from verify_release import verify, REPO


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.file = Path(tmp.name) / "sample file.exe"
        self.file.write_bytes(b"fixture")
        for name, result in [("shutil.which", "/tools/gh"), ("subprocess.run", None)]:
            p = patch("verify_release." + name, return_value=result)
            self.addCleanup(p.stop)
            self.run_cli = p.start()

    def test_scoped(self):
        verify(self.file, "v1.4.4", commit="a" * 40)
        args = self.run_cli.call_args.args[0]
        self.assertEqual(args[1:], ["attestation", "verify", str(self.file.resolve()),
                         "--repo", REPO, "--signer-workflow", REPO + "/.github/workflows/release.yml",
                         "--source-ref", "refs/tags/v1.4.4", "--source-digest", "a" * 40])
        self.assertTrue(self.run_cli.call_args.kwargs["check"])

    def test_wrong_hash(self):
        with self.assertRaises(ValueError):
            verify(self.file, "v1.4.4", "0" * 64)
        self.run_cli.assert_not_called()

    def test_invalid_ref(self):
        with self.assertRaises(ValueError):
            verify(self.file, "main")
        self.run_cli.assert_not_called()

    def test_missing_cli(self):
        with patch("verify_release.shutil.which", return_value=None), self.assertRaises(ValueError):
            verify(self.file, "v1.4.4")

    def test_rejected(self):
        self.run_cli.side_effect = subprocess.CalledProcessError(1, ["gh"])
        with self.assertRaises(subprocess.CalledProcessError):
            verify(self.file, "v1.4.4")

    def test_changed(self):
        self.run_cli.side_effect = lambda *a, **k: self.file.write_bytes(b"changed")
        with self.assertRaises(ValueError):
            verify(self.file, "v1.4.4")
