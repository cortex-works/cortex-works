#!/bin/bash

echo "Cleaning up stale services..."

# Kill common ports
PORTS=(1420 5173 47474)
for port in "${PORTS[@]}"; do
  PIDS=$(lsof -t -i:$port 2>/dev/null)
  if [ ! -z "$PIDS" ]; then
    echo "Killing processes on port $port (PIDs: $PIDS)"
    kill -9 $PIDS 2>/dev/null
  fi
done

# Kill duplicate MCP servers
echo "Killing duplicate MCP servers..."
pkill -f "cortexast mcp" 2>/dev/null
pkill -f "cortex-scout-mcp" 2>/dev/null

echo "Done."
