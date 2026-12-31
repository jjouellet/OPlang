#!/bin/bash
# Starts `./oplang demo` as someone new does, opens a page from this computer, and stops it.
# Once as it is, with Ctrl+C, and once as with Docker Desktop, which has a machine of its own, with `./oplang stop`.
# Usage: tests/demo.sh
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
try "on this computer" "$PATH" keys
try "as with Docker Desktop" "$tmp:$PATH" stop
exit $failed
