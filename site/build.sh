#!/usr/bin/env bash
# Same pinned Quartz release as karma-git/greek; publish only staged user guides.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
quartz="$here/.quartz"
python3 "$here/scripts/prepare_content.py"
rm -rf "$quartz"
git clone --quiet --depth 1 --branch v4.5.2 https://github.com/jackyzha0/quartz.git "$quartz"
# Verify the tag still points to the reviewed source before installing anything.
test "$(git -C "$quartz" rev-parse HEAD)" = 4923affa7722dfc751f1074348e6dad214fe0c08
cp "$here/quartz.config.ts" "$here/quartz.layout.ts" "$quartz/"
cd "$quartz"
npm ci --no-audit --no-fund
npx quartz build --directory "$here/.content" --output "$here/public"
python3 "$here/scripts/check_output.py"
