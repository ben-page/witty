#!/usr/bin/env bash
set -euo pipefail
export HOME=$1 GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=Demo GIT_AUTHOR_EMAIL=demo@example.com
export GIT_COMMITTER_NAME=Demo GIT_COMMITTER_EMAIL=demo@example.com
cd "$HOME"
git init -q -b main harbor
cd harbor
mkdir src
echo '# Harbor' > README.md
echo 'fn main() {}' > src/main.rs
git add README.md src/main.rs
git commit -qm 'Start Harbor'
git worktree add -q -b fix/token-refresh ../harbor-token-refresh
git worktree add -q -b feat/rate-limits ../harbor-rate-limits
git worktree add -q -b docs/api-guide ../harbor-api-guide
