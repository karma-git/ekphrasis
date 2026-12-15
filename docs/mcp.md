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
| `import_photo` | Import a file | absolute `path` |
| `edit_photo` | Start a Codex edit | `id`, `prompt` |
| `apply_tools` | Apply local adjustments | `id`, `ops` object |
| `auto_adjust` | Automatic local adjustments | `id` |
| `smart_crop` | Find/apply crop | `id`, `aspect` such as `4:5` |
| `erase` | Start masked fill | `id`, absolute `mask_path`, `engine` (`lama`/`codex`) |
| `remove_background` | Start background operation | `id`, `mode` (`transparent`/`color`/`blur`) |
| `export_photo` | Export a version | `id`, `format`, absolute `out_path` |
| `list_styles` | List saved styles | — |
| `apply_style` | Start a batch | `style_id`, `ids` array |
| `list_batches` | List saved batch IDs and progress | — |
| `batch_control` | Manage a batch | `job_id`, `action` |
| `job_status` | Poll status and recent log | `job_id` |

Optional arguments and their schemas are returned by MCP tool discovery and defined
in [`mcp.rs`](../crates/ekphrasis/src/mcp.rs). Editing tools can select a base
version with `from`; export uses `version`. Export refuses paths inside the library
and refuses symlink targets. Existing files require explicit `overwrite: true`.

Long-running tools return a `job_id`, such as `photo:PHOTO_ID` or `batch:BATCH_ID`.
Poll `job_status` for `status`, `result`, and the last 50 log lines. Single-photo
jobs require the same live server process. Batches persist across restarts.
There is no tool for deleting photos.

## Batch workflow

1. Use `list_photos` to select IDs, optionally filtering for `"flag": "pick"`.
   Pass `"test_first": true` to `apply_style` to process a diverse sample first.
   Omitting this argument starts the full batch immediately.
2. Poll `job_status` until `review`. Inspect the result items with `sample: true`.
   Each item has a photo ID (`pid`), a base version (`base`) and an output version
   (`n`) on success. Use `batch_control` with `action: "retry"` to repeat failures.
3. After review, call `batch_control` with the returned `job_id` and `action: "approve"`
   to run the remainder or `"rollback"` to restore the previous selections.
   Rollback preserves the version tree.

Use `pause` or `cancel` on the server running the batch. Pause drains active work.
After a restart, find the `job_id` via `list_batches` and send `resume` for a
`paused` batch. A `review` still requires approval. Use `retry` for a batch
with status `error` to run only the failed items. Completed photos survive cancellation.

Only connect trusted clients: tools can read supplied import paths, write exports,
modify library contents, and invoke Codex with selected images.
