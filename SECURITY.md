# Security

Ekphrasis is experimental local software. Only the latest default-branch revision
is maintained; there is no supported stable release series yet.

Please report suspected vulnerabilities privately through the repository's GitHub
Security → Advisories → Report a vulnerability action when available. If it is not
enabled, open an issue asking the maintainer for a private reporting channel without
including exploit details, credentials, or private images. Do not publish secrets in
an issue. No response-time guarantee is offered.

Include the affected revision, platform, impact, and a minimal reproduction using
synthetic data. Relevant boundaries include imported files, output paths, model
loading, subprocess execution, and MCP tool calls.

Connect only trusted MCP clients and use a library folder you control. Codex-backed
features invoke an external agent with workspace-write access; review the data flow
in [Privacy and data](docs/privacy.md).
