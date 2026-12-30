#!/bin/bash
# Tries an `oplang` that people install, on a Mac with an Apple processor and without Docker:
# all commands that need none, and the installer. Usage: tests/apple.sh PATH-OF-OPLANG
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
oplang=${1:?which oplang}
[ "$(uname -sm)" = "Darwin arm64" ] || { echo "This is for a Mac with an Apple processor, and here is $(uname -sm)." >&2; exit 2; }
tmp=$(mktemp -d "$HOME/oplang-try.XXXXXXXX") failed=0; trap 'rm -rf "${tmp:?}"' EXIT
cd "$tmp"
check() { # what it is, and what has to go well
  local name=$1; shift
  if (set -e; "$@") >said 2>&1; then echo "pass  $name"; else failed=1; echo "FAIL $name"; tail -n 25 said; fi
}
says() { # what has to be in it, and the command
  local has=$1; shift
  "$@" >out 2>&1 || { cat out; return 1; }
  cat out; grep -qF -- "$has" out
}
refuses() { ! "$oplang" check bad >out 2>&1 || return 1; cat out; grep -q OP300 out; }
newer() {
  git init -q site && git -C site add . && git -C site -c user.name=a -c user.email=a@example.com commit -qm one
  echo 'route GET "/two" access public { return plain_text("2") }' >>site/two.opl
  says /two "$oplang" changes site
}
installs() { OPLANG_DIR="$tmp/bin" sh "$here/install.sh" && says "oplang " "$tmp/bin/oplang" version && says "No problems" "$tmp/bin/oplang" check site; }
mkdir bad; echo 'route GET "/" { return not_found() }' >bad/a.opl
check "it is made for this processor" says arm64 file "$oplang"
check "version" says "oplang " "$oplang" version
check "a new site" "$oplang" new site
check "which has no problems" says "No problems" "$oplang" check site
check "what it can do" says "PAGES AND ACTIONS" "$oplang" explain site
check "what is new since the last commit" newer
check "a mistake is found" refuses
check "the guide" says "## Database" "$oplang" guide
for each in blog notes tracker; do check "the example $each" says "No problems" "$oplang" check "$here/examples/$each"; done
check "the newest release, with the installer" installs
exit $failed
