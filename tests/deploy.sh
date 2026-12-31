#!/bin/bash
# Deploys to throwaway servers, all at the same time: containers with systemd. One
# is new, the others have Postgres and Caddy already, and from one of those a site
# moves to another.
# Usage: tests/deploy.sh [system] [part]    such as debian:12, ubuntu:24.04,
#        almalinux:10 or fedora:43, and new, used, backups, move or programs.
#        Without a system, it takes debian:13, ubuntu:26.04 and almalinux:9. GitHub
#        has all 13.
#        'almalinux:10 and SELinux' takes virtual machines, because a container has the
#        SELinux of its computer, or none. So do almalinux:9 and fedora. This needs /dev/kvm.
set -eu
cd "$(dirname "$0")/.."
if [ $# = 0 ]; then
  # Both families, which have other packages and another firewall, and old and new ones.
  all=() ok=0
  trap 'kill "${all[@]}" 2>/dev/null || true' EXIT
  for each in debian:13 ubuntu:26.04 almalinux:9; do tests/deploy.sh $each > >(sed -u "s|^|$each: |") 2>&1 & all+=($!); done
  for each in "${all[@]}"; do wait $each || ok=1; done
  exit $ok
fi
system=${1% and SELinux} machine= tmp=$(mktemp -d)
[ "$system" = "$1" ] || machine=yes
name=oplang-test-server-${system//[:.\/]/-}${machine:+-selinux}
trap 'docker rm -f $name-{new,used,backups,move,second,programs,third,made}{,-net,-test} >/dev/null 2>&1 || true; rm -rf "${tmp:?}"' EXIT
docker build -q --target dev -t oplang-dev . >/dev/null
# Docker refuses to give more processors than there are.
cpus=$(docker info -f '{{.NCPU}}'); [ $cpus -lt 4 ] || cpus=4
docker run --rm -v "$tmp":/k oplang-dev ssh-keygen -q -t ed25519 -N '' -f /k/key
# Waits until ssh is there.
up() { timeout 90 bash -c "until (: </dev/tcp/$1/22) 2>/dev/null; do sleep 0.1; done"; }
address() { docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' $1; }
# Starts virtual machine $1 from disk $2, and keeps what changes in $3.
start() {
  docker run -d --name $1 --device /dev/kvm --device /dev/net/tun --cap-add NET_ADMIN -m 3g -v "$tmp":/k $name:machine "${@:2}" >/dev/null
  up $(address $1) || { echo "FAIL a virtual machine did not start" >&2; docker logs --tail 5 $1 >&2; docker exec $1 tail -n 20 /started >&2; return 1; }
}
if [ -n "$machine" ]; then
  docker build -q --build-arg SYSTEM="$system" --target machine -f tests/server/Dockerfile -t $name:machine . >/dev/null
  # The same as in the containers: one server is new, and the others begin with what that one has.
  from=/system.qcow2 made=$name-made
  for stage in new used; do
    start $made $from /k/$stage.qcow2
    inside() { docker run --rm -i -v "$tmp":/k:ro oplang-dev ssh -i /k/key -o StrictHostKeyChecking=no -o LogLevel=ERROR root@$(address $made) "$@"; }
    tar -c -C tests/server setup.sh -C ../../deploy caddy.sources caddy.repo | inside "cloud-init status --wait >/dev/null; tar -xC /root && bash /root/setup.sh $stage && sync" || { echo "FAIL the $stage server could not be made" >&2; exit 1; }
    # Some are gone before ssh hears that it worked. Whether it did is what comes next.
    inside systemctl poweroff || true
    timeout 60 docker wait $made >/dev/null || { echo "FAIL the $stage server does not stop" >&2; exit 1; }
    docker rm -f $made >/dev/null
    from=/k/$stage.qcow2
  done
else for stage in new used; do docker build -q --build-arg SYSTEM="$system" --target $stage -f tests/server/Dockerfile -t $name:$stage . >/dev/null; done; fi
# Starts server $1 from what is in stage $2, and prints its address.
server() {
  local at=$name-$1 address
  docker rm -f $at{,-net,-test} >/dev/null 2>&1 || true
  if [ -n "$machine" ]; then start $at /k/$2.qcow2 && address $at; return; fi
  # This one only has the address, which has to stay when the server starts again.
  docker run -d --name $at-net oplang-dev sleep infinity >/dev/null
  docker run -d --name $at --network container:$at-net --restart always --cpus 2 -m 1g --cgroupns private --tmpfs /run --tmpfs /run/lock --tmpfs /tmp \
    --cap-add SYS_ADMIN --cap-add NET_ADMIN --security-opt apparmor=unconfined --security-opt seccomp=unconfined $name:$2 >/dev/null
  address=$(address $at-net)
  docker exec -i $at sh -c 'mkdir -p -m 700 /root/.ssh && cat >/root/.ssh/authorized_keys' <"$tmp/key.pub"
  # A server needs a moment before its ssh is there, and the test begins with it.
  up $address || { echo "FAIL the $1 server did not start" >&2; return 1; }
  echo $address
}
part() {
  local address second=
  case $1 in move) address=$(server move used); second=$(server second used) ;; programs) address=$(server programs used); second=$(server third used) ;;
    new) address=$(server new new) ;; *) address=$(server $1 used) ;; esac
  docker run --rm --name $name-$1-test --init --network host --cpus $cpus -m 4g --tmpfs /small:size=16k -v "$PWD":/w:ro -v oplang-target:/t -v "$tmp":/k:ro -w /w \
    -e SERVER="$address" -e SECOND="$second" -e SELINUX=$machine -e CARGO_TARGET_DIR=/t/deploy oplang-dev python3 tests/deploy.py $1
}
all=() ok=0
for each in ${2:-new used backups move programs}; do part $each & all+=($!); done
for each in "${all[@]}"; do wait $each || ok=1; done
exit $ok
