#!/bin/bash
# What an installed `oplang` starts for what it cannot do by itself. It has written this file and the
# others next to it, and says in OPLANG_ALONE where it is, and in the other two which images it takes.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
alone=$OPLANG_ALONE toolchain=$OPLANG_IMAGE both=$OPLANG_IMAGE_BOTH version=$OPLANG_VERSION me=oplang again=("$OPLANG_ALONE")
unset OPLANG_ALONE OPLANG_IMAGE OPLANG_IMAGE_BOTH OPLANG_VERSION
# On a Mac it has another name.
sum=(sha256sum); command -v sha256sum >/dev/null || sum=(shasum -a 256)
# Gets the image $2: here, a ready-made one, and only exactly the one that belongs to this version.
image() {
  ! docker image inspect "$2" >/dev/null 2>&1 || return 0
  [ -n "$2" ] || stop "this oplang was built from its sources, so there is no ready-made toolchain for it. Use ./oplang in the folder with the sources."
  echo "Getting the toolchain, about 400 MB (needed once per version)..." >&2
  docker pull "$2" >&2 || stop "it did not get here."
}
# Whether release $1, like 0.2.1, is newer than version $2, which can be a preview.
newer() {
  local a b c x y z preview
  IFS=. read -r a b c <<<"$1"; IFS=.- read -r x y z preview <<<"$2"
  [ $((10#$a)) = $((10#$x)) ] || { [ $((10#$a)) -gt $((10#$x)) ]; return; }
  [ $((10#$b)) = $((10#$y)) ] || { [ $((10#$b)) -gt $((10#$y)) ]; return; }
  [ $((10#$c)) = $((10#$z)) ] || { [ $((10#$c)) -gt $((10#$z)) ]; return; }
  # A preview comes before the release with its number.
  [ -n "$preview" ]
}
# Says when there is a newer release, to a person at a terminal. It asks GitHub for the number of
# the newest one, once a day at most, and in the background: so it says so the next time.
look_for_newer() {
  local seen file=$here/../newest like='^[0-9]{1,5}\.[0-9]{1,5}\.[0-9]{1,5}'
  [ -t 2 ] && [ -z "${OPLANG_NO_UPDATES:-}${CI:-}" ] && [[ $version =~ $like ]] || return 0
  seen=$(head -c 20 "$file" 2>/dev/null) || true
  if [[ $seen =~ $like$ ]] && newer "$seen" "$version"; then
    echo "Note: there is oplang $seen, and this is $version. To get it: oplang update. To not hear of that any more: export OPLANG_NO_UPDATES=1" >&2
  fi
  [ -z "$(find "$file" -mtime -1 2>/dev/null)" ] || return 0
  # First, so that nothing asks again when there is no answer.
  touch "$file" 2>/dev/null || return 0
  (
    found=$(curl -fsS -m 10 --proto '=https' -o /dev/null -w '%{redirect_url}' https://github.com/labboy0276/OPlang/releases/latest)
    found=${found##*/tag/v}
    [[ $found =~ $like$ ]] && echo "$found" >"$file.$$" && mv -f "$file.$$" "$file"
  ) </dev/null >/dev/null 2>&1 &
}
# Puts another version in the place of this one.
update() {
  local now
  [ $# -le 1 ] || stop "Usage: oplang update [version, or --preview]"
  # What the new one is asked, below. It says which toolchain it takes.
  if [ "${1:-}" = --toolchain ]; then with_docker update; echo "$toolchain"; return; fi
  [ -n "$version" ] || stop "this oplang was built from its sources, so it does not know which version it is. install.sh there gets a release."
  alone=$(readlink -f "$alone")
  case $alone in */Cellar/*) stop "Homebrew has installed this oplang, and updates it too: brew upgrade oplang" ;; esac
  OPLANG_UPDATES=$version OPLANG_DIR=$(dirname "$alone") sh "$here/install.sh" "$@" || exit 1
  [ "$("$alone" version)" != "oplang $version" ] || return 0
  # Only for whoever had one. For others, it comes when something needs it.
  if command -v docker >/dev/null && docker image inspect "$toolchain" >/dev/null 2>&1; then
    if now=$("$alone" update --toolchain); then
      # The old one stays if something still runs with it.
      [ "$now" = "$toolchain" ] || docker image rm "$toolchain" "$both" >/dev/null 2>&1 || true
    else echo "Its toolchain did not get here. It comes when something needs it." >&2; fi
  fi
  echo "Sites that are online still run what they were built with. \`oplang deploy\` gives them this version."
}
if [ "${1:-}" != update ]; then look_for_newer; fi
. "$here/tool/run.sh"
