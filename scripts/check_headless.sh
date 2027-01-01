#!/usr/bin/env bash
# Check the CLI and stdio MCP graph independently of the desktop workspace build.
set -euo pipefail
cargo tree --locked -p lumo --prefix none --format '{p}' |
  awk '/^(lumo-gui|iced|wgpu|winit|rfd|muda|dark-light|wayland|x11|x11rb)([-_ ]|$)/ {
    print "Desktop dependency in the headless graph: " $0
    failed = 1
  }
  END { exit failed }'
