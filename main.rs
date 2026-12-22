//! Control a NEEWER-GL1C light over Bluetooth LE.
// the modules sit beside this file: makepkg uses ./src as its own work folder
mod cli;
mod lights;
mod link;
mod protocol;
mod store;
mod style;
mod ui;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let result = if args.is_empty() { ui::open_window().map_err(|e| e.to_string()) } else { cli::run_command(&args) };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
