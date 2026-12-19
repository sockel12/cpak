#!/bin/sh
# Runs the static binaries of one target on the machine itself: the self-test,
# the test executables, and a new project with the machine's compiler.
#
#   smoke.sh <directory of the target under target/dist>
set -eu

binaries=$(cd "$1" && pwd)
"$binaries/fracht" self-test
for test in "$binaries"/tests/*; do
    FRACHT_TEST_BIN_DIR="$binaries" "$test"
done

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export FRACHT_HOME="$work/home"
cd "$work"
"$binaries/fracht" new first
cd first
"$binaries/fracht" test
"$binaries/fracht" run
