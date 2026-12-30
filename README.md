# grok-nextcloud

Open-source Rust [Streamable HTTP MCP](https://modelcontextprotocol.io/specification/2025-03-26/basic/transports) server that connects Grok Bot (and other MCP clients) to a **self-hosted Nextcloud** instance over Tailscale or local HTTP.

- Zero telemetry and no third-party cloud relay
- Nextcloud App Password auth (HTTP Basic)
- MCP bearer token on `/mcp`
- Optional read-only mode and path allowlists
- Files, search, shares, notes, calendars, and contacts

This project sits next to [`grok-edge-mcp-bridge`](https://github.com/trekkie-ninja/grok-edge-mcp-bridge): that connector drives attached Edge tabs; this one talks to your Nextcloud.

## Requirements

- Rust 1.83+
- A Nextcloud server you control
- Optional: Tailscale, if Grok Bot reaches this machine over your tailnet

## Install

```bash
git clone https://github.com/trekkie-ninja/grok-nextcloud.git
cd grok-nextcloud
cargo build --release
```

The binary is `target/release/grok-nextcloud`.

## Create a Nextcloud App Password

1. Sign in to Nextcloud.
2. Open **Personal settings → Security**.
3. Under **Devices & sessions**, create a new app password named `grok-nextcloud`.
4. Copy the generated password. Nextcloud shows it only once.

Use that app password instead of your login password, especially when 2FA is enabled.

## Configure

Interactive setup:

```bash
./target/release/grok-nextcloud init
```

Or write the same values from the environment:

```bash
export NEXTCLOUD_URL=https://cloud.example.com
export NEXTCLOUD_USERNAME=alice
export NEXTCLOUD_APP_PASSWORD=xxxxx-xxxxx-xxxxx-xxxxx-xxxxx
./target/release/grok-nextcloud init
```

Config lives in the OS config directory:

| OS | Path |
| --- | --- |
| Linux | `~/.config/grok-nextcloud/` |
| macOS | `~/Library/Application Support/grok-nextcloud/` |
| Windows | `%APPDATA%\grok-nextcloud\` |

Override the directory with `GROK_NEXTCLOUD_HOME`. On Unix the config file and MCP token are stored with `0600` permissions.

Environment variables override the config file:

- `NEXTCLOUD_URL`
- `NEXTCLOUD_USERNAME`
- `NEXTCLOUD_APP_PASSWORD`
- `GROK_NEXTCLOUD_MCP_TOKEN`
- `GROK_NEXTCLOUD_READ_ONLY`
- `GROK_NEXTCLOUD_ALLOW_PATH` (comma-separated prefixes)

App passwords and MCP tokens are never written to logs.

## Check the Nextcloud connection

```bash
./target/release/grok-nextcloud check
```

This prints the server version, user display name, and quota.

## Run the MCP server

```bash
./target/release/grok-nextcloud serve
```

Defaults:

- Bind: `127.0.0.1:17375`
- MCP endpoint: `http://127.0.0.1:17375/mcp`
- Health: `http://127.0.0.1:17375/health`

Useful flags:

```bash
grok-nextcloud serve --bind 127.0.0.1 --port 17375
grok-nextcloud serve --read-only
grok-nextcloud serve --allow-path Documents --allow-path Notes
```

Print the MCP bearer token (generated on first run if `GROK_NEXTCLOUD_MCP_TOKEN` is unset):

```bash
grok-nextcloud token
```

Every `/mcp` request must send:

```http
Authorization: Bearer <mcp token>
```

## Tailscale

Keep the server on localhost and publish it on your tailnet:

```bash
grok-nextcloud serve --bind 127.0.0.1 --port 17375
tailscale serve --bg http://127.0.0.1:17375
```

Then point the MCP client at `https://<machine>.<tailnet>.ts.net/mcp` and send the same bearer token. Restrict MagicDNS access with Tailscale ACLs so only your devices can reach the node.

You can also bind directly to a Tailscale IPv4 address:

```bash
grok-nextcloud serve --bind 100.x.y.z --port 17375
```

## Connect Grok Bot

In Grok Bot, add a custom HTTP MCP connector:

- URL: `http://127.0.0.1:17375/mcp` locally, or the Tailscale URL above
- Header: `Authorization: Bearer <token from grok-nextcloud token>`

The server speaks MCP `2025-03-26` Streamable HTTP JSON-RPC: `initialize`, `notifications/initialized`, `tools/list`, `tools/call`, and `ping`.

Example client config:

```json
{
  "mcpServers": {
    "nextcloud": {
      "url": "http://127.0.0.1:17375/mcp",
      "headers": {
        "Authorization": "Bearer <mcp token>"
      }
    }
  }
}
```

## Tools

| Tool | Mode | Purpose |
| --- | --- | --- |
| `list_files` | read | List a folder |
| `get_file_info` | read | WebDAV metadata |
| `read_text_file` | read | Read UTF-8 text with a size cap |
| `download_file_base64` | read | Download bytes as base64 + MIME type |
| `upload_file` | mutate | Upload text or base64; `overwrite` defaults to false |
| `create_folder` | mutate | Create a folder, optionally recursive |
| `move_file` | mutate | Move or rename |
| `delete_file` | mutate | Delete a file or folder |
| `search_files` | read | Search by filename |
| `server_status` | read | Version, display name, quota |
| `unified_search` | read | Nextcloud unified search |
| `list_shares` | read | List shares |
| `create_share` | mutate | Public link, read-only by default |
| `delete_share` | mutate | Delete a share |
| `list_notes` / `get_note` | read | Notes app |
| `create_note` / `update_note` / `delete_note` | mutate | Notes app |
| `list_calendars` / `list_events` | read | CalDAV |
| `list_addressbooks` / `search_contacts` | read | CardDAV |

If the Notes, Calendar, or Contacts app is missing, the matching tools return a clear error instead of a raw 404.

## Guardrails

- `--read-only` or `GROK_NEXTCLOUD_READ_ONLY=true` blocks every mutating tool.
- Paths are normalized and rejected if they contain `..`, null bytes, or backslashes.
- `--allow-path` restricts tools to one or more prefixes under the user's files root.

## systemd user service

Copy [`systemd/grok-nextcloud.service`](systemd/grok-nextcloud.service) to `~/.config/systemd/user/grok-nextcloud.service`, adjust `ExecStart` if the binary is not in `~/.cargo/bin`, then:

```bash
systemctl --user daemon-reload
systemctl --user enable --now grok-nextcloud.service
```

## Docker

```bash
docker build -t grok-nextcloud .
docker run --rm -p 17375:17375 \
  -e NEXTCLOUD_URL=http://host.docker.internal:8080 \
  -e NEXTCLOUD_USERNAME=alice \
  -e NEXTCLOUD_APP_PASSWORD=... \
  -e GROK_NEXTCLOUD_MCP_TOKEN=... \
  grok-nextcloud
```

The image binds `0.0.0.0` inside the container so the published port works. Keep the host publish on localhost or Tailscale.

## Development

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
```

CI runs those commands on Ubuntu, macOS, and Windows.

## Releases

[`googleapis/release-please-action`](https://github.com/googleapis/release-please-action) opens a release pull request from Conventional Commits on `main`. Merging that pull request updates `CHANGELOG.md` and `Cargo.toml`, tags the version, and publishes a GitHub Release. The same workflow then builds `grok-nextcloud` for the Linux, macOS, and Windows runner architectures and attaches the archives. Those binary jobs run when release-please reports `release_created`, because a release created with the default `GITHUB_TOKEN` does not start a separate `release: published` workflow.

The current version baseline is `0.1.0`, matching `Cargo.toml`. Configuration lives in `release-please-config.json` and `.release-please-manifest.json`.

### Repository settings the owner must enable

1. Turn on **Allow GitHub Actions to create and approve pull requests**.
   - Organization: **Settings → Actions → General → Workflow permissions**
   - Repository: **Settings → Actions → General → Workflow permissions**
   If the organization setting is off, the repository cannot override it. Without this, release-please cannot open the release pull request.

2. Optional, recommended: create a GitHub App with **Contents: Read and write**, **Pull requests: Read and write**, and **Issues: Read and write**, install it on `grok-nextcloud`, and store its credentials as the Actions secrets `RELEASE_APP_ID` and `RELEASE_APP_PRIVATE_KEY`.
   When both secrets exist, the release workflow mints an installation token with `actions/create-github-app-token` and passes it to release-please. Release pull requests opened with that token trigger CI, CodeQL, and the security audit. If either secret is missing, the workflow falls back to `GITHUB_TOKEN`. Release pull requests opened with the default `GITHUB_TOKEN` do **not** trigger those workflows.

## License

MIT. See [LICENSE](LICENSE).
