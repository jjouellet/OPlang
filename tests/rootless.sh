#!/bin/bash
# Tries ./oplang and ./demo with a Docker that runs without root. There, only root in a container
# is whoever started it, and "host" is a network of its own. Usage: tests/rootless.sh
set -eu
cd "$(dirname "$0")/.."
./oplang help >/dev/null # makes the image, if it is not there
name=${1:-oplang-test-rootless}
gone() { docker rm -fv $name >/dev/null 2>&1 || true; }
trap gone EXIT; gone
# It gets more rights than other containers, or it could not have a Docker of its own.
docker run -d --name $name --privileged -v "$PWD":/project:ro docker:29-dind-rootless >/dev/null
docker exec -u root $name apk add -q bash curl git
inside() { docker exec -i -e DOCKER_HOST=unix:///run/user/1000/docker.sock -e HOME=/home/rootless $name "$@"; }
end=$((SECONDS + 60))
until inside docker info >/dev/null 2>&1; do
  [ $SECONDS -lt $end ] || { echo "FAIL a Docker without root does not start"; docker logs --tail 20 $name; exit 1; }
  sleep 0.5
done
docker image inspect postgres:17-alpine >/dev/null 2>&1 || docker pull -q postgres:17-alpine >/dev/null
docker save oplang postgres:17-alpine | inside docker load -q >/dev/null
[[ $(inside docker info -f '{{.SecurityOptions}}') = *name=rootless* ]] || { echo "FAIL this Docker has root"; exit 1; }
inside /project/tests/apart.sh
echo "./oplang and ./demo work with a Docker without root"
