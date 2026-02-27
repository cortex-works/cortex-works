#!/bin/bash

# Startup script for CortexStudio Desktop
cd "$(dirname "$0")"

echo "🚀 Starting CortexStudio Tauri Desktop App..."
./scripts/cleanup.sh
npm install
npm run tauri dev
