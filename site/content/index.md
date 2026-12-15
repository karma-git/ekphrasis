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
your computer. Codex is the default AI provider. Choose a local vision model or
a remote service in [[cli#ai-providers|provider settings]]. Review
[[privacy|what each provider receives]] before editing sensitive photos.

## Current limits

Ekphrasis is experimental. The Mac app requires Apple Silicon and macOS 13+.
The app has an ad-hoc signature and lacks Apple notarization. Individual jobs
stop when you quit. Interrupted style batches can resume from **Styles → Batches**.
Review generative results for changes to fine details.
For help with the bundled recipe renderer, see
[[installation#troubleshooting|installation troubleshooting]].
