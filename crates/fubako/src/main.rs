use std::ffi::OsString;

use clap::Parser as _;
use fubako::chooser;
use fubako::cli::{Cli, Request, What};
use fubako::desktop::default::{self, Folders};
use fubako::desktop::{activation, hold, portal, service};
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
    if cli.service {
        return service::run();
    }
    if cli.hold_clipboard {
        return hold::run();
    }
    if let Some(Request::Default { what }) = cli.request {
        return folders(what);
    }
    if cli.portal {
        return portal::run();
    }
    if cli.choose {
        let ask = chooser::read()?;
        fubako::app::choose(ask, activation::from_env())?;
        return Ok(());
    }
    let current = std::env::current_dir().map_or_else(|_| Location::local("/"), Location::local);
    let opening = cli.opening(&current);
    let token = activation::from_env();
    fubako::app::run(opening.folders, opening.selected, token)?;
    Ok(())
}

/// Changes or tells what folders open in.
fn folders(what: What) -> anyhow::Result<()> {
    let Some(folders) = Folders::here() else {
        anyhow::bail!("there is no home folder");
    };
    let said = match what {
        What::Set => {
            folders.set().map_err(anyhow::Error::msg)?;
            "Folders open in Fubako now."
        }
        What::Unset => {
            let had_dialogs = folders.has_dialogs();
            folders.unset().map_err(anyhow::Error::msg)?;
            if had_dialogs {
                default::restart_portal();
            }
            "Folders open in what opened them before."
        }
        What::Status if folders.is_set() => "Folders open in Fubako.",
        What::Status => "Folders do not open in Fubako.",
    };
    if what != What::Status {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(default::tell_bus());
    }
    println!("{said}");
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
