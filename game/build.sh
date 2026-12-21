#!/bin/sh
# Export the demo's art (a pixelforge workspace) into ./assets for the game.
set -e
cd "$(dirname "$0")"
cargo run -q --release -p pixelforge-cli -- --dir art export -o assets
