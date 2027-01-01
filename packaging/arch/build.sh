#!/bin/sh
# Builds dist/brainlink-*.pkg.tar.zst from this folder. Run it as a normal user.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
sed "s/^pkgver=.*/pkgver=$version/" "$root/packaging/arch/PKGBUILD" > "$work/PKGBUILD"
tar -czf "$work/brainlink-$version.tar.gz" --exclude=./target --exclude=./.git --exclude=./dist --exclude=./data \
  --transform "s,^\.,brainlink-$version," -C "$root" .
mkdir -p "$root/dist"
# Compiled dependencies are shared with the normal build.
cd "$work" && CARGO_TARGET_DIR="$root/target" PKGDEST="$root/dist" makepkg -f
ls -lh "$root/dist"
