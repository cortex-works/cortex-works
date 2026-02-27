#!/bin/bash

SCRIPT_DIR="$( cd "$( dirname "${BASH_SOURCE[0]}" )" &> /dev/null && pwd )"
EXTENSION_DIR="$(dirname "$SCRIPT_DIR")"
PID_FILE="$EXTENSION_DIR/sandbox.pid"

if [ -f "$PID_FILE" ]; then
    PID=$(cat "$PID_FILE")
    echo "Found sandbox.pid with PID $PID"
    
    # Check if process is running before killing
    if ps -p $PID > /dev/null
    then
       echo "Killing sandbox process $PID..."
       kill -9 $PID
       echo "Sandbox killed successfully."
    else
       echo "Process $PID is not running. It may have already closed."
    fi
    
    rm "$PID_FILE"
else
    echo "No sandbox.pid found. Attempting to find Electron processes associated with sandbox..."
    
    # Fallback: kill by finding the process with the sandbox data dir
    PIDS=$(ps aux | grep "[E]lectron.*--user-data-dir=/tmp/target-ide-sandbox" | awk '{print $2}')
    
    if [ -z "$PIDS" ]; then
        echo "No running sandbox instances found."
    else
        echo "Killing orphaned sandbox instances: $PIDS"
        kill -9 $PIDS
        echo "Sandbox instances killed."
    fi
fi
