# CLI reference

`ekphrasis [--root PATH] [--json] COMMAND` uses `--root`, then `EKPHRASIS_ROOT`,
then the current directory as the library. `--json` requests machine-readable output;
logs/errors can still appear on stderr. Use `--help` on any command for exact arguments.

Examples below assume the binary is on PATH and `EKPHRASIS_ROOT` points to a library.
Replace `PHOTO_ID` and `STYLE_ID` with IDs from list commands.

```sh
ekphrasis doctor
ekphrasis photos import /absolute/path/photo.jpg /absolute/path/other.png
ekphrasis photos import --reference /absolute/path/shoot/frame.jpg
ekphrasis photos relink PHOTO_ID /absolute/path/moved/frame.jpg
ekphrasis --json photos list
ekphrasis photos show PHOTO_ID
ekphrasis edit PHOTO_ID "Warm the light" --from 0
ekphrasis edit PHOTO_ID "Remove the sign" --model MODEL_NAME
ekphrasis tools auto PHOTO_ID
ekphrasis tools smartcrop PHOTO_ID --aspect 4:5
ekphrasis tools apply PHOTO_ID --ops '{"adj":{"exposure":0.3}}'
ekphrasis erase PHOTO_ID --mask /absolute/path/mask.png --engine lama
ekphrasis erase PHOTO_ID --mask /absolute/path/mask.png --engine codex --hint "Continue the wall"
ekphrasis background PHOTO_ID --mode transparent
ekphrasis background PHOTO_ID --mode color --color '#ffffff'
ekphrasis background PHOTO_ID --mode blur --blur 50
ekphrasis export PHOTO_ID --version 1 --format jpeg --quality 92 --max-side 2048 -o /absolute/path/export.jpg
ekphrasis export PHOTO_ID --format webp --strip-metadata -o /absolute/path/share.webp
```

By default, export includes any imported EXIF, including GPS coordinates. Use
`--strip-metadata` to remove EXIF. All formats retain the sRGB ICC profile.

Erase masks are full-size grayscale images matching the source dimensions.
The `tools apply` command accepts a [recipe](recipes.md) with an `ops` array
or a [manual controls object](../crates/ek-imaging/src/ops.rs). Use
`tools rerender PHOTO_ID --version 1` to replay the saved recipe from its parent.
Add `--ops` with a replacement recipe to revise the grade.

```sh
ekphrasis styles create --name "Warm film" --from-photo PHOTO_ID
ekphrasis styles create --name "Warm film" --text /absolute/path/steps.txt
ekphrasis styles import-lut /absolute/path/film.cube --name "Film"
ekphrasis styles list
ekphrasis styles show STYLE_ID
ekphrasis styles compile STYLE_ID
ekphrasis styles apply STYLE_ID PHOTO_ID OTHER_PHOTO_ID --from-original
```

The text file contains one style step per line. Use either `--from-photo` or `--text`.
The hidden renderer command needs no library root:

```sh
ekphrasis style-render style.json input.jpg output.png --compare reference.png
```

`ekphrasis photos delete PHOTO_ID` deletes a photo from the library. Back up important
photos first; the MCP interface intentionally has no delete tool.

| Exit code | Meaning |
| --- | --- |
| 0 | Success |
| 1 | Operation or dependency error |
| 2 | Invalid command-line arguments |
| 3 | Photo busy |
| 130 | Interrupted edit (Ctrl+C); Codex is stopped without committing a new version |

For MCP use `ekphrasis mcp`; see the [MCP reference](mcp.md).

## Photo review

```sh
ekphrasis --json analyze-photo PHOTO_ID --version 0
ekphrasis --json contact-sheet PHOTO_ID@0 PHOTO_ID OTHER_PHOTO_ID --columns 3 -o series.jpg
```

`analyze-photo` returns JSON. It reports the selected version's pixel dimensions,
then analyzes a sample with a long side of at most 1024 px. Transparency is
composited over white. These values help compare similar frames.

