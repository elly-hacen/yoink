//! CLI entry point: subcommand dispatch, outcome reporting, and process
//! exit codes. All printing to the user happens here or in `clipboard`.

use clap::Parser;
use std::path::Path;
use yoink::cli::{self, Cli, Commands};
use yoink::clipboard::{self, Operation};
use yoink::operations::has_explicit_dir_intent;
use yoink::options::CopyOptions;
use yoink::util::{die, format_size};
use yoink::{FsProbe, YoinkError, copy_path, move_path};

fn copy_and_report(src: &Path, dest: &Path, opts: &CopyOptions, probe: &dyn FsProbe) -> bool {
    match copy_path(src, dest, probe, opts) {
        Ok(outcome) => {
            match outcome.bytes {
                Some(bytes) => println!("Copied {}", format_size(bytes, opts.human)),
                // A whole-tree CoW clone; the size was not computed.
                None => println!("Copied (CoW clone)"),
            }
            if outcome.skipped > 0 {
                let plural = if outcome.skipped == 1 {
                    "entry was"
                } else {
                    "entries were"
                };
                eprintln!("Warning: {} {} not copied", outcome.skipped, plural);
            }
            // Like cp: copy what can be copied, but exit nonzero when
            // anything was skipped.
            outcome.skipped == 0
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            false
        }
    }
}

fn move_and_report(src: &Path, dest: &Path, opts: &CopyOptions, probe: &dyn FsProbe) -> bool {
    match move_path(src, dest, probe, opts) {
        Ok(bytes) => {
            match bytes {
                Some(bytes) => println!("Moved {}", format_size(bytes, opts.human)),
                // Directory rename; not walked just to report a size.
                None => println!("Moved"),
            }
            true
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            false
        }
    }
}

fn main() {
    let probe = yoink::create_probe();
    let name = cli::bin_name();
    let force_move = name == "yx";
    let cli = Cli::parse();

    if let Some(command) = cli.command {
        match command {
            Commands::Paste {
                indexes,
                force,
                interactive,
                verbose,
                preserve,
                human,
            } => {
                let opts = cli::paste_options(force, interactive, verbose, preserve, human);
                let parsed = match cli::parse_indexes(&indexes) {
                    Ok(idx) => idx,
                    Err(e) => die(e),
                };
                let result = clipboard::paste(
                    parsed,
                    &|src, dest| copy_and_report(src, dest, &opts, &probe),
                    &|src, dest| move_and_report(src, dest, &opts, &probe),
                );
                match result {
                    Ok(true) => {}
                    Ok(false) => std::process::exit(1),
                    Err(e) => die(e),
                }
            }
            Commands::List => match clipboard::list() {
                Ok(()) => {}
                // An empty clipboard is a normal state, not an error.
                Err(YoinkError::ClipboardEmpty) => println!("Clipboard is empty"),
                Err(e) => die(e),
            },
            Commands::Clear => match clipboard::clear() {
                Ok(()) => println!("Clipboard cleared"),
                Err(e) => die(e),
            },
        }
        return;
    }

    if cli.src.is_empty() {
        die("no source files provided. Use --help for usage.");
    }

    let is_move = force_move || cli.r#move;
    let opts = cli.to_options();

    match cli.dest {
        Some(dest) => {
            // Multiple sources require a directory target. Otherwise every
            // source would resolve to the same destination.
            // A trailing separator with -p is enough because validation
            // creates the directory.
            let dir_dest = dest.is_dir() || (opts.parents && has_explicit_dir_intent(&dest));
            if cli.src.len() > 1 && !dir_dest {
                // This is clearer than "not a directory" when the target
                // does not exist.
                if !dest.exists() {
                    die(format!(
                        "destination '{}' doesn't exist; end it with '{}' and pass -p to create it",
                        dest.display(),
                        std::path::MAIN_SEPARATOR
                    ));
                }
                die(YoinkError::NotADirectory { file: dest.clone() });
            }
            let mut has_error = false;
            for src in &cli.src {
                let ok = if is_move {
                    move_and_report(src, &dest, &opts, &probe)
                } else {
                    copy_and_report(src, &dest, &opts, &probe)
                };
                if !ok {
                    has_error = true;
                }
            }
            if has_error {
                std::process::exit(1);
            }
        }
        None => {
            let operation = if is_move {
                Operation::Cut
            } else {
                Operation::Copy
            };
            match clipboard::stage(cli.src, operation) {
                Ok(()) => println!("Staged for {}", operation.label()),
                Err(e) => die(e),
            }
        }
    }
}
