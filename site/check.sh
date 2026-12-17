#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

required=$(<.node-version)
actual=$(node -p 'process.versions.node')
if [[ ${actual%%.*} != ${required%%.*} ]]; then
    echo "Expected Node ${required%%.*}.x (see site/.node-version), found $actual" >&2
    exit 1
fi

export ASTRO_TELEMETRY_DISABLED=1
npm ci
npm run build
npm test
