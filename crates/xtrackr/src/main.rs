mod bench;
mod bootstrap;
mod config;
mod handlers;
#[cfg(feature = "insights")]
mod insights;
mod replay;
mod routes;
mod user;

use std::process::ExitCode;

const USAGE: &str =
    "usage: xtrackr [serve] | xtrackr user add ... | xtrackr replay ... | xtrackr bench ...";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let json = match config::log_json() {
        Ok(json) => json,
        Err(e) => {
            eprintln!("xtrackr: {e:#}");
            return ExitCode::FAILURE;
        }
    };
    if args.first().is_some_and(|arg| arg == "bench") {
        init_tracing(json, std::io::stderr);
    } else {
        init_tracing(json, std::io::stdout);
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            tracing::error!(error = %e, "cannot start the runtime");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let rest = args.get(1..).unwrap_or_default();
        match args.first().map(String::as_str) {
            None | Some("serve") => bootstrap::serve().await,
            Some("user") => user::run(rest).await,
            Some("replay") => replay::run(rest).await,
            Some("bench") => bench::run(rest).await,
            Some("help" | "-h" | "--help") => {
                println!("{USAGE}");
                Ok(())
            }
            Some(other) => Err(anyhow::anyhow!("unknown command {other:?}; {USAGE}")),
        }
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = format!("{e:#}"), "exiting");
            ExitCode::FAILURE
        }
    }
}

fn init_tracing<W>(json: bool, writer: W)
where
    W: for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static,
{
    let builder = tracing_subscriber::fmt()
        .with_writer(writer)
        .with_max_level(tracing::Level::INFO)
        .with_target(false);
    if json {
        builder.json().init();
    } else {
        builder
            .with_ansi(std::env::var_os("NO_COLOR").is_none())
            .init();
    }
}
