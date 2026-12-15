---
title: Ekphrasis
---

Turn photo edits described in words into a repeatable style for your entire photo series.

Ekphrasis is a photo editor with a native Mac app, a command-line interface, and an
MCP connection for AI assistants. Describe a change, refine it with local tools,
and save the result as a style for your next photos.

[Download for Apple Silicon](https://github.com/karma-git/ekphrasis/releases)
and [[installation#download-for-apple-silicon|verify your download]].

## Start here

1. [[installation|Install Ekphrasis]] and choose a folder for your photo library.
2. [[user-guide|Import and edit a photo]], using words or local tools.
3. [[user-guide#presets-styles-batches|Save a style and apply it to a series]].
4. [[user-guide#export-and-instagram-drafts|Export your photos or an Instagram draft]].

## See one recipe across three photos

“Warm the highlights, keep the shadows blue and add a subtle film grain.”
The first row shows the originals. The second shows the same
[[recipes|style recipe]] rendered on each frame.

![Three originals and their color-graded versions](screens/series.jpg)

## Guides

| Guide | What you can do |
| --- | --- |
| [[installation|Installation]] | Set up the Mac app or CLI and troubleshoot dependencies |
| [[user-guide|User guide]] | Import, edit, mask, branch versions, apply styles, and export |
| [[cli|CLI]] | Work with photos and styles from a terminal |
| [[mcp|MCP]] | Connect an assistant to the editor |
| [[recipes|Style recipes]] | Understand reusable processing recipes and color LUTs |
| [[privacy|Privacy and data]] | Understand local storage, external processing, and backups |

## Local tools and AI edits

Crop, light/color adjustments, recipe rendering, and downloaded ONNX models run on
your computer. Features using Codex send the selected images and prompts through
your installed Codex CLI and use your account's access and limits. Read
[[privacy|Privacy and data]] before editing sensitive photos.

## Current limits

Ekphrasis is experimental. The native app targets Apple Silicon and macOS 13+;
source-built bundles are locally signed, not Apple-notarized. Running jobs do not
survive closing the application, and generative results may change fine details.
For help with the bundled recipe renderer, see
[[installation#troubleshooting|installation troubleshooting]].
