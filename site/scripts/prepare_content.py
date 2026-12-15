#!/usr/bin/env python3
"""Stage only explicitly approved user guides; never crawl repository Markdown."""
from pathlib import Path
import re
import shutil

SITE = Path(__file__).resolve().parents[1]
REPO = SITE.parent
GUIDES = ("installation", "user-guide", "cli", "mcp", "recipes", "privacy")
SCREENSHOTS = ("photo.png", "style.png", "series.jpg")


def stage():
    dest = SITE / '.content'
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir()
    shutil.copyfile(SITE / 'content/index.md', dest / 'index.md')
    for name in GUIDES:
        source = REPO / 'docs' / f'{name}.md'
        text = source.read_text()
        title = text.splitlines()[0].removeprefix('# ')
        text = text.partition('\n')[2].lstrip()

        def link(match):
            label, target = match.groups()
            if '://' in target or target.startswith('#'):
                return match.group(0)
            path, sep, anchor = target.partition('#')
            resolved = (source.parent / path).resolve()
            if resolved.parent == REPO / 'docs' and resolved.stem in GUIDES:
                return f'[{label}]({resolved.name}{sep}{anchor})'
            # Source-code and license references stay on GitHub, outside the site.
            relative = resolved.relative_to(REPO)
            return f'[{label}](https://github.com/karma-git/ekphrasis/blob/main/{relative}{sep}{anchor})'

        text = re.sub(r'\[([^\]]+)\]\(([^)]+)\)', link, text)
        (dest / f'{name}.md').write_text(f'---\ntitle: {title}\n---\n\n{text}')
    # Stage only reviewed captures. Extra files beside them stay private.
    (dest / 'screens').mkdir()
    for name in SCREENSHOTS:
        shutil.copyfile(SITE / 'content/screens' / name, dest / 'screens' / name)
    expected = {'index.md', 'screens', *(f'{name}.md' for name in GUIDES)}
    actual = {file.name for file in dest.iterdir()}
    if actual != expected:
        raise SystemExit(f'Unexpected staged content: {actual ^ expected}')
    print(f'Staged {1+len(GUIDES)} user pages and {len(SCREENSHOTS)} screenshots.')


if __name__ == '__main__':
    stage()
