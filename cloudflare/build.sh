#!/bin/sh
# Builds the program for the servers of Cloudflare (Linux on x86-64), with
# Docker, from exactly the libraries in Cargo.lock.
set -eu
cd "$(dirname "$0")/.."
mkdir -p cloudflare/build/vendor cloudflare/build/target
cargo vendor --locked --versioned-dirs cloudflare/build/vendor > cloudflare/build/vendor.toml
sed -i.old 's#^directory = .*#directory = "/src/cloudflare/build/vendor"#' cloudflare/build/vendor.toml
docker run --rm -v "$PWD:/src:ro" -v "$PWD/cloudflare/build/target:/target" -w /src rust:1-trixie sh -euc '
  export CARGO_TARGET_DIR=/target
  apt-get -qq update >/dev/null && apt-get -qq install -y gcc-x86-64-linux-gnu libc6-dev-amd64-cross >/dev/null
  rustup -q target add x86_64-unknown-linux-gnu
  export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=x86_64-linux-gnu-gcc CC_x86_64_unknown_linux_gnu=x86_64-linux-gnu-gcc
  cargo --config cloudflare/build/vendor.toml build --locked --offline --release --target x86_64-unknown-linux-gnu -p server'
cp cloudflare/build/target/x86_64-unknown-linux-gnu/release/langrad-market cloudflare/build/langrad-market
file cloudflare/build/langrad-market
