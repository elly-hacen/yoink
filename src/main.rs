use clap::Parser;
use std::path::Path;
use yoink::cli::{self, Cli, Commands};
use yoink::clipboard::{self, Operation};
use yoink::options::CopyOptions;
use yoink::util::{die, fmt_size};
use yoink::operations::explicit_dir_intent;
use yoink::{FsProbe, YoinkError, copy_file, create_probe, move_file};

fn do_copy(src: &Path, dest: &Path, opts: &CopyOptions, probe: &dyn FsProbe) -> bool {
    match copy_file(src, dest, probe, opts) {
        Ok(bytes) => {
            let size = if opts.human { fmt_size(bytes) } else { format!("{} bytes", bytes) };
            println!("Copied {}", size);
            true
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            false
        }
    }
}

fn do_move(src: &Path, dest: &Path, opts: &CopyOptions, probe: &dyn FsProbe) -> bool {
    match move_file(src, dest, probe, opts) {
        Ok(bytes) => {
            let size = if opts.human { fmt_size(bytes) } else { format!("{} bytes", bytes) };
            println!("Moved {}", size);
            true
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            false
        }
    }
}

fn main() {
    let probe = create_probe();
    let name = cli::bin_name();
    let force_move = name == "yx";
    let cli = Cli::parse();
    let opts = cli.to_options();

    // Subcommands take priority
    if let Some(command) = cli.command {
        match command {
            Commands::Paste { indexes } => {
                let parsed = match cli::parse_indexes(&indexes) {
                    Ok(idx) => idx,
                    Err(e) => die(e),
                };
                clipboard::paste(
                    parsed,
                    &|src, dest| do_copy(src, dest, &opts, &probe),
                    &|src, dest| do_move(src, dest, &opts, &probe),
                );
            }
            Commands::List => clipboard::list(),
            Commands::Clear => {
                // Clear under lock so another process cannot restore old
                // clipboard state with a later save.
                match clipboard::clear_locked() {
                    Ok(()) => println!("Clipboard cleared"),
                    Err(e) => die(e),
                }
            }
        }
        return;
    }

    // File operations
    if cli.src.is_empty() {
        die("no source files provided. Use --help for usage.");
    }

    let is_move = force_move || cli.r#move;

    match cli.dest {
        Some(dest) => {
            // Multiple sources require a directory target. Otherwise every
            // source would resolve to the same destination.
            // A trailing separator with -p is enough because validation
            // creates the directory.
            let dir_dest = dest.is_dir() || (opts.parents && explicit_dir_intent(&dest));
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
                    do_move(src, &dest, &opts, &probe)
                } else {
                    do_copy(src, &dest, &opts, &probe)
                };
                if !ok { has_error = true; }
            }
            if has_error { std::process::exit(1); }
        }
        None => {
            let operation = if is_move { Operation::Cut } else { Operation::Copy };
            clipboard::stage(cli.src, operation);
        }
    }
}
