# The OPlang toolchain: the compiler, plus the Rust it builds programs with.
FROM rust:1-slim-bookworm AS oplang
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

# Adds what the tests and the benchmark need.
FROM oplang AS dev
RUN apt-get update -qq && apt-get install -y -qq wrk python3 postgresql-client curl >/dev/null
ENTRYPOINT []
