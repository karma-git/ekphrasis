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
export KIROCREW_SCRATCH="$scratch"
cargo test --workspace --locked