| Field | Meaning |
| --- | --- |
| `histogram` | 16 luma counts from dark (0–15) to light (240–255) |
| `mean_luma` | Average Rec. 709 weighted RGB intensity, 0–255 |
| `ev_offset` | Estimated correction in stops toward 18% gray, limited to ±5. Positive means brighten |
| `shadow_clip_pct`, `highlight_clip_pct` | Percentage of sampled pixels with luma ≤2 or ≥253 |
| `rgb_cast` | Mean red, green and blue minus the three-channel mean in 8-bit units |
| `sharpness` | Variance of the four-neighbor luma Laplacian. Higher values indicate more edge detail or noise |

`contact-sheet` writes a new JPEG labeled with photo IDs and version numbers.
Give 1–64 IDs, optionally followed by `@VERSION`. Omit the version to use the
current one. Choose 1–8 columns or let the command choose a near-square layout.
Existing files are protected. Both review commands leave photo versions unchanged.

## AI providers

Ekphrasis uses Codex CLI by default. Choose providers independently in the
environment of the CLI or MCP server. The desktop app starts with those choices.
Settings → AI providers lets you save different choices in the desktop profile
and reopen the library once jobs finish. Restart the app after changing its
environment. A Finder launch may have a different environment from Terminal.

- `EKPHRASIS_VISION_PROVIDER` selects recipe generation, style compilation,
  QA and captions. Set `EKPHRASIS_VISION_MODEL` to a multimodal model ID for
  direct API calls.
- `EKPHRASIS_IMAGE_PROVIDER` selects generative styles, masked fill and the
  desktop editor's **GTA VI Poster**, **Studio Ghibli** and **JJK · Shibuya**
  presets.
  Set `EKPHRASIS_IMAGE_MODEL` to an image-editing model ID for direct APIs.
- Regular prompt edits go to the vision provider by default. Direct vision models
  return recipes rendered locally at full resolution. Set
  `EKPHRASIS_IMAGE_EDITS=1` to send prompt edits to the image provider instead.
  A selected Codex runner retains its native choice of recipe or image editing.
  `edit --model` overrides the model for that one invocation.
- Use `--engine provider` for the configured generative fill. `--engine codex`
  requires the selected image provider to be Codex. `--engine lama` stays local.

| Provider value | Roles | Connection |
| --- | --- | --- |
| `codex` | Both | Existing Codex CLI and login |
| `openai` | Both | `OPENAI_API_KEY`, Chat Completions or Images Edits (e.g. `gpt-image-1`) |
| `anthropic` | Vision | `ANTHROPIC_API_KEY`, Messages |
| `gemini` | Both | `GEMINI_API_KEY`, generateContent with a bare model ID |
| `openai-compatible` | Vision | `EKPHRASIS_OPENAI_BASE_URL` including the API prefix (e.g. `https://example.org/v1`), optional `EKPHRASIS_COMPATIBLE_API_KEY` |
| `ollama` | Vision | Local OpenAI-compatible endpoint at `127.0.0.1:11434/v1` |
| `lm-studio` | Vision | Local OpenAI-compatible endpoint at `127.0.0.1:1234/v1` |
| `off` | Either | Explicitly disable the role |
| `antigravity` | Unavailable | [MCP client](mcp.md) discovery verified. Execution disabled pending image and permission tests. |

For local recipe edits with a vision model already installed in Ollama, replace
`MODEL_ID` with that model's name.

```sh
export EKPHRASIS_VISION_PROVIDER=ollama
export EKPHRASIS_VISION_MODEL=MODEL_ID
export EKPHRASIS_IMAGE_PROVIDER=off
ekphrasis --json doctor
ekphrasis edit PHOTO_ID "Warm the midtones"
```

The `capabilities` row reports per-task flags. Checks validate configuration
without a model call. Confirm model access, format support and billing with
your provider. Missing or unsupported features fail on the selected provider.
Local tools, compiled recipes, LUTs and exports remain available.

Generative batches remember the selected image service, endpoint and model
in the batch digest. This also covers the vision service when QA is enabled.
Restore those settings to approve, resume or retry an existing batch. To change
providers, start a new batch. Rotating an API key does not invalidate a batch.
QA may trigger additional paid generations after a low score. A failed direct
API request stops work on that photo until you retry.
