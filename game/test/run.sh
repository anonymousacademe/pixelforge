#!/bin/sh
# Export the demo art, run the scripted LÖVE test, keep the screenshots in $1 (default: a temp dir).
# Needs `love` 11.5 and a display (use xvfb-run without one).
set -e
cd "$(dirname "$0")/.."
./build.sh
out="${1:-$(mktemp -d -t pf-rpg-XXXX)}"
mkdir -p "$out"
timeout 60 love . --test --out="$out"
echo "screenshots: $out"
