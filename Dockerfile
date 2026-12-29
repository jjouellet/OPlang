# The OPlang toolchain: the compiler, plus the Rust it builds programs with.
# compiler/app.profdata only fits this version: after changing it, run bench/record.sh.
FROM rust:1.100.1-slim-bookworm@sha256:47145dcd375f5f2a29b245a79009b5a341c6001cf42e9bff5f5e5ab9f4abf16a AS rust

FROM rust AS oplang
WORKDIR /src
COPY runtime runtime
COPY compiler compiler
COPY examples/notes examples/notes
COPY tests/cases.opl tests/cases.opl
COPY GUIDE.md BEST_PRACTICES.md LICENSE LICENSE-UNICODE .
RUN cargo install --quiet --locked --path compiler \
 && oplang check examples/notes \
 && cd runtime && cargo fetch --quiet --locked \
 && rm -rf /src/compiler/target && chmod -R a+rwX /usr/local/cargo \
 && mkdir -m 1777 /build
# Where ./oplang keeps what it builds, for every user of this computer: the volume oplang-build.
# Without this, GitHub shows it as a part of what it was made from.
LABEL org.opencontainers.image.source=https://github.com/labboy0276/OPlang org.opencontainers.image.description="What oplang builds programs with"
WORKDIR /work
ENTRYPOINT ["oplang"]

# The file `oplang` that people install, for Linux. Nothing in it needs another file, so it runs on
# every Linux. .github/release.sh says which version it is, and which toolchain it takes.
FROM oplang AS linux
RUN rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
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
# ./oplang only makes this when it is needed.
FROM oplang AS both
RUN set -e; case $(dpkg --print-architecture) in amd64) kind=aarch64 also=arm64 ;; *) kind=x86_64 also=amd64 ;; esac \
 && apt-get update -qq && apt-get install -y -qq --no-install-recommends gcc-$(echo $kind | tr _ -)-linux-gnu libc6-dev-$also-cross >/dev/null \
 && rustup target add $kind-unknown-linux-gnu \
 && printf '[target.%s-unknown-linux-gnu]\nlinker = "%s-linux-gnu-gcc"\n' $kind $kind >>/usr/local/cargo/config.toml

# Adds what the tests, the benchmark and the recording need. These come first,
# so a change to the compiler does not install them again.
FROM rust AS tools
RUN apt-get update -qq && apt-get install -y -qq wrk git python3 postgresql-client mariadb-client curl openssh-client >/dev/null \
 && rustup component add llvm-tools clippy 2>/dev/null
FROM tools AS dev
COPY --from=oplang /usr/local/cargo /usr/local/cargo
WORKDIR /work
