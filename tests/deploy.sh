#!/bin/bash
# Deploys to two throwaway servers at the same time: containers with systemd. One
# is new, and the other has Postgres and Caddy already.
# Usage: tests/deploy.sh [system]        such as debian:12 or ubuntu:24.04
set -eu
cd "$(dirname "$0")/.."
system=${1:-debian:13} tmp=$(mktemp -d)
name=oplang-test-server-${system//[:.]/-}
trap 'docker rm -f $name-{new,used}{,-net,-test} >/dev/null 2>&1 || true; rm -rf "${tmp:?}"' EXIT
docker build -q --target dev -t oplang-dev . >/dev/null
docker run --rm -v "$tmp":/k oplang-dev ssh-keygen -q -t ed25519 -N '' -f /k/key
half() {
  local at=$name-$1 address
  docker build -q --build-arg SYSTEM="$system" --target $1 -f tests/server/Dockerfile -t $name:$1 . >/dev/null
  docker rm -f $at{,-net,-test} >/dev/null 2>&1 || true
  # This one only has the address, which has to stay when the server starts again.
  docker run -d --name $at-net oplang-dev sleep infinity >/dev/null
  docker run -d --name $at --network container:$at-net --restart always --cpus 2 -m 1g --cgroupns private --tmpfs /run --tmpfs /run/lock --tmpfs /tmp \
    --cap-add SYS_ADMIN --cap-add NET_ADMIN --security-opt apparmor=unconfined --security-opt seccomp=unconfined $name:$1 >/dev/null
  address=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' $at-net)
  docker exec -i $at sh -c 'mkdir -p -m 700 /root/.ssh && cat >/root/.ssh/authorized_keys' <"$tmp/key.pub"
  # A server needs a moment before its ssh is there, and the test begins with it.
  timeout 60 bash -c "until (: </dev/tcp/$address/22) 2>/dev/null; do sleep 0.1; done" || { echo "FAIL the $1 server did not start"; return 1; }
  docker run --rm --name $at-test --init --network host --cpus 4 -m 4g -v "$PWD":/w:ro -v oplang-target:/t -v "$tmp":/k:ro -w /w -e SERVER="$address" -e CARGO_TARGET_DIR=/t/deploy oplang-dev python3 tests/deploy.py $1
}
half new & new=$!
half used & used=$!
ok=0; wait $new || ok=1; wait $used || ok=1
exit $ok
