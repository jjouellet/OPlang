#!/bin/bash
# Records which parts of the runtime are busy, into compiler/app.profdata.
# Every release build uses that file to run faster (PGO). Made from two example
# apps with invented data, as they are and with bench/more.opl added. Never from
# the benchmark, so that stays fair.
# Usage: bench/record.sh          remakes it, in a few minutes
#        bench/record.sh check    says whether it is out of date
set -eu
cd "$(dirname "$0")/.."
sources=$(cat runtime/Cargo.toml runtime/src/* compiler/app.lock Dockerfile | sha256sum | cut -c1-32)
if [ "${1:-}" = check ]; then
  [ "$(sed -n 2p compiler/app.profdata.txt)" = "$sources" ] ||
    echo "Reminder: the speed recording is out of date. Everything works, but run bench/record.sh before a release."
  exit 0
fi
docker build -q --target dev -t oplang-dev . >/dev/null
out=$(mktemp -d)
trap 'docker rm -fv oplang-record-db >/dev/null 2>&1; rm -rf "$out"' EXIT
docker rm -fv oplang-record-db >/dev/null 2>&1 || true
docker run -d --name oplang-record-db --network host --cpus 4 -m 1g -e POSTGRES_PASSWORD=record \
  "$(sed -n 's/^postgres=//p' tool/run.sh)" -p 19440 -c listen_addresses=127.0.0.1 >/dev/null
docker run --rm --init --network host --cpus 8 -m 8g -v "$PWD":/w:ro -v oplang-target:/t -w /w oplang-dev bash bench/record-inside.sh >"$out/new"
[ "$(stat -c %s "$out/new")" -gt 100000 ] || { echo "The recording is too small, keeping the old one."; exit 1; }
cp "$out/new" compiler/app.profdata
kind=$(docker run --rm oplang-dev rustc -vV)
printf '%s\n' "$(sed -n 's/^release: //p' <<<"$kind")" "$sources" "$(sed -n 's/^host: //p' <<<"$kind")" >compiler/app.profdata.txt
echo "Recorded $(stat -c %s compiler/app.profdata) bytes. Now run ./test and bench/run.sh."
