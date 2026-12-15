---
name: ekphrasis
description: Use Ekphrasis over MCP to review photos, compare versions, edit with local JSON recipes, save styles and check consistency across a photo series.
---

# Review a library

Use the connected Ekphrasis MCP server. For setup, print a client entry with
`ekphrasis --root "/path/to/library" mcp config CLIENT`, where CLIENT is
`claude-code`, `cursor`, `codex` or `antigravity`.

1. Resolve IDs with `list_photos`. Read `show_photo` for current version and
   parent links. Pin the intended source using `version` for reads and `from`
   for edits. Version 0 is the original.
2. Use `analyze_photo` to compare exposure, clipping and edge detail. The EV
   estimate assumes middle gray. Respect intentional high-key or low-key looks.
3. For visual review use `render_preview` or `contact_sheet` with
   `{"frames":[{"id":"PHOTO_ID","version":0},{"id":"PHOTO_ID"}],"columns":2}`.
   Request images only within the user's sharing permissions. The client
   receives the actual pixels.
4. For critique-only requests, finish with findings and version IDs.

# Make a local edit

Use `apply_recipe` with a self-contained recipe. Auto-normalization runs first, followed by the remaining operations in order.
Each successful call creates a version. When refining the same look, reuse
the original base to avoid compounding earlier edits.

```json
{"id":"PHOTO_ID","from":0,"recipe":{"ops":[{"op":"adjust","exposure":0.2,"shadows":12},{"op":"vignette","amount":-0.15}]},"preview":true}
```

- Use 1–64 ops. Keep exposure within −2 to +2 EV and other `adjust`
  parameters within −100 to +100.
- Use `auto_normalize` once for per-frame exposure and white balance
  (`strength` 0–1). Use `clarity` or `dehaze` with `amount` from −1 to +1.
- For `hsl`, set `bands` such as `{"orange":{"hue":5,"saturation":10,"luminance":8}}`.
  Hue shifts use degrees (±180), saturation and luminance use ±100.
- Color and light ops can include `"mask":"subject"`, `"mask":"people"` or
  `"mask":{"target":"background","feather":4,"invert":false}`. First use
  may download ONNX models. Empty detections skip the operation.
- For `curves`, use 2–32 [x,y] pairs on 0–1 per channel. For `bw`, use
  strength 0–1. Use −1 to +1 for vignette amount and 0–1 for grain amount.
- For `crop` use normalized `x`, `y`, `w`, `h`. Use ±45° for `straighten`
  and multiples of 90° for `rotate`. Inline operations cannot load LUT files.

Compare the returned JPEG and `photo.current` with the source. If
`preview_error` is present, fetch the saved version with `render_preview`.
Do not repeat a committed edit just to get a preview.

# Match a series

1. Test a representative frame. Save a successful recipe with
   `create_style` using `name` and the same `recipe`. This creates a ready
   local script style.
2. For an AI-compiled style, use `text` or `from_photo` instead, then
   `compile_style` with `style_id`. Poll `inspect_style` until ready or error.
   Check `kind` and the resulting recipe. AI compilation, generative styles
   and `edit_photo` can send photos to a provider and consume quota.
3. Apply only to requested IDs with `apply_style`. Set `from_original` when
   appropriate. Avoid including the already edited test frame twice.
4. For a test batch, include `test_first: true` in `apply_style`. Poll
   `job_status` with `preview: true` to see the comparison sheet at `review`.
   Use `batch_control` with the `job_id` and `action: "approve"` when the
   user wants the remaining frames processed. Use `rollback` to restore
   previous selections. Find interrupted batches with `list_batches`.
5. Poll `job_status` with the supplied `job_id`. Compare successful outputs
   in contact sheets of up to 64 frames, quoting IDs for any outliers.
   Report failures separately. For exports, use `export_photo` with the
   chosen version and an absolute output path outside the library.
