# The OPlang toolchain: the compiler, plus the Rust it builds programs with.
# compiler/app.profdata only fits this version: after changing it, run bench/record.sh.
FROM rust:1.100.1-slim-bookworm AS oplang
WORKDIR /src
COPY runtime runtime
COPY compiler compiler
COPY examples/notes examples/notes
COPY tests/cases.opl tests/cases.opl
COPY GUIDE.md .
RUN cargo install --quiet --locked --path compiler \
 && oplang check examples/notes \
 && cd runtime && cargo fetch --quiet \
 && rm -rf /src/compiler/target && chmod -R a+rwX /usr/local/cargo
WORKDIR /work
ENTRYPOINT ["oplang"]

# Adds what the tests, the benchmark and the recording need.
FROM oplang AS dev
RUN apt-get update -qq && apt-get install -y -qq wrk python3 postgresql-client curl >/dev/null \
 && rustup component add llvm-tools 2>/dev/null
ENTRYPOINT []
