# MCP reference

Run `ekphrasis --root /absolute/path/to/library mcp` as a stdio server. Use an
absolute binary path in your MCP client's configuration. The server exposes the
same local services as the editor; it is not an HTTP server.

## Client configuration

Run one of these commands with the installed binary and your library path.
Each prints a configuration without changing the client or opening the library.

```sh
ekphrasis --root "/absolute/path/to/library" mcp config claude-code
ekphrasis --root "/absolute/path/to/library" mcp config cursor
ekphrasis --root "/absolute/path/to/library" mcp config codex
ekphrasis --root "/absolute/path/to/library" mcp config antigravity
```

Merge the resulting `mcpServers` entry into the client's JSON configuration. For
Codex, copy the printed `[mcp_servers.ekphrasis]` table into `~/.codex/config.toml`.
Restart or reload the MCP connection after changing paths. The executable path
and the library are absolute, so paths containing spaces work without a shell.

For a workflow guide, see the [agent skill](../skills/ekphrasis/SKILL.md) and
[agent reference](../llms.txt).

## Tools

| Tool | Purpose | Required arguments |
| --- | --- | --- |
| `list_photos` | List library photos | — |
| `show_photo` | Read metadata and version tree | `id` |
| `import_photo` | Import a file | absolute `path`, optional `reference: true` to leave the original in place |
| `render_preview` | Return an inline JPEG | `id` |
| `analyze_photo` | Read exposure, color and sharpness metrics | `id` |
| `contact_sheet` | Return a labeled JPEG grid | `frames` array |
| `apply_recipe` | Apply an ordered recipe locally | `id`, `recipe` object |
| `edit_photo` | Start an AI edit | `id`, `prompt` |
| `apply_tools` | Apply local adjustments | `id`, `ops` object |
| `auto_adjust` | Automatic local adjustments | `id` |
| `smart_crop` | Find/apply crop | `id`, `aspect` such as `4:5` |
| `erase` | Start masked fill | `id`, absolute `mask_path`, `engine` (`lama`/`codex`/`provider`) |
| `remove_background` | Start background operation | `id`, `mode` (`transparent`/`color`/`blur`) |
| `export_photo` | Export a version | `id`, `format`, absolute `out_path` |
| `list_styles` | List saved styles | — |
| `create_style` | Save a local recipe or create a draft | `name`, one of `recipe`, `text`, `from_photo` |
| `compile_style` | Start AI compilation | `style_id` |
| `inspect_style` | Check status, metadata and script recipe | `style_id` |
| `apply_style` | Start a batch | `style_id`, `ids` array |
| `list_batches` | List saved batch IDs and progress | — |
| `batch_control` | Manage a batch | `job_id`, `action` |
| `job_status` | Poll status and recent log | `job_id` |

Optional arguments and their schemas are returned by MCP tool discovery and defined
in [`mcp.rs`](../crates/ekphrasis/src/mcp.rs). Editing tools can select a base
version with `from`; export uses `version`. Export refuses paths inside the library
and refuses symlink targets. Existing files require explicit `overwrite: true`.
By default `export_photo` includes imported EXIF, which can contain GPS data.
Set `strip_metadata` to `true` to omit EXIF and retain the sRGB ICC profile.

## Review a photo or series

Each result starts with JSON text. `render_preview` adds an inline JPEG of the
current version or a specific `version`. Set `max_side` to 1–1600 pixels
(default 1024). The JPEG contains pixels only, with transparency over white.
`analyze_photo` also accepts `version`. See [diagnostic units and limits](cli.md#photo-review).

For a before/after comparison call `contact_sheet` with these arguments.

```json
{"frames":[{"id":"PHOTO_ID","version":0},{"id":"PHOTO_ID"}],"columns":2}
```

Supply 1–64 frames and optionally 1–8 columns. The default arranges a near-square
grid. Each frame has a photo ID and an optional version number. The JSON result
lists the resolved versions in the same row-major order as the labels. Request
smaller groups if the client caps image or context size.

## Edit and save a look

Call `apply_recipe` with an inline [recipe](recipes.md). This example edits
version 0 and includes a JPEG in the response.

```json
{"id":"PHOTO_ID","from":0,"recipe":{"ops":[{"op":"adjust","exposure":0.2},{"op":"vignette","amount":-0.18}]},"preview":true}
```

The local renderer records the recipe on a new version. To refine it, read
`recipe` and `parent` from that version in `show_photo`, then send the updated
recipe with `from` set to the parent. The `ops` parameter on `apply_tools`
also accepts the same recipe object. Omit `from` to edit the
current version. Inline recipes accept 1–64 operations and cannot reference
external LUT files. `apply_tools`, `auto_adjust` and `smart_crop` also accept
`preview: true`. If preview encoding fails after the edit, the response includes
`preview_error`. Request a separate preview to avoid repeating the edit.

Call `create_style` with a name and a recipe to reuse the same operations across
a series without starting an AI process.

```json
{"name":"Soft warmth","recipe":{"ops":[{"op":"adjust","temperature":12}]}}
```

Alternatively, provide `text` (one step per line) or `from_photo` (the ID of an
edited photo) to create a draft. Pass its `id` as `style_id` to `compile_style`.
This invokes the AI backend with the style instructions and reference images.
Poll `inspect_style` until the status changes from `compiling` to `ready` or
`error`. Review the resulting `kind` before applying the style. A generative
style can invoke the backend on each photo. Recompiling a ready style requires
`overwrite: true` and replaces compiled assets, even if recompilation fails.

Async photo edits and style batches return a `job_id`, such as `photo:PHOTO_ID` or
`batch:BATCH_ID`. Poll `job_status` for status, result and the last 50 log lines.
Single-photo jobs require the same live server. Batches persist across restarts.
Set `preview: true` on this poll for a completed single-photo job to receive
an inline JPEG. Use `contact_sheet` to compare completed batch results.

## Batch workflow

1. Use `list_photos` to select IDs, optionally filtering for `"flag": "pick"`.
   Pass `"test_first": true` to `apply_style` to process a diverse sample first.
   Omitting this argument starts the full batch immediately.
2. Poll `job_status` until `review`. Inspect the result items with `sample: true`.
   Set `preview: true` on the poll to see the before and after frames side by
   side in a labeled contact sheet. Each item has a photo ID (`pid`), a base
   version (`base`) and an output version (`n`) on success.
   Use `batch_control` with `action: "retry"` to repeat failures.
3. After review, call `batch_control` with the returned `job_id` and `action: "approve"`
   to run the remainder or `"rollback"` to restore the previous selections.
   Rollback preserves the version tree.

Use `pause` or `cancel` on the server running the batch. Pause drains active work.
After a restart, find the `job_id` via `list_batches` and send `resume` for a
`paused` batch. A `review` still requires approval. Use `retry` for a batch
with status `error` to run only the failed items. Completed photos survive cancellation.

Connect only trusted clients. Tools can read files, write exports, modify the
library and start AI jobs. Clients receive requested previews and contact sheets
and may forward them to their own providers. See [privacy](privacy.md).

Configure the [AI providers](cli.md#ai-providers) in the server's environment.
The `provider` erase engine uses the selected image provider. `codex` is
accepted only when Codex is selected. Client configuration and server-side
AI authentication are independent.
