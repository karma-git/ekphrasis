# Working on Lumo

Lumo is a Rust workspace. Read [Contributing](CONTRIBUTING.md) for setup and
[Architecture](docs/architecture.md) for the crate boundaries.

- Keep desktop, CLI and stdio MCP behavior consistent through the shared
  services in `crates/lumo`. The desktop executable is `lumo-gui`. Its sibling
  `lumo` binary serves as the recipe renderer. Keep `cargo check -p lumo --locked`
  headless. Check CLI listing changes against the [JSON Schema](docs/schemas/photos-list.schema.json)
  and gallery/MCP parity tests.
- Write code, documentation and PR material in English. Keep both supported UI
  languages working. Preserve localized strings, multilingual fixtures and
  the historical nature of the planning archive.
- Use `task lint`, `task test` and `task build` from the repository root.
  Keep quality checks in the local pre-commit hooks. Add regression tests for
  behavior changes. For packaging changes run `task release` on a supported host.
- Use disposable libraries for tests. Keep originals and saved edits intact.
  Never commit private photos, model weights, provider credentials or personal
  profiles. Use local fakes for AI and network operations in ordinary tests.
- Update the relevant guides in `docs/` with behavior changes. For site changes
  run `bash site/build.sh`. Only reviewed user guides and sample screenshots
  belong on the [documentation site](site/README.md).
- Use a feature branch and a pull request. Keep publishing permissions out of
  PR jobs. Local release tasks only package and verify artifacts.
