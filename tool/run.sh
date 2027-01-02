#!/bin/bash
# What `oplang` does with Docker, git and ssh. Two scripts read this file: ./oplang, which builds
# its toolchain from this repository, and tool/alone.sh for an `oplang` that someone installed.
# They have set `here`, `me`, `toolchain`, `both`, `again`, `alone` and `sum`, and have `image`.
stop() { echo "error: $*" >&2; exit 1; }
# What nobody can see, and what puts others in another order: the bytes in UTF-8 of the characters that
# `unseen` in runtime/src/parse.rs has. tests/wrapper.py compares the two.
unseen=(
  $'\xc2[\x80-\x9f\xad]' $'\xcd\x8f' $'\xd8\x9c' $'\xe1\x85[\x9f\xa0]' $'\xe1\x9e[\xb4\xb5]' $'\xe1\xa0[\x8b-\x8f]'
  $'\xe2\x80[\x8b-\x8f\xa8-\xae]' $'\xe2\x81[\xa0-\xaf]' $'\xe2\xa0\x80' $'\xe3\x85\xa4'
  $'\xef\xb8[\x80-\x8f]' $'\xef\xbb\xbf' $'\xef\xbe\xa0' $'\xef\xbf[\xb0-\xbb]'
  $'\xf0\x9b\xb2[\xa0-\xa3]' $'\xf0\x9d\x85[\x99\xb3-\xba]' $'\xf3\xa0[\x80-\xbf][\x80-\xbf]'
)
# Text in UTF-8. Some terminals take a byte that is no part of a character for a command of its own.
utf8=$'^([\x01-\x7f]|[\xc2-\xdf][\x80-\xbf]|\xe0[\xa0-\xbf][\x80-\xbf]|[\xe1-\xef][\x80-\xbf][\x80-\xbf]|\xf0[\x90-\xbf][\x80-\xbf][\x80-\xbf]|[\xf1-\xf3][\x80-\xbf][\x80-\xbf][\x80-\xbf]|\xf4[\x80-\x8f][\x80-\xbf][\x80-\xbf])*$'
# Puts a ? for each of them in $line, which someone else wrote. People and their AI read it.
cover() {
  local LC_ALL=C each
  line=${line//[[:cntrl:]]/?}
  [[ $line = *[$'\x80'-$'\xff']* ]] || return 0
  [[ $line =~ $utf8 ]] || { line=${line//[$'\x80'-$'\xff']/?}; return 0; }
  for each in "${unseen[@]}"; do line=${line//$each/?}; done
}
new_folder() { mktemp -d "${TMPDIR:-/tmp}/oplang.XXXXXXXXXX"; }
# What Docker is like: the system that it runs on, and whether it does without root.
has_docker() {
  command -v docker >/dev/null || stop "\`$1\` needs Docker, and there is none on this computer: https://docs.docker.com/get-started/get-docker/${alone:+ (these do without: check, explain, changes, guide, practices, migrating and new)}"
  like=$(docker info -f '{{.OperatingSystem}} {{.SecurityOptions}}' 2>/dev/null) || stop "\`$1\` needs Docker, and that does not answer. Is it running? It says: $(docker info 2>&1 >/dev/null | tail -n 3)"
  # What the containers of an app that runs have on them, so that `stop` finds them. Others can
  # use this Docker too.
  ours_in_docker=oplang-run=$(id -u)-$(uname -n)
}
# Everything that goes for Docker. Not every command needs it, and not everyone has it. It takes
# the command, with what comes behind it.
with_docker() {
  has_docker "$1"
  image oplang "$toolchain"
  # Without root, whoever started Docker is root in there. Anyone else could not write here.
  who=$(id -u):$(id -g); case $like in *name=rootless*) who=0:0 ;; esac
  # Whether "host" is not the network of this computer. With Docker Desktop, that can be switched on.
  apart=
  case $like in
    'Docker Desktop'* | OrbStack*) ;;
    *name=rootless*) apart=yes ;;
    # There, Docker always runs in a machine of its own. That one only sees the folders of who uses it.
    *) [ "$(uname)" != Darwin ] || { apart=yes; export TMPDIR=$HOME/Library/Caches; } ;;
  esac
  more=(--init); [ -t 0 ] && [ -t 1 ] && more+=(-t)
  # Nothing in there needs what root can do. Only who is root here, or does without root, has files
  # of others to write to, and maybe a port like 80.
  more+=(--cap-drop ALL)
  case $who in 0:*) for each in CHOWN DAC_OVERRIDE FOWNER NET_BIND_SERVICE; do more+=(--cap-add $each); done ;; esac
  run=(docker run --rm -i "${more[@]}" -u "$who")
  # What builds nothing only reads the program: no settings, no network, and nothing to write to.
  case $1 in
    build | demo | deploy | move | notices | run | tables | test) ;;
    *)
      each=:ro; [ "$1" != check ] || [[ " $* " != *' --fix '* ]] || each=
      run+=(--network none -v "$PWD":/work$each)
      return
      ;;
  esac
  # The settings of the program itself.
  for name in $(compgen -e APP_); do run+=(-e "$name"); done
  # A program is built outside its folder, in a volume that belongs to this folder alone.
  # What came with a folder could be a ready-made build of something else.
  built=$(printf %s "$PWD" | "${sum[@]}" | cut -c1-16)
  run+=(--network "${OPLANG_NETWORK:-host}" -v "$PWD":/work -v "oplang-build-$built":/build -e OPLANG_BUILD="/build/$built"
    -e DATABASE_URL -e PORT -e HOST -e OP_THREADS -e OP_READERS -e OP_WRITERS -e OP_EXTRA_READERS -e OP_EXTRA_WRITERS -e OP_PROXIES -e OP_GUESTS -e OP_JOBS -e OP_JOBS_LATER -e OP_PROGRAMS -e OP_MEMORY_MB -e OP_KEEP_SECONDS -e OP_URL -e OP_MAIL -e OP_MAIL_FROM -e OP_CA)
}
# The folder that a command is about. As in the compiler, options can be anywhere.
folder() {
  shift; at=.
  for a; do case $a in -*) ;; *) at=$a ;; esac; done
  # A file of the program stands for its folder. A name that is not there stays, to be refused.
  [ -d "$at" ] || [ ! -e "$at" ] || at=$(dirname "$at")
}
# The folder that a container is about has one name, however someone writes it.
real_folder() { (cd "$1" 2>/dev/null && pwd -P) || echo "$1"; }
# The opposite of run and demo.
halt() {
  local a at real had others
  for a; do case $a in -*) set -- a b ;; esac; done
  [ $# -le 1 ] || stop "Usage: $me stop [folder]"
  folder stop "$@"; real=$(real_folder "$at")
  has_docker stop
  had=$(docker ps -aq -f label="$ours_in_docker" -f label="oplang-folder=$real")
  if [ -z "$had" ]; then
    others=$(docker ps -a -f label="$ours_in_docker" --format '{{.Label "oplang-folder"}}' | sort -u)
    [ -z "$others" ] || stop "nothing runs from $real. This does, and \`$me stop\` with its folder stops it:"$'\n'"$others"
    stop "nothing runs from $real. This only stops what \`$me run\` or \`$me demo\` has started on this computer."
  fi
  # The app gets a moment to end. With a demo, its database goes too, and `demo` itself may be first.
  docker stop -t 5 $had >/dev/null 2>&1 || true
  docker rm -fv $had >/dev/null 2>&1 || true
  [ -z "$(docker ps -q -f label="$ours_in_docker" -f label="oplang-folder=$real")" ] || stop "Docker did not stop it. To see what runs: docker ps"
  echo "Stopped what ran from $real."
}
# A folder can be from someone else, with a .git that names a program for getting what is
# missing in there. So git gets nothing from anywhere here. Older ones only know the second.
export GIT_NO_LAZY_FETCH=1 GIT_ALLOW_PROTOCOL=none
# Keys in these files must not end up in the repository. Only git knows about that.
kept_out_of_git() {
  [ -f "$1" ] || return 0
  # 1 means no. Everything else: there is no git here, or no repository.
  # At a terminal, git would start the pager that the folder names.
  git --no-pager -C "$(dirname "$1")" -c core.fsmonitor=false check-ignore -q "$(basename "$1")" >/dev/null 2>&1 && said=0 || said=$?
  [ $said = 1 ] || return 0
  # Every backup has another name, and one line will do for all of them.
  line=$(basename "$1"); case $line in *.sql.gz) line='*.sql.gz' ;; esac
  echo "Note: git does not ignore $1, so the keys in it can end up in the repository. Add a line $line to .gitignore. If git has the file already, git rm --cached takes it out." >&2
}
# Whether $since can only mean one commit. A tag or a branch can have any name, also the number of
# a commit, or the name of another branch, and git does not say which of them it took.
one_commit() {
  local called=${since%%[~^]*} number= found= like='-[0-9]+-g([0-9a-fA-F]{4,64})$' each all=()
  called=${called%%@\{*}
  case $called in '' | @ | HEAD) return 0 ;; esac
  [[ ! $called =~ ^[0-9a-fA-F]{4,64}$ ]] || number=$called
  # What `git describe` says ends with one too.
  [[ ! $called =~ $like ]] || number=${BASH_REMATCH[1]}
  number=$(printf %s "$number" | tr A-F a-f)
  # A short number can also be how that of a file begins, and then git only knows which one
  # is meant when it is told that this is a commit.
  found=$(ours rev-parse -q --verify "$called" 2>/dev/null) || found=$(ours rev-parse -q --verify "$called^{commit}" 2>/dev/null) || true
  # Git takes a whole number for nothing else.
  [ -z "$number" ] || [ "$found" != "$number" ] || return 0
  for each in "refs/$called" "refs/tags/$called" "refs/heads/$called" "refs/remotes/$called" "refs/remotes/$called/HEAD"; do
    if ours show-ref --verify -q "$each" 2>/dev/null; then all+=("$each"); fi
  done
  if [ -n "$number" ]; then
    [ ${#all[@]} = 0 ] && [ "${found#"$number"}" != "$found" ] ||
      stop "$called looks like the number of a commit, but ${all[0]:-something else} has that name here. Give the whole number of the commit${all[0]:+, or ${all[0]} if you mean that}."
  elif [ ${#all[@]} -gt 1 ]; then
    [ "$(for each in "${all[@]}"; do ours rev-parse -q --verify "$each^{commit}" || echo "$each"; done | sort -u | wc -l)" -eq 1 ] ||
      stop "more than one thing is called $called here, and they are not the same: ${all[*]}. Give the whole name of the one that you mean."
  fi
}
# Compares a program with an older version of it, which git still has.
compare() {
  for a; do case $a in -*) stop "Usage: $me changes [folder] [commit]" ;; esac; done
  at=${1:-.} since=${2:-}
  # In the folder of the program, the commit alone is enough.
  [ -n "$since" ] || [ -e "$at" ] || { since=$at; at=.; }
  since=${since:-HEAD}
  [ -d "$at" ] || [ ! -e "$at" ] || at=$(dirname "$at")
  [ -d "$at" ] || stop "there is no folder $at."
  # What a repository says about itself can name programs that git should run. None of these do that.
  # And none takes another commit for one because the repository says so.
  ours() { git --no-pager --no-replace-objects -C "$at" -c core.fsmonitor=false -c log.showSignature=false "$@"; }
  ours rev-parse --git-dir >/dev/null 2>&1 || stop "git knows nothing about $at, so there is no older version to compare with."
  commit=$(ours rev-parse -q --verify "$since^{commit}" 2>/dev/null) || stop "git has no commit $since here."
  one_commit
  old=$(new_folder); trap 'rm -rf "$old"' EXIT
  while IFS= read -r -d '' line; do
    name=${line#*$'\t'} kind=${line%%$'\t'*}
    case $kind-/$name/ in *-*/../*) continue ;; 100*.opl/ | 100*-/public/*) ;; *) continue ;; esac
    case $name in */*) mkdir -p "$old/${name%/*}" ;; esac
    ours cat-file blob "${kind##* }" >"$old/$name" || stop "git does not have all of that version on this computer. If this copy of the repository is your own, this gets the rest: git fetch --refetch --no-filter"
  done < <(ours ls-tree -r -z "$commit")
  [ -n "$(ls "$old")" ] || stop "there was no program in $at at that time, so all of it is new. $me explain $at says what it does."
  # What someone wrote there does not get to do anything to this terminal. The newer control
  # characters are two bytes, and go all at once, or two halves could meet after that.
  line=$(ours log -1 --format='%h of %cs, "%s"' "$commit" | LC_ALL=C tr -d '[:cntrl:]' | LC_ALL=C sed -E $'s/\xc2+[\x80-\x9f]+//g'); cover
  echo "Compared with $line"; echo
  if [ -n "$alone" ]; then OPLANG_COMPARE=1 "$alone" changes "$old" "$at"
  else "${run[@]}" -v "$old":/old:ro "$toolchain" changes /old "$at"; fi
}
# Whether a test of the program in $at opens a page. Those need an empty database.
# It can go over several lines, also with a comment at the end of one, so all of it becomes one,
# with another character for the end of a line. With -q, nobody would read to the end.
opens_pages() {
  local end=$'\001' gap
  gap="([[:space:]$end]|//[^$end]*$end)"
  { find "$at" -name '*.opl' -type f -exec cat {} + 2>/dev/null || true; } | LC_ALL=C tr '\n' '\001' |
    LC_ALL=C grep -aE "(^|[^a-zA-Z0-9_])as$gap+[a-z][a-z0-9_]*$gap+(get|post|put|patch|delete|say|end)([^a-zA-Z0-9_]|\$)" >/dev/null
}
# Starts the programs that an app names, outside of the container that builds it: only here are they.
# For each version of the app, the container leaves in $share the app itself, which is its worker,
# and its settings. What a worker before that has started still goes on to its end.
beside() {
  local seen= n= line= all=() each over= gone=1
  # What ends the app, or closes its terminal, comes here too. This is what cleans up after that.
  trap '' INT HUP; trap 'over=yes' TERM
  # Whoever started this can be gone without a word.
  while [ -z "$over" ] && kill -0 $$ 2>/dev/null; do
    n=$(cat "$share/now" 2>/dev/null) || true
    if [ -n "$n" ] && [ "$n" != "$seen" ]; then
      for each in ${all[@]+"${all[@]}"}; do kill -USR1 "$each" 2>/dev/null || true; done
      (
        trap - TERM
        # Not as arguments of anything, because everyone on this computer can see those.
        while IFS= read -r -d '' line; do export "$line"; done <"$share/settings-$n"
        rm -f "$share/settings-$n"
        OP_WRITING=1 exec "$share/app-$n" work <"$share/alive"
      ) &
      all+=($!) seen=$n
      # Each is a whole app. One that still runs does not need its file any more.
      while [ $gone -lt "$n" ]; do rm -f "$share/app-$gone" "$share/settings-$gone"; gone=$((gone + 1)); done
    fi
    sleep 0.3
  done
  for each in ${all[@]+"${all[@]}"}; do kill "$each" 2>/dev/null || true; done
  for each in ${all[@]+"${all[@]}"}; do wait "$each" 2>/dev/null || true; done
  rm -rf "$share"
}
# Runs the app, with `beside` next to it.
with_programs() {
  local code=0
  # Not `local`, because the end of all this needs it.
  worker=; share=$(new_folder)
  # Whatever ends this, a worker ends too, because then nobody holds this open any more.
  mkfifo -m 600 "$share/alive"; exec 8<>"$share/alive"
  trap 'kill $worker 2>/dev/null || true; wait $worker 2>/dev/null || true' EXIT
  beside 8>&- & worker=$!
  "${run[@]}" -v "$share":/programs -e OPLANG_PROGRAMS=/programs "$toolchain" "$@" 8>&- || code=$?
  return $code
}
# The database for tests and demos, exactly this build of it.
postgres=postgres:17-alpine@sha256:84962f84a57fd2e6333de040999ad81cb6497e10bbf428579955fec06c5db325
db=
no_db() { [ -z "$db" ] || docker rm -fv "$db" >/dev/null 2>&1 || true; db=; }
# Runs our toolchain ($with) next to a database of its own, in a network that leads nowhere.
# So no test can send real mail, or call a real service.
with_db() {
  local i end code=0 inside=("${run[@]}")
  db=oplang-pages-$$
  docker run -d --name "$db" --network none -m 1g -e POSTGRES_PASSWORD=test "$postgres" -c fsync=off >/dev/null
  # Not with `timeout`, which a Mac does not have.
  end=$((SECONDS + 60))
  until docker exec "$db" psql -h 127.0.0.1 -U postgres -qc 'select 1' >/dev/null 2>&1; do
    [ $SECONDS -ge $end ] || { sleep 0.2; continue; }
    echo "error: the database for the tests did not start." >&2; no_db; return 1
  done
  for i in "${!inside[@]}"; do [ "${inside[i]}" != --network ] || inside[i + 1]=container:$db; done
  "${inside[@]}" -e OP_TEST_DATABASE='postgres://postgres:test@127.0.0.1/postgres?sslmode=disable' ${mounts[@]+"${mounts[@]}"} "${with:-$toolchain}" "$@" || code=$?
  no_db
  return $code
}
# The address that the port of the app gets here. Docker wants one like ::1 in brackets.
host_for_docker() { case ${HOST:-} in \[*) echo "$HOST" ;; *:*) echo "[$HOST]" ;; *) echo "${HOST:-127.0.0.1}" ;; esac; }
# Runs a program with a throwaway database of its own.
demo() {
  local more=
  for a; do case $a in --programs) more=$a ;; -*) stop "Usage: $me demo [folder] [--programs]" ;; esac; done
  folder "$@"; [ -d "$at" ] || stop "there is no folder $at."
  # From inside the folder, because the program is in the one where Docker starts.
  cd "$at"
  # Each has a name of its own, because someone can look at two of them at once. One that could not
  # clean up, because it was killed, left its database here. Others can use this Docker too, and
  # only we know which of ours still run.
  local demo=oplang-demo-db-$$ whose old
  whose=oplang-demo=$(id -u)-$(uname -n)
  for old in $(docker ps -a -f label="$whose" --format '{{.Names}}'); do
    kill -0 "${old##*-}" 2>/dev/null || docker rm -fv "$old" >/dev/null 2>&1 || true
  done
  trap "docker rm -fv $demo >/dev/null 2>&1" EXIT
  export PORT=${PORT:-8080} OP_THREADS=${OP_THREADS:-2}
  export OP_URL=${OP_URL:-http://localhost:$PORT}
  # The app uses the network of this computer, so it also gets to what else runs here. On a Mac, with
  # Docker Desktop and without root it cannot, because Docker has a network of its own then. So there
  # the app shares the one of its database, and only the port of the app leads out.
  local out=127.0.0.1::5432 db= end word
  case $like in 'Docker Desktop'* | OrbStack*) apart=yes ;; esac
  if [ -n "$apart" ]; then
    out=$(host_for_docker):$PORT:$PORT db=127.0.0.1
    export HOST=0.0.0.0 OPLANG_NETWORK=container:$demo
  fi
  # Others can get to it: the containers next to it, and who else uses this computer. It goes
  # along by name, so that no list of programs shows it.
  word=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
  POSTGRES_PASSWORD=$word docker run -d --name $demo --label "$whose" --label "$ours_in_docker" --label "oplang-folder=$(pwd -P)" -p "$out" -e POSTGRES_PASSWORD "$postgres" >/dev/null
  end=$((SECONDS + 60))
  until docker exec $demo psql -h 127.0.0.1 -U postgres -qc 'select 1' >/dev/null 2>&1; do
    [ $SECONDS -lt $end ] || stop "the database did not start."
    [ -n "$(docker ps -q -f name="^$demo\$")" ] || stop "its database is gone. Did someone stop it?"
    sleep 0.3
  done
  export DATABASE_URL=postgres://postgres:$word@${db:-$(docker port $demo 5432 | head -1)}/postgres
  echo "Open http://localhost:$PORT once it says Listening. Ctrl+C or \`$me stop\` stops it and deletes the demo data."
  "${again[@]}" run $more
}
case ${1:-} in
  # The only one of these that needs neither Docker nor ssh.
  changes) [ -n "$alone" ] || with_docker "$@"; shift; compare "$@"; exit ;;
  deploy | move) with_docker "$@" ;;
  stop) shift; halt "$@"; exit ;;
  update) shift; [ -n "$alone" ] || stop "this oplang is a copy of the repository. There, this gets the newest: git pull"; update "$@"; exit ;;
  backup | restore | remove) ;;
  *) with_docker "${@:-help}" ;;
