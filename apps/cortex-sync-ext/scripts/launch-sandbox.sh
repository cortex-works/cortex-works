#!/bin/bash

# Configuration
# Resolving the Antigravity executable path (MacOS specific)
EXECUTABLE="/Applications/Antigravity.app/Contents/MacOS/Electron"
if [ ! -f "$EXECUTABLE" ]; then
    echo "Error: Antigravity executable not found at $EXECUTABLE"
    exit 1
fi

# We use the parent directory of this script as the extension path
SCRIPT_DIR="$( cd "$( dirname "${BASH_SOURCE[0]}" )" &> /dev/null && pwd )"
EXTENSION_DIR="$(dirname "$SCRIPT_DIR")"

# Temporary user data directory for the sandbox
TMP_DIR="/tmp/target-ide-sandbox"
mkdir -p "$TMP_DIR"

echo "Launching Sandbox IDE..."
echo "Extension Path: $EXTENSION_DIR"
echo "User Data Dir: $TMP_DIR"

# Launch in the background, redirecting output to sandbox-output.log
"$EXECUTABLE" --extensionDevelopmentPath="$EXTENSION_DIR" --user-data-dir="$TMP_DIR" > "$EXTENSION_DIR/sandbox-output.log" 2>&1 &
PID=$!
echo $PID > "$EXTENSION_DIR/sandbox.pid"

echo "Sandbox launched with PID $PID"
echo "Monitoring logs at: $EXTENSION_DIR/sandbox-output.log"
