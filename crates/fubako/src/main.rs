use std::ffi::OsString;

use clap::Parser as _;
use fubako::cli::Cli;
use fubako::desktop::activation;
use fubako_core::{Location, thumbs};

fn main() -> anyhow::Result<()> {
    let mut arguments = std::env::args_os().skip(1);
    if arguments.next().is_some_and(|first| first == thumbs::DRAW) {
        return draw(arguments);
    }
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

/// What this program does for another process of it that has a drawing to show.
fn draw(mut arguments: impl Iterator<Item = OsString>) -> anyhow::Result<()> {
    let side = arguments
        .next()
        .and_then(|side| side.to_str()?.parse().ok());
    let (Some(side), Some(output)) = (side, arguments.next()) else {
        anyhow::bail!("there is nothing to draw");
    };
    thumbs::draw_here(side, output.as_ref()).map_err(anyhow::Error::msg)
}
