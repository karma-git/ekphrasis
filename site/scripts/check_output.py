#!/usr/bin/env python3
"""Ensure generated Markdown/HTML/search contain only the approved user pages."""
import json
from pathlib import Path
from prepare_content import GUIDES, SITE, SCREENSHOTS

expected = {'index', *GUIDES}
output = SITE / 'public'
for name in SCREENSHOTS:
    source = SITE / 'content/screens' / name
    if (output / 'screens' / name).read_bytes() != source.read_bytes():
        raise SystemExit(f'Screenshot mismatch: {name}')
index = json.loads((output / 'static/contentIndex.json').read_text())
actual = set(index)
if actual != expected:
    raise SystemExit(f'Unexpected search index pages: {actual ^ expected}')
html = {p.relative_to(output).with_suffix('').as_posix() for p in output.rglob('*.html')}
if html != expected | {'404'}:
    raise SystemExit(f'Unexpected HTML pages: {html ^ (expected | {"404"})}')
for suffix in ('*.md', '*.md.txt'):
    for path in output.rglob(suffix):
        if path.stem not in expected:
            raise SystemExit(f'Unexpected Markdown download: {path}')
for slug in expected:
    if not (output / f'{slug}.html').is_file():
        raise SystemExit(f'Missing page: {slug}')
print(f'Verified {len(actual)} user pages, search index, and HTML publication boundary.')

# Quartz emits extensionless internal links; GitHub Pages serves their .html files.
from html.parser import HTMLParser
from urllib.parse import unquote, urljoin, urlsplit


class Page(HTMLParser):
    def __init__(self, text):
        super().__init__()
        self.ids = set()
        self.links = []
        self.feed(text)

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if 'id' in attrs:
            self.ids.add(attrs['id'])
        if tag == 'a' and attrs.get('href'):
            self.links.append(attrs['href'])


pages = {p: Page(p.read_text()) for p in output.rglob('*.html')}
for path, page in pages.items():
    base = 'https://karma-git.github.io/ekphrasis/' + path.relative_to(output).as_posix()
    for href in page.links:
        url = urlsplit(urljoin(base, href))
        if url.netloc != 'karma-git.github.io' or not url.path.startswith('/ekphrasis/'):
            continue
        relative = unquote(url.path.removeprefix('/ekphrasis/'))
        target = output / (relative or 'index.html')
        if not target.suffix:
            target = target.with_suffix('.html')
        if not target.exists():
            raise SystemExit(f'Broken link in {path.name}: {href}')
        if url.fragment and target in pages and unquote(url.fragment) not in pages[target].ids:
            raise SystemExit(f'Broken heading link in {path.name}: {href}')
print('Verified generated internal links and heading anchors for the GitHub Pages project path.')
