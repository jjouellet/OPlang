#!/bin/sh
# Installs `oplang`, or puts another version of it in its place. `oplang update` runs this too.
#   curl -fsSL https://github.com/labboy0276/OPlang/releases/latest/download/install.sh | sh
# Usage: install.sh [version, like 0.2.1, or --preview]
# It needs no root. OPLANG_DIR says where it goes, instead of ~/.local/bin.
set -eu
from=https://github.com/labboy0276/OPlang/releases
stop() { echo "error: $*" >&2; exit 1; }
# Nothing gets here over a connection that others can change.
get() { curl -fsSL --proto '=https' --proto-redir '=https' --retry 2 "$@"; }
number() { printf '%s\n' "$1" | grep -E '^[0-9]{1,5}\.[0-9]{1,5}\.[0-9]{1,5}(-preview\.[0-9]{1,9})?$'; }
sum() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -c1-64; }
# Whether version $1 comes before $2. Neither is a preview.
older() { [ "$1" != "$2" ] && [ "$(printf '%s\n' "$1" "$2" | sort -t. -k1,1n -k2,2n -k3,3n | head -n 1)" = "$1" ]; }
# All of it is in here, so that half of this file does nothing.
main() {
  [ $# -le 1 ] || stop "Usage: install.sh [version or --preview]"
  command -v curl >/dev/null || stop "this needs curl."
  case "$(uname -s) $(uname -m)" in
    'Linux x86_64') kind=linux-x86_64 ;;
    'Linux aarch64' | 'Linux arm64') kind=linux-aarch64 ;;
    'Darwin arm64') kind=macos-aarch64 ;;
    # A terminal that runs as on an older Mac says this on a new one too.
    'Darwin x86_64') kind=macos-x86_64; [ "$(sysctl -n sysctl.proc_translated 2>/dev/null)" != 1 ] || kind=macos-aarch64 ;;
    *) stop "there is no oplang for $(uname -s) on $(uname -m). On Windows, run this in WSL." ;;
  esac
  case ${1:-} in
    # That address leads to the newest release, whose number is at its end.
    '') found=$(curl -fsS --proto '=https' -o /dev/null -w '%{redirect_url}' "$from/latest") || stop "GitHub does not answer."; found=${found##*/tag/v} ;;
    --preview) found=$(get "https://api.github.com/repos/labboy0276/OPlang/releases?per_page=5" | sed -n 's/^.*"tag_name": *"v\([^"]*\)".*$/\1/p' | head -n 1) ;;
    *) found=${1#v} ;;
  esac
  version=$(number "$found") || { [ -z "${1:-}" ] || [ "$1" = --preview ] || stop "$1 is not a version, like 0.2.1."; stop "there is no release yet."; }
  # A preview has the number of the release that comes after it. So the newest release can be older.
  case ${1:-},${OPLANG_UPDATES:-} in
    ,*-*) if older "$version" "${OPLANG_UPDATES%%-*}"; then
      echo "You have oplang $OPLANG_UPDATES, a preview that is newer than the newest release. \`oplang update --preview\` gets the newest preview, and \`oplang update $version\` goes back to that release."
      return 0
    fi ;;
  esac
  # From `oplang update`: which one is there now.
  if [ "${OPLANG_UPDATES:-}" = "$version" ]; then
    [ -n "${1:-}" ] && echo "You have oplang $version already." || echo "You have oplang $version already, and it is the newest."
    return 0
  fi
  dir=${OPLANG_DIR:-${HOME:?}/.local/bin}
  if ! mkdir -p "$dir" 2>/dev/null || ! [ -w "$dir" ]; then
    [ -z "${OPLANG_UPDATES:-}" ] || stop "you cannot write in $dir, where this oplang is. Whoever put it there can update it."
    stop "you cannot write in $dir. OPLANG_DIR can name another folder."
  fi
  # `mv` would put it into that folder, and say nothing.
  [ ! -d "$dir/oplang" ] || stop "$dir/oplang is a folder. OPLANG_DIR can name another place for it."
  # Next to where it goes, so that it can take the place of the old one in a single step.
  tmp=$(mktemp -d "$dir/.oplang.XXXXXXXXXX"); trap 'rm -rf "${tmp:?}"' EXIT; trap 'exit 1' HUP INT TERM
  echo "Getting oplang $version for $kind..."
  get -o "$tmp/oplang" "$from/download/v$version/oplang-$kind" || stop "there is no oplang $version for $kind, or it did not get here."
  get -o "$tmp/sums" "$from/download/v$version/SHA256SUMS" || stop "the checksums did not get here."
  want=$(sed -n "s/^\([0-9a-f]\{64\}\)  oplang-$kind\$/\1/p" "$tmp/sums")
  [ -n "$want" ] && [ "$(sum "$tmp/oplang")" = "$want" ] || stop "what got here is not what was put there, so nothing has changed. Try again."
  # A checksum from the same place says nothing about who put both there. GitHub signs what
  # it built and from what, and its own tool can look at that.
  if command -v gh >/dev/null && gh attestation verify --help >/dev/null 2>&1 && gh auth status >/dev/null 2>&1; then
    # Only what is on `main` becomes a release. An older gh cannot ask for that.
    only=; ! gh attestation verify --help 2>/dev/null | grep -q -e --source-ref || only='--source-ref refs/heads/main'
    # shellcheck disable=SC2086
    gh attestation verify "$tmp/oplang" -R labboy0276/OPlang $only --signer-workflow labboy0276/OPlang/.github/workflows/release.yml >/dev/null 2>"$tmp/said" ||
      { cat "$tmp/said" >&2; stop "GitHub does not say that it built this from the code of OPlang, so nothing has changed."; }
    echo "GitHub says that it built this from the code of OPlang."
  fi
  chmod 755 "$tmp/oplang"
  [ "$("$tmp/oplang" version 2>/dev/null)" = "oplang $version" ] || stop "it does not run on this computer, so nothing has changed."
  mv -f "$tmp/oplang" "$dir/oplang"
  echo "oplang $version is in $dir. What is new: $from/tag/v$version"
  [ -z "${OPLANG_UPDATES:-}" ] || return 0
  case ":$PATH:" in
    *":$dir:"*) other=$(command -v oplang || true); [ "$other" = "$dir/oplang" ] || echo "Note: \`oplang\` still runs $other, which comes first in your PATH." ;;
    *) echo "To run it from every folder, add this line to ~/.profile, or ~/.zshrc on a Mac, and open a new terminal: export PATH=\"$dir:\$PATH\"" ;;
  esac
  echo "To begin: oplang new my-site. To take it off again: rm $dir/oplang, and rm -r ~/.local/share/oplang"
}
main "$@"
