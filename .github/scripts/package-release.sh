#!/bin/sh
# Packs the programs of one target, with the files that have to go along,
# into release/cpak-<version>-<target>.tar.gz.
set -eu

version=$1
target=$2
binaries=$3

name="cpak-$version-$target"
mkdir -p "release/$name"
cp "$binaries/cpak" "$binaries/cpak-registry" "release/$name/"
cp LICENSE_MIT.txt LICENSE_APACHE.txt LICENSE_THIRD_PARTY.txt README.md "release/$name/"
# Keeps the tar of macOS from adding its `._` files.
COPYFILE_DISABLE=1 tar -C release -czf "release/$name.tar.gz" "$name"
rm -r "release/$name"
