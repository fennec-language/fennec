#!/bin/bash
set -e
cargo build --release --manifest-path trial/micro/Cargo.toml --target-dir target/micro
for turn in 1 2; do ./target/micro/release/micro.exe; done
