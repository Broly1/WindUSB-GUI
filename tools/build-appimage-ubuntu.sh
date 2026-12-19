#!/bin/bash
# Builds the release AppImage inside a clean Ubuntu 24.04 container.
#
# build.sh copies the GTK/libadwaita libraries from the build system into the
# AppImage, so the build system decides how old a distribution it runs on:
# Ubuntu 24.04 (see README). This script builds the committed code (git HEAD,
# not uncommitted changes) in a throwaway ubuntu:24.04 container and copies
# only WindUSB-x86_64.AppImage and its .zsync back into the repository root.
#
# Needs Docker (or Podman: DOCKER=podman). Downloads packages, Rust and the
# tools build.sh fetches, so it needs the network. Takes 10-20 minutes.
#
# usage: tools/build-appimage-ubuntu.sh
set -euo pipefail
DOCKER="${DOCKER:-docker}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
NAME="windusb-appimage-build-$$"
cd "$ROOT"

echo "Building $(git rev-parse --short HEAD) ($(git log -1 --format=%s)) on Ubuntu 24.04"
[ -n "$(git status --porcelain)" ] && echo "note: uncommitted changes are NOT included"

cleanup() { "$DOCKER" rm -f "$NAME" >/dev/null 2>&1 || true; }
trap cleanup EXIT

# Container that waits; the code is streamed in with git archive.
"$DOCKER" run -d --name "$NAME" ubuntu:24.04 sleep infinity >/dev/null
git archive --format=tar HEAD | "$DOCKER" exec -i "$NAME" bash -c 'mkdir -p /src && tar -x -C /src'

"$DOCKER" exec -i "$NAME" bash -s <<'EOF'
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
echo "== packages"
apt-get update -qq
# README's list, plus what a minimal image lacks (certificates, xz for tar -J, git).
apt-get install -y -qq --no-install-recommends \
    build-essential curl wget file libssl-dev pkg-config libpopt-dev uuid-dev \
    libblkid-dev libglib2.0-dev libpango1.0-dev libgtk-4-dev libadwaita-1-dev \
    ca-certificates xz-utils git >/dev/null
echo "== rust"
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal >/dev/null
. "$HOME/.cargo/env"
rustc --version
echo "== build.sh (clean start)"
cd /src
# appimagetool is itself an AppImage: no FUSE in a container, so let it extract itself.
export APPIMAGE_EXTRACT_AND_RUN=1 TERM=xterm
echo y | ./build.sh
ls -l WindUSB-x86_64.AppImage*
EOF

# Copy, then rename over the old file: a copy that's still running keeps
# working (it holds the unlinked old file) instead of failing "Text file busy".
for f in WindUSB-x86_64.AppImage WindUSB-x86_64.AppImage.zsync; do
    if "$DOCKER" cp "$NAME:/src/$f" "$ROOT/.$f.new" 2>/dev/null; then
        mv -f "$ROOT/.$f.new" "$ROOT/$f"
    else
        echo "note: $f was not produced"
    fi
done
echo "Done: $ROOT/WindUSB-x86_64.AppImage (built on Ubuntu 24.04)"
