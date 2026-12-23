#!/bin/bash
# Builds both test apps, runs them against a throwaway Postgres, attacks them.
# Runs inside the toolchain container; see ./oplang.
set -eu
cd "$(dirname "$0")/.."
export PGHOST=127.0.0.1 PGPORT=${PGPORT:-55438} PGUSER=postgres PGPASSWORD=test
trap 'kill $(jobs -p) 2>/dev/null' EXIT
until psql -qc 'select 1' >/dev/null 2>&1; do sleep 0.3; done
base=${CARGO_TARGET_DIR:-$PWD/.target}
prepare() { # app, name: separate build folders, so both can build at once
  export CARGO_TARGET_DIR=$base-$2
  rm -rf /tmp/src-$2 && cp -r $1 /tmp/src-$2
  oplang test /tmp/src-$2 && oplang build /tmp/src-$2 -o /tmp/$2
}
prepare examples/notes t19201 & a=$!
prepare tests/features t19202 & b=$!
prepare examples/tracker t19203 & c=$!
wait $a; wait $b; wait $c
for port in 19201 19202 19203; do
  db=t$port
  psql -qc "drop database if exists $db" -c "create database $db" 2>/dev/null
  export DATABASE_URL=postgres://postgres:test@127.0.0.1:$PGPORT/$db
  /tmp/$db serve 2>/dev/null && { echo "FAIL served an empty database"; exit 1; }
  /tmp/$db migrate && /tmp/$db migrate >/dev/null
  PORT=$port OP_THREADS=2 /tmp/$db serve 2>/tmp/$db.log &
done
export PGDATABASE=t19201
sleep 1
python3 tests/live.py 19201 19202 19203 || { cat /tmp/t*.log | tail -20; exit 1; }
