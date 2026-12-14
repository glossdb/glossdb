//! The server binary, `glossdb`: open the lake, serve the interfaces.

#![warn(clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glossdb_core::Lake;
use glossdb_engine::Limits;
use glossdb_server::router;

const USAGE: &str = "usage: glossdb --workspace <dir> [--catalog <catalog>] [--addr <ip:port>] [--skills <dir>]... [--extensions <name>,<name>] | --version
--workspace is the directory that holds the lake's files (warehouse/) and, without --catalog, its catalog (catalog.ducklake).
--catalog names the lake's catalog where it is not a file in the workspace, as DuckLake takes it: postgres:dbname=... for several processes on one lake.
--addr and --catalog also read GLOSSDB_ADDR and GLOSSDB_CATALOG, the flag winning.
--skills names a folder of skills served to agents beside the server's own: one folder per skill, each with its SKILL.md. It may be given more than once; GLOSSDB_SKILLS holds the folders comma-separated.
--extensions names the engine's own extensions this deployment has, comma-separated (spatial): installed where they are not and loaded before the first call. GLOSSDB_EXTENSIONS holds the same.
GLOSSDB_INSECURE_OPEN=true serves the interfaces without sign-in. A caller is recorded under the name it sends in the header x-glossdb-actor, unverified.
GLOSSDB_ALLOWED_HOSTS names the hosts the agent interface answers, comma-separated; unset, loopback only.
GLOSSDB_LOG sets what is logged (default info); the log is JSON lines on standard output.";

struct Flags {
    workspace: PathBuf,
    catalog: Option<String>,
    addr: String,
    skills: Vec<PathBuf>,
    extensions: Vec<String>,
}

/// The names of a list given with commas.
fn listed(names: &str) -> Vec<String> {
    names
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(String::from)
        .collect()
}

fn flags() -> Result<Flags, String> {
    let mut workspace = None;
    let mut addr = std::env::var("GLOSSDB_ADDR").ok();
    let mut catalog = std::env::var("GLOSSDB_CATALOG").ok();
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
    let mut extensions = std::env::var("GLOSSDB_EXTENSIONS")
        .map(|names| listed(&names))
        .unwrap_or_default();
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{flag} takes a value"));
        match flag.as_str() {
            "--workspace" => workspace = Some(PathBuf::from(value()?)),
            "--catalog" => catalog = Some(value()?),
            "--addr" => addr = Some(value()?),
            "--skills" => skills.push(PathBuf::from(value()?)),
            "--extensions" => extensions.extend(listed(&value()?)),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    if let Some(name) = extensions
        .iter()
        .find(|n| !n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
    {
        return Err(format!(
            "--extensions takes the names of the engine's extensions, not {name}"
        ));
    }
    Ok(Flags {
        workspace: workspace.ok_or("--workspace is required")?,
        catalog,
        addr: addr.unwrap_or_else(|| "127.0.0.1:8080".to_string()),
        skills,
        extensions,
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
    let catalog = flags.catalog.unwrap_or_else(|| {
        flags
            .workspace
            .join("catalog.ducklake")
            .display()
            .to_string()
    });
    let data_path = format!("{}/", flags.workspace.join("warehouse").display());
    let limits = Limits {
        connections: 64,
        wait: Duration::from_secs(30),
        deadline: Duration::from_secs(600),
        answer_rows: 1000,
        answer_chars: 60_000,
    };
    let lake = Arc::new(Lake::open(&catalog, &data_path, limits, &flags.extensions)?);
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
    let app = router(Arc::clone(&lake), skills, allowed_hosts);
    let listener = tokio::net::TcpListener::bind(&flags.addr).await?;
    tracing::info!(addr = %flags.addr, "glossdb listening: /mcp, /read, /write, /<schema>/ask");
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
