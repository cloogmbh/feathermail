use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use tokio::net::TcpListener;

use crate::api::{self, AppState};
use crate::relay::RelayConfig;
use crate::smtp;
use crate::store::Store;
use crate::tls;

pub struct ServeConfig {
    pub smtp: String,
    pub http: String,
    pub max: usize,
    pub storage: Option<PathBuf>,
    pub max_size: usize,
    pub tls: bool,
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
    pub relay: Option<RelayConfig>,
    pub hostname: String,
    pub quiet: bool,
}

fn display_host(addr: SocketAddr) -> String {
    if addr.ip().is_unspecified() {
        format!("localhost:{}", addr.port())
    } else {
        addr.to_string()
    }
}

pub async fn run(config: ServeConfig) -> Result<(), String> {
    let tls = if config.tls || config.tls_cert.is_some() {
        Some(tls::server_config(
            config.tls_cert.as_deref(),
            config.tls_key.as_deref(),
        )?)
    } else {
        None
    };
    let store = Store::open(config.max, config.storage.clone())
        .await
        .map_err(|e| format!("cannot open storage: {e}"))?;
    let smtp_listener = TcpListener::bind(&config.smtp)
        .await
        .map_err(|e| format!("cannot bind SMTP to {}: {e}", config.smtp))?;
    let http_listener = TcpListener::bind(&config.http)
        .await
        .map_err(|e| format!("cannot bind HTTP to {}: {e}", config.http))?;
    let smtp_addr = smtp_listener.local_addr().map_err(|e| e.to_string())?;
    let http_addr = http_listener.local_addr().map_err(|e| e.to_string())?;

    crate::say!("feathermail {}", env!("CARGO_PKG_VERSION"));
    crate::say!(
        "  SMTP  {}{}",
        smtp_addr,
        if tls.is_some() { " (STARTTLS)" } else { "" }
    );
    crate::say!("  Web   http://{}", display_host(http_addr));
    crate::say!("  MCP   http://{}/mcp", display_host(http_addr));
    let storage = match &config.storage {
        Some(dir) => format!("{} (max {})", dir.display(), config.max),
        None => format!("memory (max {})", config.max),
    };
    crate::say!("  Store {storage}");

    let smtp_config = Arc::new(smtp::Config {
        hostname: config.hostname,
        max_size: config.max_size,
        tls,
        quiet: config.quiet,
    });
    tokio::spawn(smtp::serve(smtp_listener, store.clone(), smtp_config));

    let state = Arc::new(AppState {
        store,
        relay: config.relay,
        started: Instant::now(),
        quiet: config.quiet,
        smtp_port: smtp_addr.port(),
        max_size: config.max_size,
        loopback_only: http_addr.ip().is_loopback(),
    });
    let app = api::router(state);
    tokio::select! {
        result = axum::serve(http_listener, app) => result.map_err(|e| format!("http server failed: {e}")),
        () = shutdown_signal() => Ok(()),
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}
