#!/bin/sh
# Run Rust tests, or select a unit test with ./run-tests.sh unit <filter>.
set -eu
cd "$(dirname "$0")"
if [ "${1-}" = unit ]; then
    shift
    exec cargo test --bins "$@"
fi
exec cargo test "$@"
