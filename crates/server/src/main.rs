//! The server binary, `glossdb`: open the lake, serve the interfaces.

#![warn(clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::Arc;

use glossdb_core::{Config, Lake};
use glossdb_server::{CallLog, router};

const USAGE: &str = "usage: glossdb --workspace <dir> [--addr <ip:port>] [--row-cap <n>] [--memory-limit <megabytes>] [--skills <dir>]... | glossdb --version | glossdb --help
--workspace is the directory that holds the lake's catalog (catalog.ducklake), its files (warehouse/) and the record of every call (calls.jsonl); all are created if missing.
--addr, --row-cap and --memory-limit also read GLOSSDB_ADDR, GLOSSDB_ROW_CAP and GLOSSDB_MEMORY_LIMIT, the flag winning.
--skills names a folder of skills served to agents beside the server's own: one folder per skill, each with its SKILL.md. It may be given more than once; GLOSSDB_SKILLS names such folders too, comma-separated.
GLOSSDB_INSECURE_OPEN=true serves the interfaces without sign-in. A caller is recorded under the name it sends in the header x-glossdb-actor, else as insecure_dev_mode; nothing is verified. This build has no other arrangement.
GLOSSDB_ALLOWED_HOSTS names the hosts the agent interface answers, comma-separated; unset, loopback only.";

struct Flags {
    workspace: PathBuf,
    addr: String,
    row_cap: Option<usize>,
    memory_limit_mb: Option<u64>,
    skills: Vec<PathBuf>,
}

fn flags() -> Result<Flags, String> {
    let mut workspace = None;
    let mut addr = std::env::var("GLOSSDB_ADDR").ok();
    let mut row_cap = std::env::var("GLOSSDB_ROW_CAP").ok();
    let mut memory = std::env::var("GLOSSDB_MEMORY_LIMIT").ok();
    let mut skills: Vec<PathBuf> = std::env::var("GLOSSDB_SKILLS")
        .map(|folders| {
            folders
                .split(',')
                .map(str::trim)
                .filter(|f| !f.is_empty())
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default();
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{flag} takes a value"));
        match flag.as_str() {
            "--workspace" => workspace = Some(PathBuf::from(value()?)),
            "--addr" => addr = Some(value()?),
            "--row-cap" => row_cap = Some(value()?),
            "--memory-limit" => memory = Some(value()?),
            "--skills" => skills.push(PathBuf::from(value()?)),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(Flags {
        workspace: workspace.ok_or("--workspace is required")?,
        addr: addr.unwrap_or_else(|| "127.0.0.1:8080".to_string()),
        row_cap: row_cap
            .map(|n| {
                n.parse()
                    .map_err(|_| format!("--row-cap is a number, not `{n}`"))
            })
            .transpose()?,
        memory_limit_mb: memory
            .map(|n| {
                n.parse()
                    .map_err(|_| format!("--memory-limit is megabytes, not `{n}`"))
            })
            .transpose()?,
        skills,
    })
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--version") => {
            println!("glossdb {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Some("--help" | "-h") => {
            println!("{USAGE}");
            return;
        }
        _ => {}
    }
    let flags = match flags() {
        Ok(flags) => flags,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            std::process::exit(2);
        }
    };
    if let Err(e) = serve(flags) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

#[tokio::main]
async fn serve(flags: Flags) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("GLOSSDB_LOG")
                .unwrap_or_else(|_| "info".into()),
        )
        .init();
    if std::env::var("GLOSSDB_INSECURE_OPEN").as_deref() != Ok("true") {
        return Err(
            "this build serves the interfaces open only: set GLOSSDB_INSECURE_OPEN=true. \
             It has no sign-in."
                .into(),
        );
    }
    tracing::warn!("GLOSSDB_INSECURE_OPEN: the interfaces are open, nobody is verified");
    std::fs::create_dir_all(&flags.workspace)?;
    let mut config = Config::directory(&flags.workspace);
    if let Some(cap) = flags.row_cap {
        config.row_cap = cap;
    }
    config.engine.memory_limit_mb = flags.memory_limit_mb;
    let lake = Arc::new(Lake::open(config).await?);
    let log = Arc::new(CallLog::open(&flags.workspace)?);
    let allowed_hosts = std::env::var("GLOSSDB_ALLOWED_HOSTS").ok().map(|hosts| {
        hosts
            .split(',')
            .map(|h| h.trim().to_string())
            .filter(|h| !h.is_empty())
            .collect()
    });
    let laid_out = std::env::temp_dir()
        .join("glossdb")
        .join(format!("skills-{}", std::process::id()));
    let skills = Arc::new(glossdb_server::skills::catalog(&laid_out, &flags.skills)?);
    let app = router(Arc::clone(&lake), log, skills, allowed_hosts);
    let listener = tokio::net::TcpListener::bind(&flags.addr).await?;
    tracing::info!(addr = %flags.addr, "glossdb listening: / (schemas), /mcp, /<schema>/mcp, /query, /<schema>/query");
    axum::serve(listener, app)
        .with_graceful_shutdown(asked_to_stop())
        .await?;
    // the calls that run end before the lake is closed
    lake.close().await;
    Ok(())
}

/// Ctrl-C, or the signal a container is stopped with.
async fn asked_to_stop() {
    let interrupt = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut asked) => {
                asked.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = interrupt => {}
        () = terminate => {}
    }
}
