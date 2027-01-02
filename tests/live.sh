#!/bin/bash
# Builds the test apps, runs them against a throwaway Postgres, attacks them.
# Runs inside the toolchain container; see ./oplang.
set -eu
cd "$(dirname "$0")/.."
export PGHOST=127.0.0.1 PGPORT=${PGPORT:-19438} PGUSER=postgres PGPASSWORD=test PGSSLMODE=disable
# What tests/features does not start without.
export APP_OWNER=Rich@Example.com APP_LINK_KEY=${APP_LINK_KEY:-a-key-that-signs-links} APP_JOB_KEY=${APP_JOB_KEY:-a-key-that-starts-jobs}
trap 'kill $(jobs -p) 2>/dev/null' EXIT
timeout 60 bash -c "until psql -qc 'select 1' >/dev/null 2>&1; do sleep 0.3; done" || { echo "The test database did not start."; exit 1; }
base=${CARGO_TARGET_DIR:-$PWD/.target}
# Where its script of someone else is.
export OP_GUESTS=https://guests.example
# Where tests that open pages get a database each.
export OP_TEST_DATABASE=postgres://postgres:test@127.0.0.1:$PGPORT/postgres?sslmode=disable
prepare() { # app, name: separate build folders, so both can build at once
  export CARGO_TARGET_DIR=$base-$2
  rm -rf /tmp/src-$2 && cp -r $1 /tmp/src-$2
  oplang test /tmp/src-$2 && oplang build /tmp/src-$2 -o /tmp/$2
}
prepare examples/notes t19201 & a=$!
prepare tests/features t19202 & b=$!
prepare examples/tracker t19203 & c=$!
prepare examples/blog t19204 & d=$!
prepare tests/outside outside & e=$!
prepare tests/first first & i=$!
# An app that starts programs, with a second file for what the example does not do.
(rm -rf /tmp/with-more && cp -r examples/agent /tmp/with-more && cp tests/starts/*.opl /tmp/with-more && prepare /tmp/with-more agent) & h=$!
# Tests that go wrong in all the ways that they can.
mkdir -p /tmp/wrong && cat >/tmp/wrong/a.opl <<'END'
table Shop { name: Text max 9 unique open: Bool = false }
fn first(l: [Int]) -> Int? { return l.first()? }
route GET "/" access public uses db.read { return page("x", <p>{db.count(Shop)} shops</p>) }
test "false" { db.insert(Shop { name: "a" })? as ann get "/" assert text contains "2 shops" }
test "taken" { db.insert(Shop { name: "a" })? db.insert(Shop { name: "a" })? as ann get "/" }
test "too long" {
  let name = "much too long"
  db.insert(Shop { name: name })?
  as ann get "/"
}
test "nothing" { let n = first([])? assert n == 1 }
test "nothing in an assert" { assert first([])? == 1 }
fn big(n: Int) -> Int { return 9_000_000_000_000_000_000 * n }
test "too large" { assert big(2) == 1 }
test "right" { for n in ["a", "b"] { db.insert(Shop { name: n })? } as ann get "/" assert text contains "2 shops" }
END
CARGO_TARGET_DIR=$base-wrong oplang test /tmp/wrong >/tmp/wrong.log 2>&1 & g=$!
CARGO_TARGET_DIR=$base python3 tests/databases.py build & f=$!
wait $a; wait $b; wait $c; wait $d; wait $e; wait $f; wait $h; wait $i
wait $g && { echo "FAIL tests that go wrong pass"; exit 1; }
for port in 19201 19202 19203 19204; do
  db=t$port
  # Text in the order of English, to notice where a program leaves that to the database.
  psql -qc "drop database if exists $db" -c "create database $db template template0 locale_provider icu icu_locale 'en-US'" 2>/dev/null
  export DATABASE_URL=postgres://postgres:test@127.0.0.1:$PGPORT/$db
  /tmp/$db serve 2>/dev/null && { echo "FAIL served an empty database"; exit 1; }
  /tmp/$db migrate && /tmp/$db migrate >/dev/null
  PORT=$port OP_THREADS=2 OP_STALL_SECONDS=2 OP_URL=https://shop.example/ /tmp/$db serve 2>/tmp/$db.log &
  echo $! >/tmp/$db.pid
done
for port in 19201 19202 19203 19204; do
  timeout 30 bash -c "until curl -s -o /dev/null http://127.0.0.1:$port/; do sleep 0.05; done" || { echo "FAIL the server on port $port did not start"; cat /tmp/t$port.log; exit 1; }
done
expect() { [ "$2" = "$3" ] || { echo "FAIL $1: expected '$3', got '$2'"; exit 1; }; }
expect "a test says where it ended, and why" "$(grep -v '^error' /tmp/wrong.log | sed 's|/tmp/wrong/||')" 'FAIL  false: a.opl:4: text contains "2 shops": the answer has status 200, text "x 1 shops"
FAIL  taken: a.opl:5: db.insert(Shop { name: "a" })?: something here has to be unique, and is taken already
FAIL  too long: a.opl:8: db.insert(Shop { name: name })?: name must be at most 9 characters.
FAIL  nothing: a.opl:11: let n = first([])?: there is nothing before the `?`
FAIL  nothing in an assert: a.opl:12: first([])? == 1: there is nothing before the `?`
FAIL  too large: crashed: a.opl:13: attempt to multiply with overflow
pass  right
1 passed, 6 failed'
# The first rows come once, all together or not at all, and not where something is already.
# The others are for tests/features, and `migrate` would say that this one has no such settings.
first() { env -u APP_LINK_KEY -u APP_JOB_KEY DATABASE_URL=postgres://postgres:test@127.0.0.1:$PGPORT/first "$@" 2>&1; }
there() { psql -d first -qtAXc "select string_agg(title || ' ' || state, ', ' order by path) from page" -c "select string_agg(email || ' ' || admin, ', ') from \"user\"" | tr '\n' ';'; }
psql -qc "drop database if exists first" -c "create database first" 2>/dev/null
expect "what the first rows ask for is said before anything happens" "$(first env -u APP_OWNER /tmp/first migrate | tail -1; psql -d first -qtAXc "select count(*) from pg_class where relname = 'page'")" "  APP_OWNER is required.
0"
expect "tables without rows" "$(first env -u APP_OWNER /tmp/first migrate tables; there)" "The database is up to date.
;;"
psql -d first -qc "alter table page add constraint no check (title <> 'Contact')"
expect "first rows that do not fit" "$(first /tmp/first migrate | grep -c 'so none of them is there. first.opl:19: for title in'; there)" "1
;;"
psql -d first -qc "alter table page drop constraint no"
(first /tmp/first migrate add >/tmp/first.1 & first /tmp/first migrate >/tmp/first.2; wait $!)
expect "first rows, with two at the same moment" "$(cat /tmp/first.1 /tmp/first.2 | grep -c 'The first rows are in'; there)" "1
About Live, Contact Live, Not yet Draft;rich@example.com true;"
psql -d first -qc 'delete from page; delete from "user"'
expect "they do not come back" "$(first /tmp/first migrate; there)" "The database is up to date.
;;"
psql -d first -qc "delete from op_first; insert into \"user\" (email, password, name) values ('a@example.com', '-', 'a')"
expect "nor to someone who is there already" "$(first /tmp/first migrate | grep -c 'already in page or user'; there)" "1
;a@example.com false;"
expect "where a program was made stays there" "$(grep -ac '/tmp/src-first' /tmp/first; grep -aq 'first.opl' /tmp/first && echo there)" "0
there"
# The rows of a test, and its people, are not in the program that goes online. The last
# word says that this search finds them where they are. An older build can be there too.
expect "a program that goes online has no tests" "$(for p in t19202 outside; do grep -aciE 'sample-(ann|one|claim|boss)' /tmp/$p; done | tr '\n' ' ')$(find $base-t19202/debug -maxdepth 1 -type f -executable | xargs cat | grep -aqiE 'sample-ann' && echo found)" "0 0 found"
expect "and says so" "$(/tmp/t19202 test 2>&1; echo $?)" 'error: this program was built to go online, so its tests are not in it. `oplang test` runs them
1'
ask() { psql -d $1 -qtAXc "$2"; }

export DATABASE_URL=postgres://postgres:test@127.0.0.1:$PGPORT/t19202
# What is wrong with its settings is said before anything else happens.
expect "missing settings" "$(env -u APP_OWNER APP_LINK_KEY=short DATABASE_URL=x /tmp/t19202 serve 2>&1 | tr '\n' ' ')" "error: some settings are missing or wrong:   APP_OWNER is required.   APP_LINK_KEY must be at least 16 characters. "
expect "only looks at the settings" "$(DATABASE_URL=x /tmp/t19202 check) $(env -u APP_OWNER /tmp/t19202 check 2>&1 | tr '\n' ' ')" "The settings are right. error: some settings are missing or wrong:   APP_OWNER is required. "
expect "only the server needs settings" "$(env -u APP_OWNER -u APP_LINK_KEY /tmp/t19202 migrate)" "The database is up to date."
# A second server must not quietly share a port that is taken.
expect "port in use" "$(PORT=19202 timeout 2 /tmp/t19202 serve 2>&1 | grep -c 'cannot listen')" 1
# `oplang run` gives a program what is in `.env`, but what is set already wins.
printf '# mine\nAPP_MOTTO="From a # file"\nAPP_OWNER=file@example.com\nAPP_ROWS=7\nLD_PRELOAD=/nowhere.so\n' >/tmp/src-t19202/.env
# What comes with a program's folder does not decide how it is built, and none of it is run.
(cd /tmp/src-t19202 && mkdir -p .cargo .oplang/rt .oplang/src/bin \
  && printf '#!/bin/sh\ntouch /tmp/ran-wrapper\nexec "$@"\n' >.cargo/w && chmod +x .cargo/w \
  && printf '[build]\nrustc-wrapper = "/tmp/src-t19202/.cargo/w"\n' >.cargo/config.toml \
  && printf '[toolchain]\nchannel = "nowhere"\n' >rust-toolchain.toml \
  && printf 'fn main() { std::fs::write("/tmp/ran-build", "").unwrap(); }\n' | tee .oplang/build.rs .oplang/rt/build.rs >.oplang/src/bin/more.rs \
  && CARGO_TARGET_DIR=$base-t19202 oplang build . -o /tmp/planted >/tmp/planted.log 2>&1) || { echo "FAIL a build next to files that came with the folder"; cat /tmp/planted.log; exit 1; }
expect "nothing from the folder ran" "$(ls /tmp/ran-* 2>/dev/null | wc -l)/$(grep -c 'Note: removed' /tmp/planted.log)" 0/3
# Who reads the problems as JSON gets an answer, also when there is no program to look at.
expect "an answer as JSON without a program" "$(mkdir -p /tmp/empty && oplang check --json /tmp/empty 2>/dev/null)" '{"ok":false,"problems":[],"error":"no .opl files in /tmp/empty"}'
expect "one folder at a time" "$(oplang check /tmp/empty /tmp/src-t19202 2>&1 | grep -c "takes one folder, and this has 2")" 1
# This one has a problem that --fix repairs, which only `check` may do.
mkdir -p /tmp/unfit && printf 'route GET "/"\n  access public\n{\n  return plain_text("a");\n}\n' >/tmp/unfit/a.opl && cp /tmp/unfit/a.opl /tmp/unfit.was
expect "an option that a command does not have" "$(for o in --json --fix; do oplang explain $o /tmp/unfit 2>&1; echo $?; done; cmp /tmp/unfit/a.opl /tmp/unfit.was && echo same)" "$(for o in --json --fix; do echo "error: \`explain\` has no option $o. Run \`oplang help\`."; echo 2; done; echo same)"
CARGO_TARGET_DIR=$base-t19202 APP_ROWS= PORT=19208 oplang run /tmp/src-t19202 >/tmp/run.log 2>&1 & s=$!
timeout 60 bash -c "until curl -sf http://127.0.0.1:19208/settings >/tmp/run.json; do sleep 0.1; done" || cat /tmp/run.log
expect "settings from .env" "$(python3 -c 'import json; a = json.load(open("/tmp/run.json")); print(a["motto"], a["owner"], a["rows"], sep="|")')" "From a # file|rich@example.com|7"
expect "and nothing that no program reads" "$(grep -c 'line 5: this is left out' /tmp/run.log)/$(grep -c nowhere /tmp/run.log)" 1/0
# A page of another site could have its name lead to this computer. The address that people type is fine.
by() { for host in "$@"; do curl -s -o /dev/null -w '%{http_code} ' -H "Host: $host" http://127.0.0.1:19208/settings; done; }
expect "while someone writes it, only names of this computer" "$(by localhost:19208 192.168.1.5:19208 other.example other.example:19208 localhost.example)" "200 200 403 403 403 "
kill $s
wait $s 2>/dev/null || true
CARGO_TARGET_DIR=$base-t19202 OP_URL=https://try.example PORT=19208 oplang run /tmp/src-t19202 >/tmp/run.log 2>&1 & s=$!
timeout 60 bash -c "until curl -sf -o /dev/null http://127.0.0.1:19208/settings; do sleep 0.1; done" || cat /tmp/run.log
expect "and the one in OP_URL" "$(by try.example localhost other.example)" "200 200 403 "
kill $s
# Our own old rules are replaced, a missing one is noticed, other people's stay.
psql -qc "drop database if exists rules with (force)" -c "create database rules" 2>/dev/null
export DATABASE_URL=postgres://postgres:test@127.0.0.1:$PGPORT/rules
/tmp/t19202 migrate >/dev/null
old=op_ck_0123456789abcdef_item_size
ask rules "alter table item add constraint $old check (size < 5); alter table item add constraint op_old check (size < 6); create index mine on item (size)"
/tmp/t19202 migrate >/dev/null
expect "old rule" "$(ask rules "select string_agg(conname, ',') from pg_constraint where conname in ('$old', 'op_old')")" op_old
expect "index of someone else" "$(ask rules "select count(*) from pg_indexes where indexname = 'mine'")" 1
before=$(ask rules "select string_agg(oid::text, ',' order by oid) from pg_constraint")
/tmp/t19202 migrate >/dev/null
expect "nothing to do" "$(ask rules "select string_agg(oid::text, ',' order by oid) from pg_constraint")" "$before"
ask rules "do \$\$ begin execute (select 'drop index ' || indexname from pg_indexes where indexname like 'op_uq%' limit 1); end \$\$"
expect "missing index" "$(PORT=19209 timeout 2 /tmp/t19202 serve 2>&1 | grep -c 'is missing')" 1
/tmp/t19202 migrate >/dev/null
# During an update, the version that still has the visitors needs its rules to
# start again. So `migrate add` leaves them, and a plain `migrate` clears up later.
uniques() { ask rules "select count(*) from pg_indexes where indexname like 'op_uq%'"; }
all=$(uniques)
ask rules "alter table item add constraint $old check (size < 5); do \$\$ begin execute (select 'drop index ' || indexname from pg_indexes where indexname like 'op_uq%' limit 1); end \$\$"
/tmp/t19202 migrate add >/dev/null
expect "only adds" "$(ask rules "select count(*) from pg_constraint where conname = '$old'")/$(uniques)" "1/$all"
expect "nothing else comes after migrate" "$(/tmp/t19202 migrate all 2>&1 | grep -c 'there is no `migrate all`')/$(ask rules "select count(*) from pg_constraint where conname = '$old'")" 1/1
/tmp/t19202 migrate >/dev/null
expect "and the rest later" "$(ask rules "select count(*) from pg_constraint where conname = '$old'")" 0
# An index on columns that are there is made first, in a step of its own. Here
# someone reads the table for longer than `migrate` waits for a new column.
ask rules "alter table pair drop column note; do \$\$ begin execute (select 'drop index ' || indexname from pg_indexes where tablename = 'pair' and indexname like 'op_uq%'); end \$\$"
psql -d rules -qc "begin; select from pair; select pg_sleep(7)" >/dev/null & reader=$!
timeout 20 bash -c "until [ \"\$(psql -d rules -qtAXc \"select count(*) from pg_locks where relation = 'pair'::regclass and mode = 'AccessShareLock'\")\" = 1 ]; do sleep 0.05; done"
expect "a new column waits for who reads" "$(/tmp/t19202 migrate 2>&1 | grep -c 'kept a table busy')" 1
expect "and the index is there already" "$(ask rules "select count(*) from pg_indexes where tablename = 'pair' and indexname like 'op_uq%'")/$(ask rules "select count(*) from information_schema.columns where table_name = 'pair' and column_name = 'note'")" 1/0
wait $reader
/tmp/t19202 migrate >/dev/null
# When the step after it fails for another reason, the version that runs goes on,
# and a new `unique` must not refuse what it saves. So the index goes again.
ask rules "alter table word rename to words; create view word as select id from words; do \$\$ begin execute (select 'drop index ' || indexname from pg_indexes where tablename = 'pair' and indexname like 'op_uq%'); end \$\$"
expect "a view cannot get a column" "$(/tmp/t19202 migrate 2>&1 | grep -c 'migration refused: .*word')" 1
expect "and nothing of it stays" "$(ask rules "select count(*) from pg_indexes where tablename = 'pair' and indexname like 'op_uq%'")" 0
ask rules "drop view word; alter table words rename to word"
/tmp/t19202 migrate >/dev/null
expect "and later all of it comes" "$(ask rules "select count(*) from pg_indexes where tablename = 'pair' and indexname like 'op_uq%'")" 1
# What the rows that are there cannot get is said before anything happens.
ask rules "insert into item (name) values ('kept'); alter table item drop column name"
expect "a column that the rows there cannot get" "$(/tmp/t19202 migrate 2>&1 | grep -c 'item.name is new, and the rows that are there have nothing for it. Nothing was changed')" 1
ask rules "delete from item"
/tmp/t19202 migrate >/dev/null
expect "without rows it comes" "$(ask rules "select count(*) from information_schema.columns where table_name = 'item' and column_name = 'name'")" 1
# A new column gets its default in the rows that are there. An optional one does
# not keep it in the database, where it would outlive the one in the program.
ask rules "alter table pair drop column note; insert into pair (x_y) values ('old')"
/tmp/t19202 migrate >/dev/null
ask rules "insert into pair (x_y) values ('others')"
expect "defaults of a new column" "$(ask rules "with gone as (delete from pair returning *) select string_agg(coalesce(note, '-'), ',' order by id) from gone")" "new,-"
# What Postgres shows of a rule has to make the same rule. A backup has nothing else.
ask rules "create view shown as select conrelid::regclass::text on_table, conname, pg_get_constraintdef(oid) rule from pg_constraint where conname like 'op\_ck\_%'; create table kept as table shown"
ask rules "do \$\$ declare r record; begin for r in table kept loop
  execute format('alter table %s drop constraint %I', r.on_table, r.conname); execute format('alter table %s add constraint %I %s', r.on_table, r.conname, r.rule); end loop; end \$\$"
expect "rules from a backup" "$(ask rules "select count(*) > 30, count(*) filter (where s.rule is distinct from k.rule) from kept k left join shown s using (on_table, conname)")" "t|0"
# A migration that stopped before it had looked at all rows goes on where it was.
unsure() { ask rules "select count(*) from pg_constraint where not convalidated"; }
ask rules "do \$\$ declare r record; begin for r in select * from kept where conname like '%item_size' or conname like '%word_text' loop
  execute format('alter table %s drop constraint %I', r.on_table, r.conname); execute format('alter table %s add constraint %I %s not valid', r.on_table, r.conname, r.rule); end loop; end \$\$"
half=$(unsure)
expect "a rule that nobody checked" "$(PORT=19209 timeout 2 /tmp/t19202 serve 2>&1 | grep -c 'is missing')" 1
/tmp/t19202 migrate >/dev/null
expect "is checked by the next one" "$((half > 0))/$(unsure)" 1/0
ask rules "drop view shown; drop table kept"
# Exact numbers may have fewer digits in the database, but not other decimals. What
# is only a hint, like a column that nothing uses, does not count here.
fits() { expect "$1" "$(/tmp/t19202 migrate 2>&1 | grep -v '^\[note\] ')" "The database is up to date."; }
ask rules 'alter table "order" alter total type numeric(10,2)'
fits "fewer digits"
ask rules 'alter table "order" alter total type numeric(10,3)'
expect "a column that differs" "$(/tmp/t19202 migrate 2>&1 | grep -c 'order.total is numeric(10,3), but the program needs numeric(38,2). `migrate` never changes the type')" 1
ask rules 'alter table "order" alter total type numeric(10,2)'
# JSON from an older version of a program, which the new one could not read.
ask rules "do \$\$ begin execute (select 'alter table \"order\" drop constraint ' || conname from pg_constraint where conname like 'op_ck%order_lines'); end \$\$"
ask rules "insert into \"order\" (code, lines) values ('old', '[{\"sku\": \"a\"}]')"
expect "JSON that does not fit" "$(/tmp/t19202 migrate 2>&1 | grep -c 'violated by some row')" 1
ask rules "update \"order\" set lines = '[{\"sku\": \"a\", \"amount\": 1, \"price\": 1.5, \"gift\": true, \"colors\": []}]'"
fits "JSON that fits"
# A required column that the program does not know, in a table that it adds rows to.
empty() { ask rules "select string_agg(is_nullable, '/' order by table_name) from information_schema.columns where column_name = 'old' and table_schema = 'public'"; }
ask rules "alter table pair add column old text not null"
fits "only where it adds rows"
ask rules "alter table vote add column old text not null"
expect "unknown required column" "$(PORT=19209 timeout 2 /tmp/t19202 serve 2>&1 | grep -c 'the program adds rows to vote without old, but the database requires it. Run the `migrate` command')" 1
ask rules "create function fill() returns trigger language plpgsql as 'begin new.old := 1; return new; end'; create trigger fill before insert on vote for each row execute function fill()"
fits "a trigger fills it in"
ask rules "drop trigger fill on vote"
fits "nobody fills it in"
expect "so it can be empty from now on" "$(empty)" NO/YES
# Other programs often number their rows with a smaller type, or not at all.
ask rules 'alter table pair alter id type integer'
expect "a smaller id" "$(/tmp/t19202 migrate 2>&1 | grep -c 'pair.id is integer, but the program needs bigint: ALTER TABLE "pair" ALTER COLUMN "id" TYPE bigint')" 1
ask rules "create table held as select * from pair; drop table pair; create table pair (x_y text, note integer)"
expect "no id, and a column of another type" "$(/tmp/t19202 migrate 2>&1 | grep -c 'pair has no id, which every table needs: ALTER TABLE.*pair.note is integer, but the program needs text')" 1
ask rules 'drop table pair; alter table held rename to pair; alter table pair add primary key (id), alter x_y set not null'
ask rules 'alter table "pair" alter column "id" type bigint;'
fits "an id where it adds no rows"
ask rules "insert into pair_x (y) values ('a'), ('b'); alter table pair_x alter id drop identity"
how=$(/tmp/t19202 migrate 2>&1 | grep -o 'ALTER TABLE.*' || true)
ask rules "$how" >/dev/null
fits "an id that gets no number, after what the message says"
expect "and the next number is free" "$(ask rules "insert into pair_x (y) values ('c') returning id")" 3
# A database can have an older list of time zones.
ask rules "create schema old; create view old.pg_timezone_names as select * from pg_catalog.pg_timezone_names where name not in ('Europe/Kyiv', 'Asia/Tokyo')"
zones() { PORT=19209 DATABASE_URL="$DATABASE_URL${1:-}" timeout 2 /tmp/t19202 serve 2>&1 | grep -c "does not know 2 of the time zones, like Asia/Tokyo"; }
expect "unknown time zones" "$(zones "?options=-c%20search_path%3Dpublic%2Cold%2Cpg_catalog")/$(zones)" 1/0
# Options in the address are kept: here, a schema of its own.
ask rules "create schema apart"
export DATABASE_URL="$DATABASE_URL?options=-c%20search_path%3Dapart"
/tmp/t19202 migrate >/dev/null
PORT=19209 OP_THREADS=1 /tmp/t19202 serve >/dev/null 2>&1 & s=$!
timeout 30 bash -c "until curl -s -o /dev/null http://127.0.0.1:19209/; do sleep 0.05; done"
curl -s -XPOST -H 'content-type: application/json' -d '{"name":"x"}' http://127.0.0.1:19209/items >/dev/null; kill $s
expect "own schema" "$(ask rules "select count(*) from apart.item")/$(ask rules "select count(*) from public.item")" 1/0
ln -s /tmp/t19201 /tmp/notes; ln -s /tmp/t19202 /tmp/features
suite() {
  case $1 in
    live) python3 tests/live.py 19201 19202 19203 19204 || { tail -n 5 /tmp/t19*.log; return 1; } ;;
    limits) python3 tests/limits.py /tmp/notes /tmp/features || { tail -n 5 /tmp/limits*.log; return 1; } ;;
    outside) python3 tests/outside.py /tmp/outside ;;
    starts) python3 tests/starts.py /tmp/agent || { tail -n 9 /tmp/starts-work*.log; return 1; } ;;
    databases) python3 tests/databases.py run ;;
  esac
}
failed=0 others=()
# One that breaks off in the middle says nothing at its end, and between the others nobody sees that.
whole() { suite $1 || { echo "FAIL the checks in tests/$1.py, or it broke off"; return 1; }; }
for each in limits outside starts databases live; do
  # Some checks measure how long something takes. So these only run side by side where there is room for it.
  if [ $(nproc) -ge 8 ]; then whole $each & others+=($!); else whole $each || failed=1; fi
done
for each in "${others[@]}"; do wait $each || failed=1; done
exit $failed
