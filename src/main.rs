use std::{collections::HashMap, fs, net::SocketAddr, path::PathBuf};

use clap::{Parser, Subcommand};
use serde::Deserialize;
use stovo_connector_sdk::ConnectorHost;
use tokio::net::TcpListener;

#[derive(Parser)]
#[command(
    name = "stovo-connector",
    version,
    about = "Stovo connector host and protocol checker"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Run the Rust protocol host and route connector kinds to isolated HTTP services.
    Host {
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long, default_value = "0.0.0.0:8080")]
        listen: SocketAddr,
        #[arg(long)]
        uds: Option<PathBuf>,
        #[arg(long, env = "CONNECTOR_AUTH_TOKEN")]
        token: Option<String>,
    },
    /// Validate protocol endpoints against a live connector.
    Test {
        url: String,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long, env = "CONNECTOR_AUTH_TOKEN")]
        token: Option<String>,
    },
    /// Create a Rust connector project skeleton.
    Init {
        name: String,
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
}
#[derive(Deserialize)]
struct Manifest {
    connectors: HashMap<String, String>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    match Cli::parse().command {
        Command::Host {
            manifest,
            listen,
            uds,
            token,
        } => {
            let config: Manifest = serde_json::from_slice(&fs::read(&manifest)?)?;
            let mut builder = ConnectorHost::builder().remote_manifest(manifest.clone());
            if let Some(token) = token {
                builder = builder.token(token);
            }
            for (kind, url) in config.connectors {
                builder = builder.remote_connector(kind, url);
            }
            let host = builder.build()?;
            if let Some(path) = uds {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if path.exists() {
                        fs::remove_file(&path)?;
                    }
                    let listener = tokio::net::UnixListener::bind(&path)?;
                    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
                    host.serve_uds(listener).await?;
                }
                #[cfg(not(unix))]
                return Err("Unix domain sockets are only supported on Unix".into());
            } else {
                host.serve_tcp(TcpListener::bind(listen).await?).await?;
            }
        }
        Command::Test { url, kind, token } => {
            protocol_test(url, kind, token).await?;
        }
        Command::Init { name, output } => {
            scaffold(&name, output)?;
        }
    }
    Ok(())
}

async fn protocol_test(
    url: String,
    kind: Option<String>,
    token: Option<String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let url = url.trim_end_matches('/');
    let base = if url.rsplit('/').next() == Some("connectors") {
        format!(
            "{url}/{}",
            kind.as_deref()
                .ok_or("--kind is required when URL ends at /connectors")?
        )
    } else {
        url.to_owned()
    };
    let client = reqwest::Client::new();
    let mut passed = 0;
    let mut req = client.get(format!("{base}/scopes"));
    if let Some(t) = &token {
        req = req.bearer_auth(t);
    }
    let response = req.send().await?;
    if !response.status().is_success() {
        return Err(format!("GET /scopes returned {}", response.status()).into());
    }
    let body: serde_json::Value = response.json().await?;
    let scopes = body
        .get("scopes")
        .and_then(|v| v.as_array())
        .ok_or("GET /scopes must return {scopes: []}")?;
    println!("[PASS] GET /scopes ({} scopes)", scopes.len());
    passed += 1;
    if let Some(scope) = scopes.first() {
        let tenant = scope["tenant_id"]
            .as_str()
            .ok_or("scope missing tenant_id")?;
        let connection = scope["connection_id"]
            .as_str()
            .ok_or("scope missing connection_id")?;
        let mut req = client
            .get(format!("{base}/backfill/begin?page_size=1"))
            .header("X-Tenant-ID", tenant)
            .header("X-Connection-ID", connection);
        if let Some(t) = &token {
            req = req.bearer_auth(t);
        }
        let response = req.send().await?;
        if !response.status().is_success() {
            return Err(format!("GET /backfill/begin returned {}", response.status()).into());
        }
        let backfill: serde_json::Value = response.json().await?;
        if !backfill
            .get("snapshots")
            .is_some_and(serde_json::Value::is_array)
        {
            return Err("backfill response missing snapshots".into());
        }
        println!("[PASS] GET /backfill/begin");
        passed += 1;
        let cursor = backfill
            .get("fence_cursor")
            .and_then(|v| v.as_str())
            .or_else(|| backfill.get("cursor").and_then(|v| v.as_str()))
            .unwrap_or("");
        let mut req = client
            .get(format!(
                "{base}/events?cursor={}",
                urlencoding::encode(cursor)
            ))
            .header("X-Tenant-ID", tenant)
            .header("X-Connection-ID", connection);
        if let Some(t) = &token {
            req = req.bearer_auth(t);
        }
        let response = req.send().await?;
        if !response.status().is_success() {
            return Err(format!("GET /events returned {}", response.status()).into());
        }
        let events: serde_json::Value = response.json().await?;
        if !events
            .get("events")
            .is_some_and(serde_json::Value::is_array)
            || events.get("cursor").is_none()
        {
            return Err("events response missing events or cursor".into());
        }
        println!("[PASS] GET /events");
        passed += 1;
    }
    println!("Summary: {passed} passed, 0 failed");
    Ok(())
}

fn scaffold(name: &str, output: Option<PathBuf>) -> Result<(), Box<dyn std::error::Error>> {
    let name = name.to_ascii_lowercase().replace('-', "_");
    let root = output.unwrap_or_else(|| PathBuf::from(format!("stovo-connector-{name}")));
    if root.exists() && root.read_dir()?.next().is_some() {
        return Err(format!("directory {} is not empty", root.display()).into());
    }
    fs::create_dir_all(root.join("src"))?;
    fs::write(
        root.join("Cargo.toml"),
        format!(
            "[package]\nname = \"stovo_connector_{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nstovo-connector-sdk = \"0.2\"\ntokio = {{ version = \"1\", features = [\"macros\", \"rt-multi-thread\", \"net\"] }}\n"
        ),
    )?;
    fs::write(
        root.join("src/main.rs"),
        include_str!("../examples/minimal_connector.rs"),
    )?;
    fs::write(
        root.join("README.md"),
        format!(
            "# {name} connector\n\nRust connector project scaffolded for the Stovo Connector Protocol. Implement the `Connector` trait from `stovo-connector-sdk`, add parity fixtures, then expose it through `ConnectorHost`.\n"
        ),
    )?;
    println!("Created {}", root.display());
    Ok(())
}
