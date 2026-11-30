#!/usr/bin/env python3
"""Check repository-relative Markdown link targets using only the standard library."""
from pathlib import Path
import re
import subprocess
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]


def main():
    tracked = subprocess.check_output(
        ['git', 'ls-files', '--cached', '--others', '--exclude-standard', '-z'],
        cwd=ROOT,
    ).decode().split('\0')
    errors = []
    count = 0
    for name in tracked:
        if not name.endswith('.md'):
            continue
        source = ROOT / name
        if not source.is_file():
            continue
        count += 1
        text = re.sub(r'```.*?```', '', source.read_text(), flags=re.S)
        for match in re.finditer(r'!?\[[^\]\n]*\]\(([^)\n]+)\)', text):
            target = match.group(1).strip().split(' "', 1)[0].strip('<>')
            parsed = urlsplit(target)
            if parsed.scheme or parsed.netloc or not parsed.path:
                continue
            resolved = (source.parent / unquote(parsed.path)).resolve()
            if not resolved.is_relative_to(ROOT) or not resolved.exists():
                line = text[:match.start()].count('\n') + 1
                errors.append(f'{name}:{line}: missing local target {target}')
    if errors:
        print('\n'.join(errors))
        return 1
    print(f'Checked local file targets in {count} Markdown files (external URLs and anchors excluded).')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
