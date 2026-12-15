import tempfile
import unittest
from pathlib import Path
from release_archive import archive


class ArchiveTest(unittest.TestCase):
    def test_stable_and_no_links(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app = root / 'Demo.app'
            app.mkdir()
            exe = app / 'program'
            exe.write_bytes(b'test')
            exe.chmod(0o755)
            dest = root / 'update.tar.gz'
            archive(app, dest)
            original = dest.read_bytes()
            exe.touch()
            archive(app, dest)
            self.assertEqual(original, dest.read_bytes())
            (app / 'link').symlink_to(dest)
            with self.assertRaises(ValueError):
                archive(app, dest)
            with self.assertRaises(ValueError):
                archive(root, dest)


if __name__ == '__main__':
    unittest.main()
