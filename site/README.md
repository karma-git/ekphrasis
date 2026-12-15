# User documentation site

Quartz v4.5.2 and plain Markdown, matching the stack used in `karma-git/greek`.
The publication target is <https://karma-git.github.io/ekphrasis/> on GitHub Pages.
This file is contributor documentation and is **not** included in the site.

## Content boundary

`content/index.md` is the site's home page. `scripts/prepare_content.py` copies only
six explicitly approved guides from `docs/` into ignored `.content/`:
`installation`, `user-guide`, `cli`, `mcp`, `recipes`, and `privacy`.

Only the named images in `SCREENSHOTS` are copied from `content/screens/`.
The output check verifies that these assets survived the build.

This keeps a single source for user guides while excluding repository READMEs,
contributor/agent instructions, architecture, release audits, and `.kiro` specs.
Repository-relative links to code and license references become external GitHub
links; the linked files are not copied or indexed by the site.

`check_output.py` checks the generated HTML and search index against the exact user
page set. Adding an arbitrary Markdown file to the repository cannot publish it.
Adding a new user guide requires an intentional allowlist and navigation update.

## Build

From the repository root, with Node 22+, npm, git, and Python 3.9+:

```sh
bash site/build.sh
```

The build clones the pinned Quartz tag into ignored `.quartz/`, installs its locked
npm dependencies, applies our configuration/layout, and emits ignored `public/`.
The build replaces `.quartz/` and `.content/`; do not keep manual edits there.
The project-site base URL includes `/ekphrasis` for canonical URLs and sitemap links.

## GitHub Pages

`.github/workflows/pages.yml` builds and verifies documentation changes in PRs.
Only `main` pushes or manual runs on `main` can upload/deploy the Pages artifact.
The deployment uses the `github-pages` environment and job-scoped Pages/OIDC write
permissions. PR jobs have read-only repository access and cannot deploy.

Repository Settings → Pages must use GitHub Actions as the publishing source.
The site goes live after merging the workflow into `main`; a successful PR build
alone does not publish it. No Cloudflare project or custom domain is required.
