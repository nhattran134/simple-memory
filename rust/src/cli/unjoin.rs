//! The `unjoin` command.

use clap::ArgMatches;

use crate::cli::CliOut;
use crate::cli::args::str_arg;
use crate::error::SmError;
use crate::service::join::{joined_notes, run_unjoin};

pub fn run(m: &ArgMatches, out: &mut CliOut) -> Result<i32, SmError> {
    let id = str_arg(m, "id");
    if id.is_empty() {
        for n in joined_notes(None)? {
            out.print(&format!("{} {}: {}", n.id, n.repo, n.title))?;
        }
        return Ok(0);
    }
    let (active, stopped) = run_unjoin(id, None)?;
    out.print(&format!(
        "{id} is undone; active again: {}",
        active.join(", ")
    ))?;
    if stopped {
        out.print("joining is off now; raise [join] stop_after_undos to turn it on again")?;
    }
    Ok(0)
}
