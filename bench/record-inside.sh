#!/bin/bash
# The part of record.sh that runs in the container. The recording goes to stdout.
set -eu
exec 3>&1 1>&2
export PGHOST=127.0.0.1 PGPORT=19440 PGUSER=postgres PGPASSWORD=record
timeout 60 bash -c "until psql -qc 'select 1' >/dev/null 2>&1; do sleep 0.3; done" || { echo "The database did not start."; exit 1; }
build() { cp -r examples/$1 /tmp/$1; OP_RECORDING=/tmp/rec CARGO_TARGET_DIR=/t/record-$1 oplang build /tmp/$1 -o /tmp/$1-app; }
build tracker & a=$!
build blog & b=$!
wait $a; wait $b
# The build tools were recorded too, if they had to run.
rm -rf /tmp/rec
start() { # app, port
  base=http://127.0.0.1:$2 jar=/tmp/$1.jar
  psql -qc "create database $1"
  export DATABASE_URL=postgres://postgres:record@127.0.0.1:19440/$1
  /tmp/$1-app migrate
  PORT=$2 OP_THREADS=1 /tmp/$1-app serve & server=$!
  sleep 1
  # Only one sign-up: hashing passwords is so much work that it would drown out the rest.
  curl -sf -o /dev/null -c $jar -d 'name=Ann&email=ann@example.com&password=correct horse' $base/register
  cookie=$(awk '/op_session|session/{print $6 "=" $7}' $jar | tail -1)
  [ -n "$cookie" ]
}
visit() { # path [form]: many times over, as the signed-in user
  printf 'wrk.headers["Cookie"] = "%s"\n' "$cookie" >/tmp/visit.lua
  [ $# = 1 ] || printf 'wrk.method = "POST"\nwrk.body = "%s"\nwrk.headers["Content-Type"] = "application/x-www-form-urlencoded"\n' "$2" >>/tmp/visit.lua
  local r; r=$(wrk -t1 -c32 -d1s -s /tmp/visit.lua "$base$1")
  echo "$1 $(grep Requests/sec <<<"$r")"
  if grep -q "Non-2xx\|Socket errors" <<<"$r"; then echo "$1 did not work"; exit 1; fi
}
stop() { kill -TERM $server; wait $server || true; }
words="Some words about \"it\", with a few more words & commas in between, as people write them. "

start tracker 19601
psql -q $DATABASE_URL -v w="$words" <<'Q'
insert into project (owner, name, slug, description, is_public) select 1, 'Project ' || i, 'p' || i, :'w', true from generate_series(1, 20) i;
insert into issue (project, author, title, body) select 1 + i % 20, 1, 'Issue ' || i, repeat(:'w', 1 + i % 8) from generate_series(1, 400) i;
insert into comment (issue, author, body) select 1 + i % 400, 1, :'w' from generate_series(1, 1600) i;
analyze;
Q
for p in / /p/p3 /issues/7 /api/p/p3/issues /login /mine /mine/3 /mine/issues/2; do visit $p; done
visit "/issues/9/status" "status=Closed"
visit "/mine/4" "description=A+new+description&is_public=on"
visit "/p/p5/issues" "title=It+broke&body=When+I+%22clicked%22+it"
stop

start blog 19602
psql -q $DATABASE_URL -v w="$words" <<'Q'
insert into post (author, title, slug, body, status) select 1, 'Post ' || i, 'post-' || i, repeat(:'w', 1 + i % 30), 'Published' from generate_series(1, 60) i;
analyze;
Q
for p in / "/?q=post&page=2" /posts/post-9 /api/posts /feed.xml /favicon.svg /my/posts /my/posts/7/edit /my/posts/new; do visit "$p"; done
visit "/my/posts/5/edit" "title=Changed&slug=post-5&body=Other+words"
stop
$(rustc --print sysroot)/lib/rustlib/*/bin/llvm-profdata merge -sparse -o /tmp/out.profdata /tmp/rec/*.profraw
cat /tmp/out.profdata >&3
