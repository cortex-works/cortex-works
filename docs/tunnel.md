# Cloudflare Tunnel Setup

Expose Cortex Studio and Work API through Cloudflare Tunnel.

## Create a remotely-managed tunnel

1. Go to **Cloudflare Zero Trust** dashboard.
2. Navigate to **Networks > Tunnels > Create a tunnel**.
3. Choose **Cloudflared** connector type.
4. Name the tunnel (e.g. `cortex-works`).
5. Copy the tunnel token shown in the dashboard.
6. Add a **public hostname**:
   - **Subdomain + Domain**: e.g. `studio.example.com`
   - **Service**: `http://127.0.0.1:5173` (Cortex Studio)
   - Optionally add another hostname for the Work API: `api.example.com` → `http://127.0.0.1:47474`
7. Save the tunnel.

## Configure locally

```bash
cp .env.tunnel.example .env.tunnel
# Edit .env.tunnel and paste CLOUDFLARE_TUNNEL_TOKEN
```

## Run

```bash
# Start backend services first
./target/release/cortex-db-server &
./target/release/cortex_sync &

# Start the tunnel
scripts/dev/start_cloudflare_tunnel.sh

# Or dry-run to check config
scripts/dev/start_cloudflare_tunnel.sh --dry-run
```

## Quick tunnel (dev only)

For temporary local development, use a quick tunnel that generates a random URL:

```bash
scripts/dev/start_quick_tunnel.sh
```

Quick tunnels are ephemeral and not suitable for production.

## Security

- **Recommend Cloudflare Access** before exposing the Work API publicly.
- Set `CORTEX_TUNNEL_REQUIRE_ACCESS=true` (default) as a reminder.
- Never commit `.env.tunnel` — it contains your tunnel token.
- The gRPC endpoint (`CORTEX_DB_GRPC_ADDR`) is not exposed through the tunnel by default.

## Environment variables

| Variable | Default | Description |
|---|---|---|
| `CLOUDFLARE_TUNNEL_TOKEN` | *(required)* | Token from Cloudflare dashboard |
| `CLOUDFLARED_BIN` | `cloudflared` | Path to cloudflared binary |
| `CORTEX_TUNNEL_MODE` | `token` | Tunnel mode (`token` for remote-managed) |
| `CORTEX_STUDIO_URL` | `http://127.0.0.1:5173` | Studio dev server URL |
| `CORTEX_WORK_API_URL` | `http://127.0.0.1:47474` | Work REST API URL |
| `CORTEX_DB_GRPC_ADDR` | `127.0.0.1:47477` | gRPC server address |
| `CORTEX_TUNNEL_HOSTNAME` | *(optional)* | Override hostname |
| `CORTEX_TUNNEL_LOG_DIR` | `/tmp` | Log directory |
| `CORTEX_TUNNEL_LOG_LEVEL` | `info` | cloudflared log level |
| `CORTEX_TUNNEL_REQUIRE_ACCESS` | `true` | Show Access warning |
