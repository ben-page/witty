#!/usr/bin/env bash
set -euo pipefail

# PTYs can start out of order. Register all four before assigning scenes
# by terminal creation order (IDs increase but can have gaps).
cd "${CAPTURE_DIR:?}"
exec 9>lock
flock 9
count=0
if [[ -f count ]]; then read -r count <count; fi
echo "$((count+1))" >count
echo "${WITTY_TERMINAL_ID:?}" >>ids
if ((count == 3)); then sort -n ids >order.tmp; mv order.tmp order; fi
exec 9>&-
st() {
  printf '\e]7501;state=%s:app=claude-code:title=%s' "$1" "$(printf %s "$2" | base64)"
  if [[ -n ${3:-} ]]; then printf ':msg=%s' "$(printf %s "$3" | base64)"; fi
  printf '\a'
}

if ((count >= 4)); then
  case ${CAPTURE_DIR##*/} in
    wrap|scroll)
      cd ~/harbor
      titles=("Run integration tests" "Tail logs")
      st working "${titles[count-4]}"
      exec sleep 100000 ;;
    overview|manager|workspaces)
      case $count in
        4) cd ~/storefront; st working "Build checkout form"; echo "Adding a shipping address to checkout…" ;;
        5) cd ~/storefront; st working "Preview server"; echo "Listening on localhost:3000" ;;
        6) cd ~/docs; st done "Write install guide"; echo "The install guide is ready." ;;
        7) cd ~/docs; st working "Check links"; printf '\n \e[36m~/docs\e[0m $ npm run check-links\n\n  Scanning 84 pages…\n' ;;
      esac
      exec sleep 100000 ;;
  esac
  cd ~/harbor
  printf '\n \e[36m~/harbor\e[0m $ cargo run\n\n   \e[32mFinished\e[0m dev profile in 0.42s\n    \e[32mRunning\e[0m target/debug/harbor\n\n'
  printf ' Listening on localhost:8080\n\n'
  for endpoint in health sessions refresh; do
    printf ' \e[32m200 OK\e[0m   /api/%s\n' "$endpoint"
  done
  exec sleep 100000
fi
for _ in {1..300}; do
  [[ -e order ]] && break
  sleep .02
done
scene=$(grep -nx "$WITTY_TERMINAL_ID" order | cut -d: -f1)

b=$'\e[1m'; d=$'\e[2m'; r=$'\e[0m'
g=$'\e[32m'; R=$'\e[31m'; c=$'\e[36m'; y=$'\e[33m'
if [[ $scene == 4 && ${CAPTURE_DIR##*/} == images ]]; then
  cd ~/harbor-token-refresh
  printf '\n %s~/harbor-token-refresh%s $ ./bench --plot\n\n' "$c" "$r"
  printf ' %s●%s Before     %s●%s After     GET /api/refresh\n\n' "$c" "$r" "$g" "$r"
  sleep 1
  printf '\e]1337;File=inline=1:%s\a\n' "$(base64 -w0 latency.png)"
  printf '\n %s✓%s Plot saved to ./latency.png\n' "$g" "$r"
else
case "$scene" in
1) cd ~/harbor-api-guide; st done "Write the API guide"; cat <<T

 ${b}> Document the public API.
   Give each endpoint a test.${r}

 ${g}●${r} ${b}Read${r} src/routes.rs
   ${d}9 endpoints${r}

 ${g}●${r} ${b}Write${r} docs/api.md
   ${d}184 lines${r}

 ${g}●${r} ${b}Run${r} cargo test --doc
   ${g}9 passed; 0 failed${r}

 ${g}●${r} The guide is in docs/api.md.
   All nine examples run as
   tests and pass.

T
;;
2) cd ~/harbor-rate-limits; st blocked "Add rate limits" "Allow the migration to run?"; cat <<T

 ${b}> Add per-key rate limits to the public API.
   100 requests a minute by default.${r}

 ${g}●${r} ${b}Write${r} migrations/0014_rate_limits.sql
   ${d}18 lines${r}

 ${b}Run this command?${r}
   sqlx migrate run


   ${c}❯ 1. Yes${r}
     2. Yes, and don't ask again
     3. No

T
;;
3) cd ~/harbor; printf '\e]2;harbor: dev server\a'; st working "Dev server"; printf "${g}~/harbor${r} \$ cargo run\n   ${g}Compiling${r} harbor v0.3.0\n    ${g}Finished${r} in 4.21s\n     ${g}Running${r} target/debug/harbor\nListening on http://localhost:8080\n" ;;
4) cd ~/harbor-token-refresh; st working "Fix token refresh race"; cat <<T
 ${b}> Two requests that refresh at once both
   get logged out. Find out why and fix it.${r}

 ${g}●${r} I'll look at how the session store handles a refresh.
 ${g}●${r} ${b}Read${r} src/auth/session.rs
   ${d}212 lines${r}
 ${g}●${r} ${b}Run${r} cargo test auth::refresh
   ${R}test auth::refresh::two_at_once ... FAILED${r}
   ${d}left: Err(TokenReused), right: Ok(Session)${r}
 ${g}●${r} Both requests read the old token before
   either writes the new one, so the second looks like
   a replay. I'll hold a per-session lock across the
   refresh.

 ${g}●${r} ${b}Edit${r} src/auth/session.rs
   ${d}84${r}   pub async fn refresh(&self, id: SessionId)
        -> Result<Session> {
   ${R}85 -     let current = self.store.get(id).await?;${r}
   ${g}85 +     let _guard = self.locks.acquire(id).await;${r}
   ${g}86 +     let current = self.store.get(id).await?;${r}
   ${d}87${r}       if current.is_fresh() {
   ${d}88${r}           return Ok(current);

 ${g}●${r} ${b}Run${r} cargo test auth::refresh
   ${g}test auth::refresh::two_at_once ... ok${r}
   ${g}test auth::refresh::expired_is_rejected ... ok${r}
 ${y}*${r} Running the full test suite…
T
;;
esac
fi
touch "$CAPTURE_DIR/ready-$scene"
exec sleep 100000
