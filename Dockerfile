# The OPlang toolchain: the compiler, plus the Rust it builds programs with.
# compiler/app.profdata only fits this version: after changing it, run bench/record.sh.
FROM rust:1.100.1-slim-bookworm@sha256:47145dcd375f5f2a29b245a79009b5a341c6001cf42e9bff5f5e5ab9f4abf16a AS rust

# Everything else of Rust comes from its makers while this is built. The image above has their list
# with a checksum for each part of this version. If they have another list now, it stops here.
FROM rust AS known
RUN printf '%s\n' '#!/bin/sh' 'set -e' \
  'list=$(rustc --print sysroot)/lib/rustlib/multirust-channel-manifest.toml' \
  'cp "$list" /tmp/list' 'rustup "$@"' \
  'cmp /tmp/list "$list" || { echo "The parts of this version of Rust are not what they were when its image was made." >&2; exit 1; }' \
  'rm /tmp/list' >/usr/local/bin/more-rust && chmod 755 /usr/local/bin/more-rust

FROM known AS oplang
WORKDIR /src
COPY runtime runtime
COPY compiler compiler
COPY examples/notes examples/notes
COPY tests/cases.opl tests/cases.opl
COPY GUIDE.md BEST_PRACTICES.md MIGRATING.md LICENSE LICENSE-UNICODE .
RUN cargo install --quiet --locked --path compiler \
 && oplang check examples/notes \
 && cd runtime && cargo fetch --quiet --locked \
 && rm -rf /src/compiler/target && chmod -R a+rwX /usr/local/cargo \
 && mkdir -m 1777 /build
# Where ./oplang keeps what it builds, for every user of this computer: a volume oplang-build-... for each folder.
# Without this, GitHub shows it as a part of what it was made from.
LABEL org.opencontainers.image.source=https://github.com/labboy0276/OPlang org.opencontainers.image.description="What oplang builds programs with"
WORKDIR /work
ENTRYPOINT ["oplang"]

# The file `oplang` that people install, for Linux. Nothing in it needs another file, so it runs on
# every Linux. .github/release.sh says which version it is, and which toolchain it takes.
FROM oplang AS linux
RUN more-rust target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
WORKDIR /src
COPY tool tool
COPY deploy deploy
COPY install.sh .
ARG OPLANG_VERSION OPLANG_IMAGE OPLANG_IMAGE_BOTH
RUN set -e; mkdir /out; oplang notices --own /src/compiler >/out/NOTICES.txt; for kind in x86_64 aarch64; do \
   CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld CARGO_PROFILE_RELEASE_STRIP=true \
   cargo build --release --quiet --locked --manifest-path compiler/Cargo.toml --features alone --target $kind-unknown-linux-musl; \
   cp compiler/target/$kind-unknown-linux-musl/release/oplang /out/oplang-linux-$kind; done
FROM scratch AS files
COPY --from=linux /out /

# What it takes to build for servers with the other kind of processor, x86-64 or ARM.
# ./oplang only makes this when it is needed. The two sums are of all packages together that Debian
# sends for it. When there are others, look at which ones before you change a sum.
FROM oplang AS both
RUN set -e; case $(dpkg --print-architecture) in \
   amd64) kind=aarch64 also=arm64 sum=173b0e7fb9bae71b49e83ea889107ae2acc722a0812bb7b2ec82b9a2531cd417 ;; \
   *) kind=x86_64 also=amd64 sum=7d8b422d979b061f558889950a2f435f5fe08d5362dfd6c8931218e979787977 ;; esac; \
 get() { apt-get install -y -qq --no-install-recommends "$@" gcc-$(echo $kind | tr _ -)-linux-gnu libc6-dev-$also-cross >/dev/null; }; \
 apt-get update -qq; get --download-only; cd /var/cache/apt/archives; now=$(sha256sum *.deb | sha256sum | cut -d' ' -f1); \
 [ $now = $sum ] || { sha256sum *.deb; echo "Debian has other packages than before. Together, their sum is $now." >&2; exit 1; }; \
 get --no-download; apt-get clean \
 && more-rust target add $kind-unknown-linux-gnu \
 && printf '[target.%s-unknown-linux-gnu]\nlinker = "%s-linux-gnu-gcc"\n' $kind $kind >>/usr/local/cargo/config.toml

# Adds what the tests, the benchmark and the recording need. These come first,
# so a change to the compiler does not install them again.
FROM known AS tools
RUN apt-get update -qq && apt-get install -y -qq wrk git python3 postgresql-client mariadb-client curl openssh-client >/dev/null \
 && more-rust component add llvm-tools clippy
FROM tools AS dev
COPY --from=oplang /usr/local/cargo /usr/local/cargo
WORKDIR /work
