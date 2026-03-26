use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use yoink::{FsProbe, clipboard, clipboard::{Clipboard, Operation}, copy_file, create_probe, move_file};

#[derive(Parser)]
#[command(name = "yoink", about = "Smarter, faster cp & mv — CoW cloning")]
struct Cli {
    /// Source file path(s)
    src: Vec<PathBuf>,

    /// Destination path
    #[arg(short = 'd', long = "dest")]
    dest: Option<PathBuf>,

    /// Move instead of copy
    #[arg(short = 'm', long = "move")]
    r#move: bool,

    /// Show size in human-readable format (KB, MB, GB)
    #[arg(short = 'H', long = "human")]
    human: bool,

    /// Create parent directories if they don't exist
    #[arg(short = 'p', long = "parents")]
    parents: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Paste clipboard contents to current directory
    Paste {
        /// Optional indexes to paste (omit to paste all)
        indexes: Vec<usize>,
    },

    /// List files in clipboard
    List,

    /// Clear the clipboard
    Clear,
}

fn bin_name() -> String {
    std::env::args()
        .next()
        .and_then(|arg| {
            Path::new(&arg)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| "yoink".to_string())
}

fn do_copy(src: &Path, dest: &Path, human: bool, parents: bool, probe: &dyn FsProbe) -> bool {
    match copy_file(src, dest, probe, parents) {
        Ok(bytes) => {
            let size = if human {
                fmt_size(bytes)
            } else {
                format!("{} bytes", bytes)
            };
            println!("Copied {}", size);
            true
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            false
        }
    }
}

fn do_move(src: &Path, dest: &Path, human: bool, parents: bool, probe: &dyn FsProbe) -> bool {
    match move_file(src, dest, probe, parents) {
        Ok(bytes) => {
            let size = if human {
                fmt_size(bytes)
            } else {
                format!("{} bytes", bytes)
            };
            println!("Moved {}", size);
            true
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            false
        }
    }
}

fn fmt_size(bytes: u64) -> String {
    const UNITS: [&str; 7] = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];

    if bytes < 1024 {
        return format!("{} B", bytes);
    }

    let exp = ((63 - bytes.leading_zeros()) / 10) as usize;
    let size = bytes as f64 / (1u64 << (exp * 10)) as f64;

    format!("{:.1} {}", size, UNITS[exp])
}

fn stage(sources: Vec<PathBuf>, operation: Operation) {
    let mut entries = match clipboard::load() {
        Ok(existing) => existing.entries().to_vec(),
        Err(yoink::YoinkError::ClipboardEmpty) => vec![],
        Err(e) => {
            eprintln!("Error loading clipboard: {}", e);
            std::process::exit(1);
        }
    };
    entries.extend(sources);
    let cb = Clipboard::new(operation, entries);
    let label = match cb.operation() {
        Operation::Copy => "copy",
        Operation::Cut => "cut",
    };
    match clipboard::save(&cb) {
        Ok(()) => println!("Staged for {}", label),
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    }
}

fn do_paste(indexes: Vec<usize>, probe: &dyn FsProbe) {
    match clipboard::load() {
        Ok(cb) => {
            let current_dir = match std::env::current_dir() {
                Ok(dir) => dir,
                Err(e) => { eprintln!("Error: {}", e); return; }
            };

            let entries_to_paste: Vec<&PathBuf> = if indexes.is_empty() {
                cb.entries().iter().collect()
            } else {
                indexes.iter().filter_map(|&i| cb.get(i)).collect()
            };

            if entries_to_paste.is_empty() {
                eprintln!("Error: no valid indexes provided");
                std::process::exit(1);
            }

            let mut has_error = false;
            for entry in &entries_to_paste {
                let file_name = match entry.file_name() {
                    Some(name) => name,
                    None => {
                        eprintln!("Error: invalid path {}", entry.display());
                        has_error = true;
                        continue;
                    }
                };
                let dest = current_dir.join(file_name);
                let ok = match cb.operation() {
                    Operation::Copy => do_copy(entry, &dest, false, false, probe),
                    Operation::Cut => do_move(entry, &dest, false, false, probe),
                };
                if !ok { has_error = true; }
            }

            if matches!(cb.operation(), Operation::Cut) && indexes.is_empty() {
                let _ = clipboard::clear();
            }
            if has_error { std::process::exit(1); }
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    }
}

fn main() {
    let probe = create_probe();
    let name = bin_name();

    // Determine operation from binary name
    let force_move = name == "yx";

    let cli = Cli::parse();

    // Subcommands take priority
    if let Some(command) = cli.command {
        match command {
            Commands::Paste { indexes } => do_paste(indexes, &probe),
            Commands::List => {
                match clipboard::load() {
                    Ok(cb) => {
                        println!("Operation: {:?}", cb.operation());
                        println!("{:<6} {}", "Index", "Path");
                        for (index, entry) in cb.entries().iter().enumerate() {
                            println!("  {:<4} {}", index, entry.display());
                        }
                    }
                    Err(e) => {
                        eprintln!("Error: {}", e);
                        std::process::exit(1);
                    }
                }
            }
            Commands::Clear => {
                match clipboard::clear() {
                    Ok(()) => println!("Clipboard cleared"),
                    Err(e) => {
                        eprintln!("Error: {}", e);
                        std::process::exit(1);
                    }
                }
            }
        }
        return;
    }

    // File operations
    if cli.src.is_empty() {
        eprintln!("Error: no source files provided. Use --help for usage.");
        std::process::exit(1);
    }

    let is_move = force_move || cli.r#move;

    match cli.dest {
        Some(dest) => {
            // Direct copy/move
            let mut has_error = false;
            for src in &cli.src {
                let ok = if is_move {
                    do_move(src, &dest, cli.human, cli.parents, &probe)
                } else {
                    do_copy(src, &dest, cli.human, cli.parents, &probe)
                };
                if !ok { has_error = true; }
            }
            if has_error { std::process::exit(1); }
        }
        None => {
            // Stage to clipboard
            let operation = if is_move { Operation::Cut } else { Operation::Copy };
            stage(cli.src, operation);
        }
    }
}
