# The image of `make linux`: the single recipe for building and testing kablo
# on Linux.
#
# The base tag's major.minor MUST match the local rustc — `make linux`
# compares the two first and fails red on a mismatch: two compilers' clippy
# are two different gates (Homebrew's rustc is not pinned; after `brew
# upgrade` this line is updated too). The Makefile reads the tag from here;
# the version lives only on this line.
FROM rust:1.99-bookworm

# `file` reports whether the release binary is statically linked; `ps` is
# what the session tests use to find the processes of their own sessions.
# Both musl targets: the shipped Linux binaries are static so they open on
# servers with an older glibc, and `make dist` builds the two in one container
# of the machine's own architecture — the other one is cross-built there,
# linked by the toolchain's rust-lld (tools/dist.sh), never under emulation.
RUN apt-get update \
    && apt-get install -y --no-install-recommends file procps \
    && rm -rf /var/lib/apt/lists/* \
    && rustup component add clippy \
    && rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl

# The gnu target's binaries (`make linux`'s tests and lints) are linked by the toolchain's own lld
# instead of GNU ld: rustc's default on x86_64 Linux since 1.90, not yet on aarch64, where relinking
# the tests after an edit of the bottom crate took 6.1 s with GNU ld and 3.8 s with lld. The musl
# binaries `make dist` ships are not touched (this is the gnu target's setting alone).
RUN arch=$(uname -m) \
    && printf '[target.%s-unknown-linux-gnu]\nrustflags = ["-Clink-arg=-fuse-ld=lld", "-Clink-arg=-B%s/lib/rustlib/%s-unknown-linux-gnu/bin/gcc-ld"]\n' \
        "$arch" "$(rustc --print sysroot)" "$arch" >>"$CARGO_HOME/config.toml"

WORKDIR /w
