"""Checks that a release tag matches every place the app version is written.

Usage: python3 scripts/check-version.py v0.4.2 [repo root]

The version lives in package.json, package-lock.json, src-tauri/tauri.conf.json,
src-tauri/Cargo.toml (directly, or inherited with `version.workspace = true`
from the root Cargo.toml), and Cargo.lock. A tag that disagrees with any of
them would ship installers that report the wrong version to the updater or
leave the lockfiles out of sync with the release tag.
"""
import json
import sys
import tomllib
from pathlib import Path


def versions(root: Path) -> dict[str, str]:
    found = {
        'package.json': json.loads((root / 'package.json').read_text(encoding='utf-8'))['version'],
    }

    package_lock = json.loads((root / 'package-lock.json').read_text(encoding='utf-8'))
    found['package-lock.json'] = package_lock.get('version', '')
    found['package-lock.json (root package)'] = package_lock.get('packages', {}).get('', {}).get('version', '')

    tauri = json.loads((root / 'src-tauri/tauri.conf.json').read_text(encoding='utf-8'))
    found['src-tauri/tauri.conf.json'] = tauri.get('version', '')

    cargo = tomllib.loads((root / 'src-tauri/Cargo.toml').read_text(encoding='utf-8'))
    version = cargo['package'].get('version')
    if isinstance(version, dict) and version.get('workspace'):
        workspace = tomllib.loads((root / 'Cargo.toml').read_text(encoding='utf-8'))
        version = workspace['workspace']['package']['version']
        found['src-tauri/Cargo.toml (workspace)'] = version
    else:
        found['src-tauri/Cargo.toml'] = version

    cargo_lock = tomllib.loads((root / 'Cargo.lock').read_text(encoding='utf-8'))
    locked = {
        package.get('name'): package.get('version', '')
        for package in cargo_lock.get('package', [])
        if package.get('name') in ('opendictate', 'opendictate-core')
    }
    for name in ('opendictate', 'opendictate-core'):
        found[f'Cargo.lock ({name})'] = locked.get(name, '')
    return found


def main() -> int:
    if len(sys.argv) not in (2, 3):
        print(__doc__, file=sys.stderr)
        return 2
    tag = sys.argv[1]
    root = Path(sys.argv[2]) if len(sys.argv) == 3 else Path(__file__).resolve().parent.parent
    expected = tag[1:] if tag.startswith('v') else tag
    found = versions(root)
    wrong = {name: value for name, value in found.items() if value != expected}
    for name, value in wrong.items():
        print(f'Tag {tag} does not match {name} version {value!r}', file=sys.stderr)
    if wrong:
        return 1
    print(f'{tag} matches package.json, lockfiles, tauri.conf.json and Cargo.toml')
    return 0


if __name__ == '__main__':
    sys.exit(main())
