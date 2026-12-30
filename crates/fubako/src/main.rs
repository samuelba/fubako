use clap::Parser as _;
use fubako::cli::Cli;
use fubako::desktop::activation;
use fubako_core::Location;

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    let current = std::env::current_dir().map_or_else(|_| Location::local("/"), Location::local);
    let opening = cli.opening(&current);
    let token = activation::from_env();
    fubako::app::run(opening.folders, opening.selected, token)?;
    Ok(())
}
