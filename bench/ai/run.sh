#!/bin/bash
# The test that SPEC.md describes: AI writes the same site in OPlang and in
# TypeScript, and checks that it has not seen try it. README.md says how it goes.
# Usage: run.sh new FOLDER NAME op|ts PORT        makes FOLDER/NAME for one AI, and its task, FOLDER/NAME.txt
#        run.sh check FOLDER NAME ...             starts these programs and checks them, two at a time
#        run.sh plant FOLDER op|ts [NUMBER ...]   puts one mistake at a time into base/, and says which checks notice
#        run.sh clean                             removes the containers, the network and the volume of this test
set -eu
here=$(cd "$(dirname "$0")" && pwd)
kit() { cp "$here"/kit/{TASK.md,browser.py,settings.sh,in,start,stop,log,sql} "$1/"; }

new() { # folder, name, language, port
  case $here/ in "$(realpath -m "$1")"/*) echo "Take a folder that does not have the hidden checks in it."; exit 1 ;; esac
  docker network inspect oplang-ai >/dev/null 2>&1 || docker network create oplang-ai >/dev/null
  if ! docker inspect oplang-ai-db >/dev/null 2>&1; then
    docker run -d --name oplang-ai-db --network oplang-ai --cpus 4 -m 2g -e POSTGRES_PASSWORD="$(openssl rand -hex 16)" \
      "$(sed -n 's/^postgres=//p' "$here/../../tool/run.sh")" -c shared_buffers=256MB -c max_connections=400 >/dev/null
    # Over the network, because the first start is only for itself.
    timeout 60 bash -c 'until docker exec oplang-ai-db pg_isready -qh 127.0.0.1; do sleep 0.3; done'
  fi
  mkdir -p "$1/$2/app" "$1/.npm"; kit "$1/$2"
  printf 'lang=%s port=%s\n' "$3" "$4" >"$1/$2/which.sh"
  [ "$3" != op ] || cp "$here/../../GUIDE.md" "$1/$2/"
  docker exec oplang-ai-db psql -U postgres -qc "create role $2 login password '$2'" -c "create database $2 owner $2"
  python3 -I - "$here" "$(realpath "$1/$2")" "$3" <<'END' >"$1/$2.txt"
import sys
here, folder, lang = sys.argv[1:]
task, language = (open(f"{here}/{n}", encoding="utf-8").read() for n in ("prompt.txt", f"prompt-{lang}.txt"))
print(task.replace("@LANGUAGE@", language.strip()).replace("@DIR@", folder), end="")
END
}

check() { # folder, name
  kit "$1/$2" # As it was, in case the AI changed something in it.
  if ! "$1/$2/start" >"$1/$2/start.txt" 2>&1; then echo "== $2 does not start"; tail -5 "$1/$2/start.txt"; return; fi
  # One that is cut off writes no results, and those of an earlier run would stand for it.
  rm -f "$1/$2/result.json"
  timeout 900 python3 -I "$here/hidden.py" "$1/$2" >"$1/$2/checks.txt" 2>&1 || echo "THE CHECKS DID NOT GET TO AN END (status $?)" >>"$1/$2/checks.txt"
  { echo "== $2"; cat "$1/$2/checks.txt"; } # At once, because another one is being checked too.
}

case ${1:-} in
  new) [ $# = 5 ] || { echo "Usage: run.sh new FOLDER NAME op|ts PORT"; exit 1; }; new "${@:2}"; echo "Its task is in $2/$3.txt" ;;
  check) folder=$2; shift 2; export here folder; export -f kit check; printf '%s\n' "$@" | xargs -P 2 -I{} bash -c 'check "$folder" {}' ;;
  plant) python3 -I "$here/plant.py" "${@:2}" ;;
  clean)
    docker ps -aq --filter name=^oplang-ai- | xargs -r docker rm -fv >/dev/null
    docker network rm oplang-ai >/dev/null; docker volume rm oplang-ai-build >/dev/null ;;
  *) sed -n '2,8s/^# \?//p' "$0"; exit 1 ;;
esac
