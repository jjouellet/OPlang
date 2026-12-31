#!/bin/bash
# Which small mistakes in the compiler and the runtime no test notices. See mistakes.py.
# Usage: tests/mistakes.sh compiler | runtime | server [how many] [seed]
set -eu
cd "$(dirname "$0")/.."
case ${1:-} in compiler | runtime | server) ;; *) sed -n 's/^# Usage: /Usage: /p' "$0" >&2; exit 2 ;; esac
docker build -q --target dev -t oplang-dev . >/dev/null
there=$(docker info -f '{{.NCPU}}')
gone() { docker rm -fv oplang-mistakes-db >/dev/null 2>&1 || true; }
if [ "$1" = server ]; then
  gone
  trap gone EXIT
  # Nothing in there has to last, so it does not wait for the disk.
  docker run -d --name oplang-mistakes-db --network host --cpus $((there < 3 ? there : 3)) -m 2g -e POSTGRES_PASSWORD=test \
    "$(sed -n 's/^postgres=//p' tool/run.sh)" -p 19448 -c listen_addresses=127.0.0.1 -c max_connections=600 -c fsync=off >/dev/null
  timeout 60 bash -c 'until docker exec oplang-mistakes-db psql -h 127.0.0.1 -p 19448 -U postgres -c "select 1" >/dev/null 2>&1; do sleep 0.3; done'
fi
docker run --rm --init --network host --cpus $((there < 8 ? there : 8)) -m 8g -v "$PWD":/w:ro -v oplang-target:/t -w /w \
  -e PGHOST=127.0.0.1 -e PGPORT=19448 -e PGUSER=postgres -e PGPASSWORD=test -e KEEP oplang-dev python3 tests/mistakes.py "$@"
