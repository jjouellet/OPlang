#!/bin/bash
# The steps of .github/workflows/release.yml, which puts out what people install.
# Usage: release.sh number repairs|new|preview [number of this run]   which version comes next
#        release.sh image VERSION          builds the toolchain for this kind of processor, and puts it there
#        release.sh join VERSION           makes one of both kinds, and says its name
#        release.sh linux VERSION TO       builds the files for Linux, in the folder TO
#        release.sh mac VERSION TO         builds the files for a Mac, on one
#        release.sh public                 whether everyone gets to the toolchain
#        release.sh publish VERSION FROM   puts out all files that are in the folder FROM
set -euo pipefail
registry=${REGISTRY:-ghcr.io/labboy0276/oplang}
last() { git tag --list | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | sort -V | tail -n 1 || true; }
# GitHub's storage sometimes says that it does not have what it was given a moment ago
# ("unknown blob"), and Docker gives up at that. Whoever asks again only sends the rest.
again() {
  local wait
  for wait in 10 20 40 80; do
    if "$@"; then return; fi
    echo "Once more in $wait seconds: $*" >&2; sleep $wait
  done
  "$@"
}
case $1 in
  number)
    now=$(last); IFS=. read -r a b c <<<"${now#v}"
    case $2 in
      repairs | preview) [ -n "$now" ] && next=$a.$b.$((c + 1)) || next=0.1.0 ;;
      new) [ -n "$now" ] && next=$a.$((b + 1)).0 || next=0.1.0 ;;
      *) exit 2 ;;
    esac
    [ "$2" != preview ] || next=$next-preview.$3
    echo "$next"
    ;;
  image)
    kind=$(docker version -f '{{.Server.Arch}}')
    for stage in oplang both; do
      to=$registry; [ $stage = oplang ] || to=$registry-both
      docker build -q --target $stage -t "$to:$2-$kind" . >&2
      again docker push -q "$to:$2-$kind" >&2
    done
    ;;
  join)
    for each in image both; do
      to=$registry; [ $each = image ] || to=$registry-both
      again docker buildx imagetools create -t "$to:$2" "$to:$2-amd64" "$to:$2-arm64" >&2
      digest=$(again docker buildx imagetools inspect "$to:$2" --format '{{.Manifest.Digest}}')
      [[ $digest =~ ^sha256:[0-9a-f]{64}$ ]] || { echo "No digest for $to:$2" >&2; exit 1; }
      echo "$each=$to@$digest"
    done
    ;;
  # Both name the exact toolchain that the file will take: OPLANG_IMAGE and OPLANG_IMAGE_BOTH.
  linux)
    docker build -q --target files --output "$3" --build-arg OPLANG_VERSION="$2" --build-arg OPLANG_IMAGE="${OPLANG_IMAGE:?}" --build-arg OPLANG_IMAGE_BOTH="${OPLANG_IMAGE_BOTH:?}" .
    ;;
  mac)
    : "${OPLANG_IMAGE:?}" "${OPLANG_IMAGE_BOTH:?}"; mkdir -p "$3"
    rust=$(sed -n 's/^FROM rust:\([0-9.]*\)-.* AS rust$/\1/p' Dockerfile)
    rustup toolchain install "$rust" --profile minimal --target x86_64-apple-darwin,aarch64-apple-darwin
    for kind in x86_64 aarch64; do
      OPLANG_VERSION=$2 cargo "+$rust" build --release --locked --manifest-path compiler/Cargo.toml --features alone --target $kind-apple-darwin
      cp compiler/target/$kind-apple-darwin/release/oplang "$3/oplang-macos-$kind"
    done
    ;;
  public)
    # As someone who has not signed in.
    for each in "${OPLANG_IMAGE:?}" "${OPLANG_IMAGE_BOTH:?}"; do
      DOCKER_CONFIG=$(mktemp -d) docker buildx imagetools inspect "$each" >/dev/null || {
        name=${each%@*}
        echo "::error::Nobody can get ${name} yet. Once, make it public: https://github.com/users/labboy0276/packages/container/${name##*/}/settings, at the end of that page. Then run what failed again." >&2
        exit 1
      }
    done
    ;;
  publish)
    now=$(last) more=()
    case $2 in *-preview.*) more+=(--prerelease) ;; esac
    # Since the last release, and not since the last preview.
    [ -z "$now" ] || more+=(--notes-start-tag "$now")
    # When this step runs again, a part of it can be there already. Until all files are there, it is
    # a draft that nobody else sees, and begins anew. What is out does not change any more.
    draft=$(gh release view "v$2" --json isDraft --jq .isDraft 2>/dev/null) || draft=
    if [ "$draft" = false ]; then
      gh release download "v$2" --pattern SHA256SUMS --output - | cmp - "$3/SHA256SUMS" >&2 || {
        echo "::error::Version $2 is out already, with other files than these. What is out never changes, so this needs a new version." >&2
        exit 1
      }
    else
      [ -z "$draft" ] || gh release delete "v$2" --yes
      gh release create "v$2" "$3"/* --target "$GITHUB_SHA" --title "OPlang $2" --generate-notes ${more[@]+"${more[@]}"}
    fi
    # Only the newest previews stay.
    gh release list --limit 100 --json tagName,isPrerelease,createdAt --jq 'map(select(.isPrerelease)) | sort_by(.createdAt) | reverse | .[5:][].tagName' |
      while read -r old; do gh release delete "$old" --cleanup-tag --yes </dev/null; done
    ;;
  *) sed -n 's/^# Usage: /Usage: /p; s/^#  /  /p' "$0" >&2; exit 2 ;;
esac
