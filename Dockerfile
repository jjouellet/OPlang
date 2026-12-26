# The OPlang toolchain: the compiler, plus the Rust it builds programs with.
# compiler/app.profdata only fits this version: after changing it, run bench/record.sh.
FROM rust:1.100.1-slim-bookworm@sha256:47145dcd375f5f2a29b245a79009b5a341c6001cf42e9bff5f5e5ab9f4abf16a AS rust

FROM rust AS oplang
WORKDIR /src
COPY runtime runtime
COPY compiler compiler
COPY examples/notes examples/notes
COPY tests/cases.opl tests/cases.opl
COPY GUIDE.md .
RUN cargo install --quiet --locked --path compiler \
 && oplang check examples/notes \
 && cd runtime && cargo fetch --quiet --locked \
 && rm -rf /src/compiler/target && chmod -R a+rwX /usr/local/cargo \
 && mkdir -m 1777 /build
# Where ./oplang keeps what it builds, for every user of this computer: the volume oplang-build.
WORKDIR /work
ENTRYPOINT ["oplang"]

# Adds what the tests, the benchmark and the recording need. These come first,
# so a change to the compiler does not install them again.
FROM rust AS tools
RUN apt-get update -qq && apt-get install -y -qq wrk python3 postgresql-client curl openssh-client >/dev/null \
 && rustup component add llvm-tools clippy 2>/dev/null
FROM tools AS dev
COPY --from=oplang /usr/local/cargo /usr/local/cargo
WORKDIR /work