esac
case ${1:-} in
  deploy | backup | restore | move | remove) . "$here/deploy/send.sh" ;;
  demo) demo "$@"; exit ;;
  run)
    folder "$@"; kept_out_of_git "$at/.env"
    programs=; for each; do [ "$each" != --programs ] || programs=yes; done
    run+=(--label "$ours_in_docker" --label "oplang-folder=$(real_folder "$at")")
    # The network of "host" is another one than that of this computer.
    if [ -n "${OPLANG_NETWORK:-}" ]; then :; elif [ -n "$apart" ]; then
      [ -n "${PORT:-}" ] || PORT=$(sed -n 's/^PORT=["'\'']\{0,1\}\([0-9]\{1,5\}\).*/\1/p' "$at/.env" 2>/dev/null | tail -n 1) || true
      export PORT=${PORT:-8080}
      for i in "${!run[@]}"; do [ "${run[i]}" != --network ] || run[i + 1]=bridge; done
      run+=(-p "$(host_for_docker):$PORT:$PORT"); export HOST=0.0.0.0
      echo "Note: Docker has a network of its own here. So for the app, localhost is not this computer, and it gets to no database there. \`$me demo\` brings a database of its own." >&2
    elif [ "${like#Docker Desktop}" != "$like" ]; then
      echo "Note: with Docker Desktop, this only works once you switch on Settings, Resources, Network, Enable host networking. Without that, no browser gets to the app, and the app gets to no database on this computer. \`$me demo\` works without it, and brings a database of its own." >&2
    fi
    if [ -n "$programs" ]; then
      # Where Docker has a machine of its own, or a network, what runs here cannot be next to the app.
      case $(uname)$apart$like in
        *'Docker Desktop'* | *OrbStack* | Darwin* | Linuxyes*)
          echo "Note: Docker does not share this computer with the app here. So \`--programs\` starts what is in its container, and nothing that is only on this computer." >&2 ;;
        *) with_programs "$@"; exit ;;
      esac
    fi ;;
  tables) folder "$@"; kept_out_of_git "$at/.env" ;;
  test) folder "$@"; if opens_pages; then trap no_db EXIT; with_db "$@"; exit; fi ;;
esac
exec "${run[@]}" "$toolchain" "$@"
