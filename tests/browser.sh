#!/bin/bash
# Opens pages that change by themselves in real browsers: Chrome and Firefox, on this computer.
# Usage: tests/browser.sh [the parts to try, like `sort sort` or `Firefox sort`]
set -eu
cd "$(dirname "$0")/.."
chrome=
for name in google-chrome google-chrome-stable chromium chromium-browser; do [ -n "$chrome" ] || chrome=$(command -v $name) || true; done
if [ -z "$chrome" ] || ! node -e 'process.exit(parseInt(process.versions.node) >= 22 ? 0 : 1)' 2>/dev/null; then
  echo "This needs Chrome and Node 22 or newer, so nothing tries the script for browsers now."
  # On GitHub both are there. If they ever are not, that has to be noticed.
  [ -z "${CI:-}" ]; exit
fi
tmp=$(mktemp -d)
gone() { docker rm -fv oplang-browser-app oplang-browser-db >/dev/null 2>&1 || true; }
# What the compiler makes in that folder belongs to root.
trap 'docker exec oplang-browser-app chown -R $(id -u) /edit 2>/dev/null; gone; rm -rf "${tmp:?}"' EXIT
gone
mkdir "$tmp/edit" "$tmp/firefox"
printf 'route GET "/" access public { return page("Edit", <p>Version one</p>) }\n' >"$tmp/edit/a.opl"
docker run -d --name oplang-browser-db --network host -m 1g -e POSTGRES_PASSWORD=test "$(sed -n 's/^postgres=//p' tool/run.sh)" -p 19443 -c listen_addresses=127.0.0.1 >/dev/null
# Two servers with the same database, and a program that someone is still writing.
docker run -d --name oplang-browser-app --init --network host -m 4g -v "$PWD":/w:ro -v "$tmp/edit":/edit -v oplang-target:/t oplang-dev bash -c '
  set -e
  cp -r /w/tests/browser /tmp/app
  export DATABASE_URL=postgres://postgres:test@127.0.0.1:19443/postgres?sslmode=disable
  CARGO_TARGET_DIR=/t/browser-edit PORT=19446 oplang run /edit 2>&1 | tee /edit/said &
  CARGO_TARGET_DIR=/t/browser oplang build /tmp/app -o /tmp/server
  /tmp/server migrate
  PORT=19444 /tmp/server serve & PORT=19445 /tmp/server serve & echo $! >/tmp/second; wait' >/dev/null
for port in 19444 19445 19446; do
  timeout 300 bash -c "until curl -sf -o /dev/null http://127.0.0.1:$port/; do [ -n \"\$(docker ps -q -f name=^oplang-browser-app\$)\" ] || exit 1; sleep 0.1; done" ||
    { echo "FAIL the programs for the browser do not start"; docker logs oplang-browser-app 2>&1 | tail -n 20; exit 1; }
done
firefox=
if command -v firefox >/dev/null; then firefox=firefox; else
  echo "This computer has no Firefox, so only Chrome tries the script for browsers now."
  [ -z "${CI:-}" ]
fi
timeout 480 node tests/browser.mjs "$chrome" "$tmp" "$firefox" "$@"
