#!/bin/bash
# Puts Docker on the Mac of GitHub, for .github/workflows/tests.yml. Homebrew has nothing
# ready-made for that kind of Mac any more, and takes a quarter of an hour to build these.
# To take a newer one: its version, and its checksum with `shasum -a 256`.
set -eu
lima=2.3.2 colima=0.10.3 docker=29.10.2 buildx=0.39.1
dir=$HOME/.oplang-mac; mkdir -p "$dir/bin" "$HOME/.docker/cli-plugins"
get() { # checksum, address, file
  curl -fsSL --proto '=https' --retry 3 -o "$3" "$2"
  echo "$1  $3" | shasum -a 256 -c - >/dev/null || { echo "error: $2 is not what it was." >&2; exit 1; }
}
get ee8fdd7001c04ae27056b212cef451a5453fa9533858a2d74773dc8a179f9f6f "https://github.com/lima-vm/lima/releases/download/v$lima/lima-$lima-Darwin-x86_64.tar.gz" "$dir/lima.tar.gz"
get 3082737fe8a98afda11cba7d9a20b6e56fe80c6153464beda04bec630758770b "https://github.com/abiosoft/colima/releases/download/v$colima/colima-Darwin-x86_64" "$dir/bin/colima"
get 9c6e016313cca6e838e902a8506e3da2aed0ebcbe0f1d40ca483e65e5523a14d "https://download.docker.com/mac/static/stable/x86_64/docker-$docker.tgz" "$dir/docker.tgz"
get 52f6c18ba57d1d103aaaecd9c38087af124909c83aa8aa66fd6f130fc6c0619d "https://github.com/docker/buildx/releases/download/v$buildx/buildx-v$buildx.darwin-amd64" "$HOME/.docker/cli-plugins/docker-buildx"
tar -xzf "$dir/lima.tar.gz" -C "$dir"
tar -xzf "$dir/docker.tgz" -C "$dir/bin" --strip-components 1 docker/docker
chmod 755 "$dir/bin/colima" "$HOME/.docker/cli-plugins/docker-buildx"
echo "$dir/bin" >>"$GITHUB_PATH"
