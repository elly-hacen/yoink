use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use yoink::{copy_file, move_file};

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

        #[arg(short = 'H', long = "human", help = "Show size in human-readable format (KB, MB, GB)")]
        human: bool,
    },

    /// Move a file from source to destination
    Mv {
        /// Source file path
        src: PathBuf,

        /// Destination file path
        dest: PathBuf,

        #[arg(short = 'H', long = "human", help = "Show size in human-readable format (KB, MB, GB)")]
        human: bool,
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

fn do_copy(src: &Path, dest: &Path, human: bool) {
    match copy_file(src, dest) {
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

fn do_move(src: &Path, dest: &Path, human: bool) {
    match move_file(src, dest) {
        Ok(0) => println!("Moved (renamed)"),
        Ok(bytes) => {
            let size = if human {
                fmt_size(bytes)
            } else {
                format!("{} bytes", bytes)
            };
            println!("Moved {} (cross-device)", size)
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
    match bin_name().as_str() {
        "yy" => {
            let args = ShortcutCli::parse();
            do_copy(&args.src, &args.dest, args.human);
        }
        "yx" => {
            let args = ShortcutCli::parse();
            do_move(&args.src, &args.dest, args.human);
        }
        _ => {
            let cli = Cli::parse();
            match cli.command {
                Commands::Cp { src, dest, human } => do_copy(&src, &dest, human),
                Commands::Mv { src, dest, human } => do_move(&src, &dest, human),
            }
        }
    }
}
