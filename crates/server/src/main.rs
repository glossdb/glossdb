//! The server binary, `glossdb`: open the lake, serve the interfaces.

#![warn(clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glossdb_core::Lake;
use glossdb_engine::Limits;
use glossdb_server::router;

const USAGE: &str = "usage: glossdb (--workspace <dir> | --catalog <catalog> --data <path> | --init <file.sql>) [--addr <ip:port>] [--skills <dir>]... | --version
--workspace is one directory for a lake on this machine: its files (warehouse/) and its catalog (catalog.ducklake).
--catalog names the lake's catalog as DuckLake takes it: a file or postgres:dbname=... (its password in a secret, not here). --data names where the lake's files are: a directory or a store (s3://bucket/lake/). Either takes the place of what --workspace would give.
--init names a file of DuckDB statements the server runs once, before it attaches the lake: the extensions to LOAD, the secrets (CREATE SECRET), what the engine may reach. Each variable of the environment is a DuckDB variable while the file runs (getvariable('<NAME>')) and is gone after it: a secret or a place is read from there. The places named by --workspace or --catalog and --data are attached after the file's statements. A file that closes the engine (SET enable_external_access = false) attaches the lake itself above that line (ATTACH 'ducklake:...' AS lake (DATA_PATH '...')) and is started without them. It holds no secret itself.
--addr, --catalog, --data and --init also read GLOSSDB_ADDR, GLOSSDB_CATALOG, GLOSSDB_DATA and GLOSSDB_INIT, the flag winning.
--skills names a folder of skills served to agents beside the server's own: one folder per skill, each with its SKILL.md. It may be given more than once; GLOSSDB_SKILLS holds the folders comma-separated.
GLOSSDB_INSECURE_OPEN=true serves the interfaces without sign-in. A caller is recorded under the name it sends in the header x-glossdb-actor, unverified.
GLOSSDB_ALLOWED_HOSTS names the hosts the agent interface answers, comma-separated; unset, loopback only.
GLOSSDB_LOG sets what is logged (default info); the log is JSON lines on standard output.";

struct Flags {
    attach: Option<String>,
    init: Option<PathBuf>,
    addr: String,
    skills: Vec<PathBuf>,
}

fn flags() -> Result<Flags, String> {
    let mut workspace: Option<PathBuf> = None;
    let mut data = std::env::var("GLOSSDB_DATA").ok();
    let mut init = std::env::var("GLOSSDB_INIT").ok().map(PathBuf::from);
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
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{flag} takes a value"));
        match flag.as_str() {
            "--workspace" => workspace = Some(PathBuf::from(value()?)),
            "--catalog" => catalog = Some(value()?),
            "--addr" => addr = Some(value()?),
            "--skills" => skills.push(PathBuf::from(value()?)),
            "--data" => data = Some(value()?),
            "--init" => init = Some(PathBuf::from(value()?)),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    // a workspace gives both places; either may be named elsewhere
    let within = |part: &str| {
        workspace
            .as_ref()
            .map(|dir| dir.join(part).display().to_string())
    };
    // the two places are the operator's configuration: one statement after the file's own. A file that
    // attaches the lake itself is started without them.
    let catalog = catalog.or_else(|| within("catalog.ducklake"));
    let data = data.or_else(|| within("warehouse").map(|dir| format!("{dir}/")));
    let attach = match (catalog, data) {
        (Some(catalog), Some(data)) => Some(glossdb_engine::attach(&catalog, &data)),
        (None, None) if init.is_some() => None,
        _ => return Err("name --workspace, or --catalog with --data, or --init with a file that attaches the lake".into()),
    };
    if let Some(dir) = &workspace {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(Flags {
        attach,
        init,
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
    let mut init = match &flags.init {
        Some(file) => {
            std::fs::read_to_string(file).map_err(|e| format!("--init {}: {e}", file.display()))?
        }
        None => String::new(),
    };
    if let Some(attach) = &flags.attach {
        init.push_str("\n;\n");
        init.push_str(attach);
    }
    let init = glossdb_engine::with_environment(
        &init,
        std::env::vars_os().filter_map(|(name, value)| {
            Some((name.into_string().ok()?, value.into_string().ok()?))
        }),
    );
    let limits = Limits {
        connections: 64,
        wait: Duration::from_secs(30),
        deadline: Duration::from_secs(600),
        answer_rows: 1000,
        answer_chars: 60_000,
    };
    let lake = Arc::new(Lake::open(&init, limits)?);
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
