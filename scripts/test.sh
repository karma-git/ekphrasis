#!/usr/bin/env bash
# Keep normal tests independent of the user's library, provider settings and API keys.
set -euo pipefail
cd "$(dirname "$0")/.."
for key in "${!LUMO_@}" "${!EKPHRASIS_@}"; do
  unset "$key"
done
unset OPENAI_API_KEY ANTHROPIC_API_KEY GEMINI_API_KEY
scratch="$(mktemp -d "${TMPDIR:-/tmp}/lumo-tests.XXXXXX")"
trap 'rm -rf -- "$scratch"' EXIT
# macOS TMPDIR ends in a slash. Give tests one absolute path without doubled separators.
KIROCREW_SCRATCH="$(cd -- "$scratch" && pwd -P)"
export KIROCREW_SCRATCH
cargo test --workspace --locked
