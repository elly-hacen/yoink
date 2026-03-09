use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use yoink::{FsProbe, copy_file, create_probe, move_file};

// yoink cp/mv <src> <dest>
#[derive(Parser)]
#[command(name = "yoink", about = "Smarter, faster cp & mv — CoW cloning")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Copy a file from source to destination
    Cp {
        /// Source file path
        src: PathBuf,

        /// Destination file path
        dest: PathBuf,

        // Show size in human-readable format (KB, MB, GB)
        #[arg(short = 'H', long = "human")]
        human: bool,

        // Create parent directories if they don't exist
        #[arg(short = 'p', long = "parents")]
        parents: bool,
    },

    /// Move a file from source to destination
    Mv {
        /// Source file path
        src: PathBuf,

        /// Destination file path
        dest: PathBuf,

        // Show size in human-readable format (KB, MB, GB)
        #[arg(short = 'H', long = "human")]
        human: bool,

        // Create parent directories if they don't exist
        #[arg(short = 'p', long = "parents")]
        parents: bool,
    },
}

// Shortcut CLI: yy/yx <src> <dest> (no subcommand needed)
#[derive(Parser)]
#[command(about = "Smarter, faster cp & mv — CoW cloning")]
struct ShortcutCli {
    /// Source file path
    src: PathBuf,

    /// Destination file path
    dest: PathBuf,

    #[arg(short = 'H', long = "human")]
    human: bool,

    #[arg(short = 'p', long = "parents")]
    parents: bool,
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

fn do_copy(src: &Path, dest: &Path, human: bool, parents: bool, probe: &dyn FsProbe) {
    match copy_file(src, dest, probe, parents) {
        Ok(bytes) => {
            let size = if human {
                fmt_size(bytes)
            } else {
                format!("{} bytes", bytes)
            };
            println!("Copied {}", size)
        }
        Err(e) => eprintln!("Error: {}", e),
    }
}

fn do_move(src: &Path, dest: &Path, human: bool, parents: bool, probe: &dyn FsProbe) {
    match move_file(src, dest, probe, parents) {
        Ok(bytes) => {
            let size = if human {
                fmt_size(bytes)
            } else {
                format!("{} bytes", bytes)
            };
            println!("Moved {}", size)
        }
        Err(e) => eprintln!("Error: {}", e),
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

fn main() {
    let probe = create_probe();

    match bin_name().as_str() {
        "yx" => {
            let args = ShortcutCli::parse();
            do_move(&args.src, &args.dest, args.human, args.parents, &probe);
        }
        _ => {
            let cli = Cli::parse();
            match cli.command {
                Commands::Cp {
                    src,
                    dest,
                    human,
                    parents,
                } => do_copy(&src, &dest, human, parents, &probe),
                Commands::Mv {
                    src,
                    dest,
                    human,
                    parents,
                } => do_move(&src, &dest, human, parents, &probe),
            }
        }
    }
}
