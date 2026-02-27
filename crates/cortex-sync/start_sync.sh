#!/bin/bash

# Startup script for CortexSync Daemon
cd "$(dirname "$0")"

echo "🚀 Starting CortexSync Daemon..."
export RUST_LOG=info
cargo run --release
