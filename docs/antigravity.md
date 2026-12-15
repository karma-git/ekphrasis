# Google Antigravity feasibility

Investigation for [#12](https://github.com/karma-git/ekphrasis/issues/12).
On Linux x86-64, Antigravity CLI **1.5.31** discovered the Ekphrasis MCP tools.
An authenticated tool call still needs a live test. **Keep the execution
backend disabled for Antigravity** until its image handling and permission
boundaries pass the checks below. Keep Codex as the default.

## Antigravity as an MCP client

The test ran the [official Linux release](https://github.com/google-antigravity/antigravity-cli/releases/tag/1.5.31)
in a temporary home with no sign-in, using Ekphrasis at `1a743e3`. In a
disposable profile, use an unused server name and absolute paths. Registration
persists and can replace a same-named entry.

```sh
agy mcp add --type stdio ekphrasis -- "/path/to/ekphrasis" --root "/path/to/test library" mcp
agy mcp list
agy mcp remove ekphrasis
```

Registration preserved spaces in both paths and wrote the
[`mcpServers` structure](mcp.md) to `~/.gemini/config/mcp_config.json`.
Listing showed `enabled`. A separate stdio trace showed the actual
`antigravity-client` requesting `server/discover` and `tools/list` with
protocol version `2026-07-28`. Ekphrasis returned all 13 tools in that build.
No model turn or `tools/call` was involved.

Reproduce with Python 3 on Linux in a disposable account without a saved Google
login. Supply the actual CLI binaries. This opt-in probe creates a temporary
home and library, records only the test server's traffic, then removes them.

```sh
cargo build --locked -p ekphrasis
python3 scripts/check_antigravity.py /path/to/antigravity target/debug/ekphrasis
```

The [probe](../scripts/check_antigravity.py) uses a version-specific behavior.
In 1.5.31, `agy -p /mcp` performs discovery before rejecting the interactive
panel with exit 2. The probe requires the actual list reply as well as that
expected error. For normal use, open `/mcp` interactively.

As a control, a separate stdio client ran with Codex absent from PATH.
It listed an empty library, imported a 64×48 fixture, read v0, applied +0.5 EV
with `apply_tools`, read the new v1, listed styles and exported v1 to PNG
outside the library. Source bytes were unchanged.

| Operation at the tested revision | What runs inside Ekphrasis |
| --- | --- |
| Photo/version access, manual adjustments, smart crop, export, listing styles, applying a compiled script or LUT | Local Rust code |
| Background removal or `erase` with `lama` | Local ONNX inference, weights may download on first use |
| `edit_photo`, `erase` with `codex`, generative `apply_style` and its optional QA | Codex, even when Antigravity requests the tool |
| Style compilation and Mac caption generation | Codex in the application, outside this MCP tool list |

The client may send tool results to its own model. Only register a trusted
server, review what it can read and write, and use synthetic images for tests.
The CLI started the MCP process with `--sandbox` enabled. Treat that server as
a separate process with its own filesystem access. See [Privacy](privacy.md).

## Antigravity as an execution backend

The [CLI authentication guide](https://github.com/google-antigravity/antigravity-cli/blob/1.5.31/README.md#authentication)
describes the system keyring, Google Sign-In, remote login and enterprise GCP
project onboarding. No account or model tier was tested. Use the user's
existing choice and check `agy login --status` before dispatch. It returned
1 in the clean profile. Let the user handle sign-in separately.

* **Invocation.** CLI help exposes `-p`, `--output-format stream-json`,
  `--json-schema` for the final result and `--print-timeout`. In this CLI,
  `-i` means interactive prompt. It cannot substitute for Codex image
  attachment. Test a read of a staged PNG and verify pixel-dependent output.
* **Failure and cancellation.** With closed stdin, `--sandbox` and a two-second
  print timeout, a prompt still waited for login after four seconds. SIGINT
  produced exit 1, an NDJSON `event=result` with `result.status=ERROR` and
  zero turns. The test MCP child exited. Stderr contained an OAuth URL.
  Redact it, enforce an outer deadline covering startup and reap the process
  group. Cancellation during an authenticated turn remains unverified.
* **Output.** The [CLI changelog](https://github.com/google-antigravity/antigravity-cli/blob/1.5.31/CHANGELOG.md)
  describes `init`, `step_update`, `result`, partial results and media
  limits. Unsupported images can become text placeholders. Successful image
  input, recipe generation, inpainting and retrieval of generated pixels
  remain unverified. A local `style-render` control produced a 64×48 PNG.
  A fake Codex process also invoked the renderer successfully during style
  compilation.

## Proposed integration boundary

[ProcessRunner](../crates/ek-codex/src/runner.rs) and
[App](../crates/ekphrasis/src/app.rs) currently couple argument construction,
JSONL, thread IDs, prompts and generated-file discovery to Codex. For
[#15](https://github.com/karma-git/ekphrasis/issues/15), separate structured
tasks from image production. Keep the existing Codex adapter and its fallback
directory private to that adapter.

1. Pass a request containing task, model, instruction, staged image roles
   (source, mask, reference), workspace policy, deadline and cancellation
   token. Keep photo locks and version commits in Ekphrasis.
2. Emit started, progress, warning and terminal events. Return a validated
   recipe, QA score, caption or decoded image, plus an optional provider run
   ID. Reject a nonzero exit, missing success event, partial result or malformed
   payload. Validate and render recipes locally. Accept only fresh regular
   files inside the job directory for a new file-based provider.
3. Expose `supports_recipes`, `supports_qa`, `supports_captions`,
   `supports_image_gen` and separate mask support per provider/model.
   Require verified image input and the requested isolation level where
   applicable. If unavailable, explain why in doctor, Mac Settings and CLI/MCP
   errors before submitting images. Leave local tools enabled. Never switch
   accounts, retry through another provider or relax permissions automatically.

## Remaining opt-in checks

Use a disposable signed-in profile and synthetic images only. Model calls may
incur charges. Preserve approval prompts and deny rules. Stop if the configured
policy cannot be enforced.

1. **Client.** Register the test server above, open `/mcp` and request the
   local control sequence. Check tool arguments and the output PNG. Confirm
   no Codex process starts. Remove the test entry afterwards.
2. **Structured task.** In a fresh workspace, supply a two-color PNG with
   randomly chosen left and right colors. Ask for their order and an exposure
   recipe. Compare a second run with the colors reversed. Use a supervisor
   with a hard deadline around the following candidate command.

   ```sh
   cat > schema.json <<'JSON'
   {
     "type": "object",
     "properties": {
       "left": {"type": "string"},
       "right": {"type": "string"},
       "recipe": {
         "type": "object",
         "properties": {"ops": {"type": "array", "items": {"type": "object"}}},
         "required": ["ops"]
       }
     },
     "required": ["left", "right", "recipe"]
   }
   JSON
   agy --sandbox --disable-slash-commands --print-timeout 60s \
     --output-format stream-json --json-schema schema.json \
     -p 'Inspect source.png. Report the two colors left to right and propose a +0.5 EV recipe.'
   ```

   Extract the [recipe](recipes.md) from a successful final result to
   `style.json`. Check the local render. In a separate approved
   tool test, ask the agent to invoke the same absolute binary and compare
   decoded pixels.

   ```sh
   /path/to/ekphrasis style-render style.json source.png rendered.png
   ```

3. **Image task.** Request an actual edit to a masked shape. Verify a fresh
   decodable artifact from this run, expected dimensions, changed content
   inside the mask and unchanged exterior after compositing. Record provider
   version, model, account class and approval behavior without identifiers.
4. **Failure paths.** Repeat with a denied out-of-workspace write, timeout
   and mid-turn cancellation. Verify child cleanup and no library changes.
   Extend the [fake runner tests](../crates/ek-codex/tests/runner.rs) with
   sanitized NDJSON fixtures for partial success, malformed events, denied
   tools, stale artifacts and interrupted descendants before enabling any
   capability.

Google also documents [headless mode](https://antigravity.google/docs/cli/headless/),
[CLI flags](https://antigravity.google/docs/cli/reference) and
[MCP configuration](https://antigravity.google/docs/mcp).
