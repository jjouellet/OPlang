#!/bin/bash
# Speed test. Servers share processors 0 and 1, Postgres and wrk get others.
# On most laptops those two are threads of one core (see `lscpu -e`).
# Usage: bench/run.sh            compares everything
#        bench/run.sh name ...   only: oplang oplang-plain hand axum axum-tuned node
set -eu
cd "$(dirname "$0")/.."
ROUNDS=${ROUNDS:-5} SECS=${SECS:-2} CONNS=${CONNS:-64}
export DATABASE_URL=postgres://postgres:bench@127.0.0.1:19439/postgres
[ $# -gt 0 ] || set -- oplang oplang-plain hand axum axum-tuned node
declare -A bin=([oplang]=/t/bench-oplang/release/app [oplang-plain]=/t/bench-plain/release/app [hand]=/t/hand/release/hand [axum]=/t/axum/release/typical [axum-tuned]=/t/axum/release/tuned)
docker build -q --target dev -t oplang-dev . >/dev/null
docker run --rm --cpus 8 -m 6g -v "$PWD":/w:ro -v oplang-target:/t oplang-dev bash -c '
  cp -r /w/bench/oplang /tmp/app; cp -r /w/bench/oplang /tmp/plain
  CARGO_TARGET_DIR=/t/bench-oplang oplang build /tmp/app >/dev/null & a=$!
  # oplang-plain: without the recording from bench/record.sh
  OP_RECORDING=off CARGO_TARGET_DIR=/t/bench-plain oplang build /tmp/plain >/dev/null & d=$!
  (cd /w/bench/hand && CARGO_TARGET_DIR=/t/hand cargo build --release --quiet --locked) & b=$!
  (cd /w/bench/axum && CARGO_TARGET_DIR=/t/axum cargo build --release --quiet --locked) & c=$!
  wait $a && wait $b && wait $c && wait $d'
[ -d bench/node/node_modules ] || docker run --rm -u "$(id -u)" -e HOME=/tmp -v "$PWD/bench/node":/w -w /w node:22-slim npm ci --silent
stop() { docker rm -fv opbench-pg opbench-dev opbench-node >/dev/null 2>&1 || true; }
trap stop EXIT; stop
docker run -d --name opbench-pg --network host --cpuset-cpus 4-7,12-15 -m 2g -e POSTGRES_PASSWORD=bench \
  postgres:17-alpine -p 19439 -c listen_addresses=127.0.0.1 -c shared_buffers=256MB >/dev/null
docker run -d --name opbench-dev --network host -m 3g -v oplang-target:/t:ro -v "$PWD":/w:ro -e DATABASE_URL oplang-dev sleep 900 >/dev/null
in_dev() { docker exec "$@"; }
timeout 60 bash -c "until docker exec opbench-pg psql -h 127.0.0.1 -p 19439 -U postgres -qc 'select 1' >/dev/null 2>&1; do sleep 0.3; done" || { echo "The database did not start."; exit 1; }
docker exec opbench-pg psql -p 19439 -U postgres -qc "
  create table note (id bigint generated always as identity primary key, title text not null, body text not null);
  insert into note (title, body) select 'Note ' || i || ' & more', repeat('Some text with <b>markup</b> in it. ', 6) from generate_series(1, 10000) i;
  analyze note;"
# Adds the checks the OPlang program declares. The others do not look at them.
docker exec opbench-dev "${bin[oplang]}" migrate >/dev/null
names=(); port=19100
for n in "$@"; do
  port=$((port + 1)); names+=("$n:$port")
  if [ "$n" = node ]; then
    docker run -d --name opbench-node --network host --cpuset-cpus 0,1 -m 1g -e DATABASE_URL -e PORT=$port -e WORKERS=2 \
      -v "$PWD/bench/node":/w:ro -w /w node:22-slim node server.js >/dev/null
  else
    in_dev -d -e PORT=$port opbench-dev taskset -c 0,1 "${bin[$n]}"
  fi
done
sleep 2
urls=(/hello/World /notes/5000 /list)
for nm in "${names[@]}"; do for u in "${urls[@]}"; do
  in_dev opbench-dev curl -sf "http://127.0.0.1:${nm#*:}$u" -o /dev/null || { echo "$nm $u is not answering"; exit 1; }
done; done
# In random order, because the first one can have an advantage.
for r in $(seq "$ROUNDS"); do for u in "${urls[@]}"; do for nm in $(shuf -e "${names[@]}"); do
  in_dev opbench-dev taskset -c 2,3 wrk -t2 -c"$CONNS" -d"${SECS}s" --latency "http://127.0.0.1:${nm#*:}$u" |
    awk -v n="${nm%%:*}" -v u="$u" '/99%/{p=$2} /Requests\/sec/{q=$2} /Non-2xx|Socket errors/{e=" ERRORS"} END{print n, u, q, p e}'
done; done; done | tee /dev/stderr 2>/dev/null | python3 -c "
import sys, statistics as s
d = {}
for l in sys.stdin:
    n, u, q, p, *e = l.split(); d.setdefault((u, n), []).append((float(q), p, e))
print(f\"{'page':14}{'server':12}{'req/s (median)':>15}{'range':>18}{'p99':>10}\")
for (u, n), v in d.items():
    q = [x[0] for x in v]; m = sorted(v)[len(v)//2]
    print(f'{u:14}{n:12}{s.median(q):15,.0f}{min(q):9,.0f}-{max(q):,.0f}{m[1]:>10}', *sum((x[2] for x in v), []))"
