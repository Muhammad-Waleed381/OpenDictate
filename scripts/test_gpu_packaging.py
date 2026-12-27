"""Packaging regressions, run with: python3 -m unittest discover -s scripts -p 'test_*.py'."""
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import unittest
import zipfile

SCRIPTS = Path(__file__).resolve().parent


class GpuPackagingTests(unittest.TestCase):
    def test_extensionless_zip_and_tar_are_both_extracted(self):
        for kind in ('zip', 'tar'):
            with self.subTest(kind=kind), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                archive = root / 'libs.archive'
                if kind == 'zip':
                    with zipfile.ZipFile(archive, 'w') as zipped:
                        zipped.writestr('lib/libsherpa-onnx-c-api.so', b'library')
                else:
                    with tarfile.open(archive, 'w:bz2') as tar:
                        entry = tarfile.TarInfo('lib/libsherpa-onnx-c-api.so')
                        entry.size = 7
                        tar.addfile(entry, io.BytesIO(b'library'))
                result = subprocess.run(['python3', str(SCRIPTS / 'extract-gpu-libs.py'), str(archive), str(root / 'out')], capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual((root / 'out/lib/libsherpa-onnx-c-api.so').read_bytes(), b'library')

    def test_runtime_libraries_are_packaged_without_losing_other_options(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'src-tauri').mkdir()
            libraries = root / 'libraries'
            libraries.mkdir()
            (libraries / 'libsherpa-onnx-c-api.so').write_bytes(b'library')
            (libraries / 'libonnxruntime.so.1').write_bytes(b'runtime')
            config = root / 'src-tauri/tauri.conf.json'
            config.write_text(json.dumps({'bundle': {'linux': {'deb': {'depends': ['libasound2'], 'files': {'/usr/share/example': 'example.txt'}}}}}))
            result = subprocess.run(['python3', str(SCRIPTS / 'inject-linux-libs.py')], cwd=root, env={**os.environ, 'SHERPA_ONNX_LIB_DIR': str(libraries)}, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            linux = json.loads(config.read_text())['bundle']['linux']
            self.assertEqual(linux['deb']['depends'], ['libasound2'])
            self.assertEqual(linux['deb']['files']['/usr/share/example'], 'example.txt')
            for package in ('deb', 'rpm'):
                self.assertEqual(linux[package]['files']['/usr/lib/opendictate/libonnxruntime.so.1'], str(libraries / 'libonnxruntime.so.1'))

    def test_archive_cannot_write_outside_destination(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            archive = root / 'libs.archive'
            with zipfile.ZipFile(archive, 'w') as zipped:
                zipped.writestr('../escaped', b'bad')
            result = subprocess.run(['python3', str(SCRIPTS / 'extract-gpu-libs.py'), str(archive), str(root / 'out')], capture_output=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse((root / 'escaped').exists())


class ReleaseScriptTests(unittest.TestCase):
    def verify(self, root: Path, data: bytes, name: str) -> subprocess.CompletedProcess:
        download = root / 'download.bin'
        download.write_bytes(data)
        return subprocess.run(
            ['bash', str(SCRIPTS / 'verify-sha256.sh'), str(download), name],
            env={**os.environ, 'CHECKSUMS_FILE': str(root / 'checksums.txt')},
            capture_output=True, text=True,
        )

    def test_downloads_are_checked_against_the_checksums_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            digest = hashlib.sha256(b'archive').hexdigest()
            (root / 'checksums.txt').write_text(f'# comment\n{digest.upper()}  good.tar.bz2\n')
            self.assertEqual(self.verify(root, b'archive', 'good.tar.bz2').returncode, 0)
            tampered = self.verify(root, b'tampered', 'good.tar.bz2')
            self.assertNotEqual(tampered.returncode, 0)
            self.assertIn('mismatch', tampered.stderr)
            unlisted = self.verify(root, b'archive', 'other.tar.bz2')
            self.assertNotEqual(unlisted.returncode, 0)
            self.assertIn('No SHA-256', unlisted.stderr)

    def test_checksums_file_is_well_formed(self):
        lines = (SCRIPTS.parent / '.github/checksums.txt').read_text().splitlines()
        entries = [line.split() for line in lines if line.strip() and not line.startswith('#')]
        self.assertTrue(entries)
        for entry in entries:
            self.assertEqual(len(entry), 2, entry)
            self.assertRegex(entry[0], r'^[0-9a-f]{64}$')
        names = [name for _, name in entries]
        self.assertEqual(len(names), len(set(names)), 'a file is listed twice')

    def write_versions(
        self,
        root: Path,
        package: str,
        tauri: str,
        workspace: str,
        package_lock: str | None = None,
        cargo_lock: str | None = None,
    ) -> None:
        (root / 'src-tauri').mkdir()
        (root / 'package.json').write_text(json.dumps({'version': package}))
        lock_version = package_lock or package
        (root / 'package-lock.json').write_text(json.dumps({
            'version': lock_version,
            'packages': {'': {'version': lock_version}},
        }))
        (root / 'src-tauri/tauri.conf.json').write_text(json.dumps({'version': tauri}))
        (root / 'src-tauri/Cargo.toml').write_text('[package]\nname = "app"\nversion.workspace = true\n')
        (root / 'crates/opendictate-core').mkdir(parents=True)
        (root / 'crates/opendictate-core/Cargo.toml').write_text('[package]\nname = "opendictate-core"\nversion.workspace = true\n')
        (root / 'Cargo.toml').write_text(f'[workspace.package]\nversion = "{workspace}"\n')
        locked = cargo_lock or workspace
        (root / 'Cargo.lock').write_text(
            f'[[package]]\nname = "opendictate"\nversion = "{locked}"\n\n'
            f'[[package]]\nname = "opendictate-core"\nversion = "{locked}"\n'
        )

    def check_version(self, root: Path, tag: str) -> subprocess.CompletedProcess:
        return subprocess.run(['python3', str(SCRIPTS / 'check-version.py'), tag, str(root)], capture_output=True, text=True)

    def test_tag_must_match_every_version(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.write_versions(root, '1.2.3', '1.2.3', '1.2.3')
            self.assertEqual(self.check_version(root, 'v1.2.3').returncode, 0)
        for wrong in ('tauri', 'workspace', 'package_lock', 'cargo_lock'):
            with self.subTest(wrong=wrong), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                self.write_versions(
                    root,
                    '1.2.3',
                    '1.2.4' if wrong == 'tauri' else '1.2.3',
                    '1.2.4' if wrong == 'workspace' else '1.2.3',
                    package_lock='1.2.4' if wrong == 'package_lock' else None,
                    cargo_lock='1.2.4' if wrong == 'cargo_lock' else None,
                )
                result = self.check_version(root, 'v1.2.3')
                self.assertNotEqual(result.returncode, 0)
                self.assertIn('1.2.4', result.stderr)

    def test_tag_must_match_direct_and_inherited_crate_versions(self):
        for manifest in ('crates/opendictate-core/Cargo.toml', 'Cargo.toml'):
            with self.subTest(manifest=manifest), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                self.write_versions(root, '1.2.3', '1.2.3', '1.2.3')
                for crate in ('src-tauri', 'crates/opendictate-core'):
                    (root / crate / 'Cargo.toml').write_text('[package]\nversion = "1.2.3"\n')
                path = root / manifest
                path.write_text(path.read_text().replace('1.2.3', '1.2.4'))
                result = self.check_version(root, 'v1.2.3')
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(manifest, result.stderr)

    def test_repository_versions_agree(self):
        package = json.loads((SCRIPTS.parent / 'package.json').read_text())['version']
        self.assertEqual(self.check_version(SCRIPTS.parent, f'v{package}').returncode, 0)


if __name__ == '__main__':
    unittest.main()
