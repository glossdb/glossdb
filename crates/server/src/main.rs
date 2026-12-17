//! The server binary, `glossdb`: open the lake, serve the interfaces.

#![warn(clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glossdb_core::Lake;
use glossdb_engine::Limits;
use glossdb_server::router;

const USAGE: &str = "usage: glossdb (--workspace <dir> | --init <file.sql>) [--addr <ip:port>] [--skills <dir>]... | --version
--workspace is one directory for a lake on this machine: its files (warehouse/) and its catalog (catalog.ducklake).
--init names a file of DuckDB statements for a deployment: the extensions it loads, its secrets, the lake attached AS lake, and what a call may reach. Each ${NAME} in it is a variable of the environment; the server puts the value there as a SQL string, and stops where one is not set. init.sql in the repository is the one of the image.
--addr and --init also read GLOSSDB_ADDR and GLOSSDB_INIT, the flag winning.
--skills names a folder of skills served to agents beside the server's own: one folder per skill, each with its SKILL.md. It may be given more than once; GLOSSDB_SKILLS holds the folders comma-separated.
GLOSSDB_INSECURE_OPEN=true serves the interfaces without sign-in. A caller is recorded under the name it sends in the header x-glossdb-actor, unverified.
GLOSSDB_ALLOWED_HOSTS names the hosts the agent interface answers, comma-separated; unset, loopback only.
GLOSSDB_LOG sets what is logged (default info); the log is JSON lines on standard output.";

struct Flags {
    start: String,
    /// What of the environment stands in `start`, by name.
    values: Vec<(String, String)>,
    addr: String,
    skills: Vec<PathBuf>,
}

fn flags() -> Result<Flags, String> {
    let mut workspace: Option<PathBuf> = None;
    let mut init: Option<PathBuf> = None;
    let mut addr = std::env::var("GLOSSDB_ADDR").ok();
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
            "--skills" => skills.push(PathBuf::from(value()?)),
            "--init" => init = Some(PathBuf::from(value()?)),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    if workspace.is_none() && init.is_none() {
        init = std::env::var("GLOSSDB_INIT").ok().map(PathBuf::from);
    }
    let mut values = Vec::new();
    let start = match (workspace, init) {
        (Some(dir), None) => {
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            glossdb_engine::start::workspace(&dir)
        }
        (None, Some(file)) => {
            let text =
                std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            glossdb_engine::start::filled(&text, |name| {
                let value = std::env::var(name).ok().filter(|v| !v.is_empty())?;
                values.push((name.to_string(), value.clone()));
                Some(value)
            })
            .map_err(|names| {
                format!(
                    "{}: not set in the environment: {}",
                    file.display(),
                    names.join(", ")
                )
            })?
        }
        _ => return Err("name --workspace or --init, one of them".into()),
    };
    Ok(Flags {
        start,
        values,
        addr: addr.unwrap_or_else(|| "127.0.0.1:8080".to_string()),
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
    let limits = Limits {
        connections: 64,
        wait: Duration::from_secs(30),
        deadline: Duration::from_secs(600),
        answer_rows: 1000,
        answer_chars: 45_000, // a client hides a longer one: Claude Code puts a result over 50,000 characters into a file
    };
    let lake = Arc::new(
        Lake::open(&flags.start, limits)
            .map_err(|e| glossdb_engine::start::without_values(&e.to_string(), &flags.values))?,
    );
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
