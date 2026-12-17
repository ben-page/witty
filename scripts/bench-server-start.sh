#!/usr/bin/env bash
# Helper for hyperfine --prepare: starts a witty server in the benchmark's private environment
# (JROOT/BENCH_TAG are inherited from bench-slice.sh) and returns once it is listening.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/bench-common.sh"
witty_server_start
