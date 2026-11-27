#!/usr/bin/env bash
# Rebuilds the program binaries in this folder from their published crates.
# Needs the Solana CLI, for `cargo build-sbf`.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# build <crate> <version> <binary name>
build() {
  curl -sSfL "https://crates.io/api/v1/crates/$1/$2/download" | tar -xz -C "$work"
  cargo build-sbf --manifest-path "$work/$1-$2/Cargo.toml"
  cp "$work/$1-$2/target/deploy/$3.so" "$here/$3.so"
}

build spl-token-2022 10.0.0 spl_token_2022
build spl-record 0.4.0 spl_record
