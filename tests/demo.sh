#!/bin/bash
# Starts `./oplang demo` as someone new does, opens a page from this computer, and stops it.
# Once as it is, with Ctrl+C, and once as with Docker Desktop, which has a machine of its own, with `./oplang stop`.
# Usage: tests/demo.sh [programs]
set -eu
cd "$(dirname "$0")/.."
tmp=$(mktemp -d) port=19460 failed=0
trap 'rm -rf "$tmp"; docker rm -fv oplang-demo-machine >/dev/null 2>&1' EXIT
# The real Docker, but with that name, and "host" is the network of another machine.
docker rm -fv oplang-demo-machine >/dev/null 2>&1 || true
docker run -d --name oplang-demo-machine --entrypoint sleep "$(sed -n 's/^postgres=//p' tool/run.sh)" infinity >/dev/null
cat >"$tmp/docker" <<END
#!/bin/bash
for a; do shift; [ "\$a" != host ] || a=container:oplang-demo-machine; set -- "\$@" "\$a"; done
case "\$*" in *{{.OperatingSystem}}*) echo "Docker Desktop" ;; *) exec "$(command -v docker)" "\$@" ;; esac
END
chmod +x "$tmp/docker"
# What a browser on this computer gets.
page() { (exec 3<>/dev/tcp/127.0.0.1/$port && printf 'GET /login HTTP/1.0\r\nHost: localhost:%s\r\n\r\n' $port >&3 && timeout 10 cat <&3) 2>/dev/null; }
try() { # what it is like, where it finds Docker, and what stops it
  PATH=$2 PORT=$port setsid ./oplang demo examples/notes >"$tmp/said" 2>&1 & local p=$! got= left=
  timeout 900 bash -c "until grep -q 'Listening on' '$tmp/said' || ! kill -0 $p 2>/dev/null; do sleep 0.2; done" || true
  got=$(page) || true
  if [ "$3" = stop ]; then
    # Not from the folder itself, and by another name.
    (cd examples/notes/public 2>/dev/null || cd examples; PATH=$2 "$OLDPWD/oplang" stop "$OLDPWD/examples/notes/") >"$tmp/stopped" 2>&1 || got="stop: $(cat "$tmp/stopped")"
    timeout 20 bash -c "while kill -0 $p 2>/dev/null; do sleep 0.2; done" || got="stop leaves it running"
  fi
  kill -INT -- -$p 2>/dev/null || true; wait $p || true
  left=$(docker ps -aq -f name="^oplang-demo-db-$p\$")
  if [[ $got == *' 200 OK'*'<form'* && -z $left ]]; then echo "./oplang demo works $1"; return; fi
  echo "FAIL ./oplang demo $1${left:+, which leaves its database behind}: ${got:0:200}"; tail -n 20 "$tmp/said"; failed=1
}
# An app that starts a program of this computer: without the option, with it, and while the app changes.
programs() {
  local p said= db left= word
  word=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
  mkdir "$tmp/app"; : >"$tmp/agent-began"; echo "APP_WORD=$word" >"$tmp/app/.env"
  cat >"$tmp/app/a.opl" <<END
settings { word: SecretKey }
program tool "$tmp/tool" { "TOOL_KEY": "{settings.word}", "PATH": "/usr/bin:/bin" }
table Run { said: Text = "", why: Text = "" }
job begin(id: Id<Run>) uses programs { tool.start(id, ["{id}"], heard, ended) }
job heard(id: Id<Run>, part: Int, lines: [Text]) uses db.write { db.update(Run where .id == id set .said = "{part} {lines.join(" ")}") }
job ended(id: Id<Run>, how: Ended) uses db.write { db.update(Run where .id == id set .why = how.why()) }
route GET "/login" access public uses db.read { return plain_text(["{r.said}, {r.why};" for r in db.all(Run order .id limit 9)].join(" ")) }
END
  printf '#!/bin/sh\necho "${#TOOL_KEY} ${HOME:-none}"\n[ "$1" = 3 ] && exec sleep 300\nwhile [ ! -e %s/go ]; do sleep 0.1; done\n' "$tmp" >"$tmp/tool"; chmod +x "$tmp/tool"
  begin() { docker exec "$db" psql -h 127.0.0.1 -U postgres -qc "insert into run default values" -c "insert into op_job (name, input) select 'begin', jsonb_build_object('id', max(id)) from run" >/dev/null; }
  shows() { timeout 60 bash -c "until (exec 3<>/dev/tcp/127.0.0.1/$port && printf 'GET /login HTTP/1.0\r\nHost: localhost:$port\r\n\r\n' >&3 && timeout 10 cat <&3) 2>/dev/null | grep -qF '$1'; do sleep 0.2; done" || said+="no $1; "; }
  listens() { timeout 900 bash -c "until [ \$(grep -c 'Listening on' '$tmp/said') -ge $1 ] || ! kill -0 $p 2>/dev/null; do sleep 0.2; done" || true; }
  PORT=$port setsid ./oplang demo "$tmp/app" >"$tmp/said" 2>&1 & p=$!; db=oplang-demo-db-$p
  listens 1; begin; sleep 3; shows ', ;'
  grep -q 'only starts it when you say so' "$tmp/said" || said+="no note; "
  kill -INT -- -$p 2>/dev/null || true; wait $p || true
  PORT=$port setsid ./oplang demo --programs "$tmp/app" >"$tmp/said" 2>&1 & p=$!; db=oplang-demo-db-$p
  listens 1; begin; shows '1 32 none, ;'
  # A new version of the app takes over, and what the one before has started goes on to its end.
  echo "// changed" >>"$tmp/app/a.opl"; listens 2; begin; shows '1 32 none, ; 1 32 none, ;'; [ "$(find "${TMPDIR:-/tmp}" -path '*/oplang.*/app-*' -newer "$tmp/agent-began" 2>/dev/null | sed 's|.*/||')" = app-2 ] || said+="older versions stay; "
  touch "$tmp/go"; shows '1 32 none, it ended well; 1 32 none, it ended well;'
  begin; shows '1 32 none, ;'; ps axww -o args >"$tmp/seen"; ! grep -qF "$word" "$tmp/seen" || said+="its key is in the list of processes; "
  if [ "$1" = stop ]; then ./oplang stop "$tmp/app" >/dev/null 2>&1 || said+="stop fails; "; else kill -HUP -- -$p; wait $p 2>/dev/null || true; fi
  timeout 30 bash -c "while pgrep -f '^sleep 300\$' -g $p >/dev/null || pgrep -f 'app-[0-9]+ (work|hold)' >/dev/null; do sleep 0.2; done" || left=yes
  timeout 10 bash -c "while [ -n \"\$(find '${TMPDIR:-/tmp}' -maxdepth 1 -name 'oplang.*' -newer '$tmp/agent-began' 2>/dev/null)\" ]; do sleep 0.2; done" || left+=" and its folder is there"
  [ "$1" = stop ] || ./oplang stop "$tmp/app" >/dev/null 2>&1 || true
  kill -INT -- -$p 2>/dev/null || true; wait $p 2>/dev/null || true
  rm -r "$tmp/app" "$tmp/go" "$tmp/agent-began"
  ! grep -qE 'unbound variable|command not found|syntax error' "$tmp/said" || said+="the script itself fails; "
  if [ -z "$said$left" ]; then echo "./oplang demo --programs works, and all of it ends $2"; return; fi
  echo "FAIL ./oplang demo --programs, $2: $said${left:+something is left: $left}"; tail -n 20 "$tmp/said"; failed=1
}
case ${1:-} in programs) [ "${2:-}" = close ] || programs stop "with stop"; [ "${2:-}" = stop ] || programs close "when its terminal is closed"; exit $failed ;; esac
try "on this computer" "$PATH" keys
try "as with Docker Desktop" "$tmp:$PATH" stop
programs stop "with stop"
programs close "when its terminal is closed"
exit $failed
