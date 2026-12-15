# MCP reference

Run `ekphrasis --root /absolute/path/to/library mcp` as a stdio server. Use an
absolute binary path in your MCP client's configuration. The server exposes the
same local services as the editor; it is not an HTTP server.

A configuration for clients using the `mcpServers` convention:

```json
{
  "mcpServers": {
    "ekphrasis": {
      "command": "/absolute/path/to/ekphrasis",
      "args": ["--root", "/absolute/path/to/library", "mcp"]
    }
  }
}
```

The exact place to save this configuration depends on the client. Restart or reload
its MCP connection after changing paths.

| Tool | Purpose | Required arguments |
| --- | --- | --- |
| `list_photos` | List library photos | — |
| `show_photo` | Read metadata and version tree | `id` |
| `import_photo` | Import a file | absolute `path`, optional `reference: true` to leave the original in place |
| `edit_photo` | Start a Codex edit | `id`, `prompt` |
| `apply_tools` | Apply local adjustments | `id`, `ops` object |
| `auto_adjust` | Automatic local adjustments | `id` |
| `smart_crop` | Find/apply crop | `id`, `aspect` such as `4:5` |
| `erase` | Start masked fill | `id`, absolute `mask_path`, `engine` (`lama`/`codex`) |
| `remove_background` | Start background operation | `id`, `mode` (`transparent`/`color`/`blur`) |
| `export_photo` | Export a version | `id`, `format`, absolute `out_path` |
| `list_styles` | List saved styles | — |
| `apply_style` | Start a batch | `style_id`, `ids` array |
| `job_status` | Poll status and recent log | `job_id` |

Optional arguments and their schemas are returned by MCP tool discovery and defined
in [`mcp.rs`](../crates/ekphrasis/src/mcp.rs). Editing tools can select a base
version with `from`; export uses `version`. Export refuses paths inside the library
and refuses symlink targets. Existing files require explicit `overwrite: true`.
By default `export_photo` includes imported EXIF, which can contain GPS data.
Set `strip_metadata` to `true` to omit EXIF and retain the sRGB ICC profile.

Long-running tools return a `job_id`, such as `photo:PHOTO_ID` or `batch:BATCH_ID`.
Poll `job_status` on the same live server process for `status`, `result`, `message`,
and the last 50 log lines. Jobs are not durable across restarts. There are no tools
for deleting photos, creating styles, or compiling styles; use the app or CLI.

Only connect trusted clients: tools can read supplied import paths, write exports,
modify library contents, and invoke Codex with selected images.
