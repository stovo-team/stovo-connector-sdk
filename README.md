# Stovo Connector SDK (Rust)

Rust SDK and protocol host for out-of-process Stovo Insight connectors. The SDK keeps the existing HTTP/JSON v1 wire contract so Rust services can replace the former Python host without changing Insight clients.

## Build and test

```sh
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

## Connector host

Run `stovo-connector host --manifest connectors.json --listen 0.0.0.0:8080`. The JSON manifest maps connector kinds to isolated HTTP services:

```json
{
  "connectors": {
    "calendar": "http://calendar-connector:8081",
    "jira": "http://jira-connector:8082"
  }
}
```

Set `CONNECTOR_AUTH_TOKEN` to require bearer auth. `POST /connectors/reload` rereads the manifest; built-in connector kinds cannot be replaced. The host also supports Unix-domain sockets with `--uds /run/stovo/connectors.sock`. It routes connector calls over HTTP/JSON and does not load plugin source code into its process.

The stable connector routes are `/scopes`, `/backfill/begin`, `/backfill/continue`, `/events`, `/changes`, `/resources/{id}/snapshot`, `/authorization:check`, and `/citations:resolve`. Use `/connectors/{kind}/...` or root routes with `X-Connector-Kind`. `/health` and authenticated `/connectors` remain available.

## CLI

- `stovo-connector test <url> [--kind <kind>]` validates the scopes, backfill, and events response shapes.
- `stovo-connector init <kind>` creates a Rust project scaffold.
- `stovo-connector host --manifest <path>` starts the routing host.

Connector implementations use the `Connector` async trait and `ConnectorHost` from this crate. See `examples/minimal_connector.rs` for the protocol fixture.

## Compatibility

This is the Rust 0.2 SDK. Existing Python connector projects must be migrated to Rust or exposed as separately managed HTTP services before removing their Python runtime. The host itself remains language-neutral at the process boundary.

## License

Apache-2.0
