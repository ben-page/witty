#!/usr/bin/env bash
set -euo pipefail
export HOME=$1 GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=Demo GIT_AUTHOR_EMAIL=demo@example.com
export GIT_COMMITTER_NAME=Demo GIT_COMMITTER_EMAIL=demo@example.com
cd "$HOME"
for project in storefront docs; do
  git init -q -b main "$project"
  git -C "$project" commit -q --allow-empty -m "Start $project"
done
git init -q -b main harbor
cd harbor
mkdir src
cat >README.md <<'MD'
# Harbor

A small HTTP service for session tokens.

## Run locally

    cargo run

## Check the service

    curl localhost:8080/health

See docs/api.md for the full API.
MD
echo 'fn main() {}' > src/main.rs
git add README.md src/main.rs
git commit -qm 'Start Harbor'
git worktree add -q -b feat/rate-limits ../harbor-rate-limits
git worktree add -q -b docs/api-guide ../harbor-api-guide

mkdir -p src/auth docs tests
printf '# Harbor API\n\nEvery request needs a token.\n' > docs/api.md
printf 'pub mod auth;\npub mod routes;\n' > src/lib.rs
printf 'pub mod session;\n' > src/auth/mod.rs
printf 'pub const HEALTH: &str = "/health";\n' > src/routes.rs
git add docs src
git commit -qm 'Document the public API'
cat >src/auth/session.rs <<'RS'
impl Sessions {
    pub async fn refresh(&self, id: SessionId)
        -> Result<Session> {
        let current = self.store.get(id).await?;
        if current.is_fresh() {
            return Ok(current);
        }
        self.rotate(current).await
    }
}
RS
git add src
git commit -qm 'Rotate expired sessions on refresh'
if [[ ${CAPTURE_DIR##*/} == merge ]]; then
  printf '[sessions]\nrefresh_limit = 3\ntimeout = 60\n' > sessions.toml
  git add sessions.toml
  git commit -qm 'Set session defaults'
fi
git tag v0.3.0
git switch -qc feat/service-status
echo 'pub const STATUS: &str = "/status";' >> src/routes.rs
git commit -qam 'Expose the status endpoint'
git switch -q main
echo 'pub mod metrics;' >> src/lib.rs
git commit -qam 'Register the metrics module'
git merge -q --no-ff feat/service-status -m 'Merge service status endpoints'
git worktree add -q -b fix/token-refresh ../harbor-token-refresh
cd ../harbor-token-refresh
mkdir -p tests
printf '#[test]\nfn two_at_once() {\n    check_concurrent_refresh();\n}\n' > tests/refresh.rs
git add tests
git commit -qm 'Reproduce simultaneous token refreshes'
sed -i '/let current/i\        let _guard = self.locks.acquire(id).await;' src/auth/session.rs

case ${CAPTURE_DIR##*/} in
  merge)
    sed -i 's/limit = 3/limit = 5/' sessions.toml
    git commit -qam 'Allow five refresh attempts'
    git -C ../harbor switch -qc feat/retry-policy
    sed -i 's/limit = 3/limit = 8/' ../harbor/sessions.toml
    git -C ../harbor commit -qam 'Allow eight retries on slow connections'
    git merge --no-edit feat/retry-policy || git rev-parse --verify MERGE_HEAD
    ;;
  history|rebase)
    git commit -qam 'Serialize refreshes for each session'
    echo 'pub const REFRESH: &str = "/refresh";' >> src/routes.rs
    git commit -qam 'Expose the refresh route'
    echo '## Refreshing a session' >> docs/api.md
    git commit -qam 'Document the new token endpoint'
    git -C ../harbor switch -qc feat/session-keys
    sed -i '/let current/i\        let key = self.keys.lookup(id).await?;' ../harbor/src/auth/session.rs
    git -C ../harbor commit -qam 'Look up the session key before refreshing'
    git -C ../harbor switch -q main
    ;;
esac

if [[ ${CAPTURE_DIR##*/} == images ]]; then
  magick -size 1200x540 xc:'#232732' -stroke '#3f485a' -strokewidth 2 \
    -draw 'line 70,100 1130,100 line 70,200 1130,200 line 70,300 1130,300 line 70,400 1130,400' \
    -stroke '#74c2ff' -strokewidth 7 -fill none \
    -draw 'polyline 70,380 150,310 230,341 310,280 390,240 470,300 550,172 630,199 710,120 790,243 870,216 950,286 1030,315 1130,326' \
    -stroke '#7cdbb4' -draw 'polyline 70,410 150,395 230,401 310,390 390,339 470,382 550,320 630,360 710,299 790,358 870,347 950,385 1030,390 1130,394' \
    -stroke none -fill '#d0d6df' -font 'JetBrains-Mono-Regular' -pointsize 28 \
    -draw 'text 70,65 "API latency (ms)" text 70,481 "09:00" text 568,481 "09:30" text 1040,481 "10:00"' \
    PNG24:"$HOME/harbor-token-refresh/latency.png"
fi
