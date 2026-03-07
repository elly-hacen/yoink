use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use yoink::copy_file;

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
    },

    /// Move a file from source to destination
    Mv {
        /// Source file path
        src: PathBuf,

        /// Destination file path
        dest: PathBuf,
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

fn do_copy(src: &Path, dest: &Path) {
    match copy_file(src, dest) {
        Ok(bytes) => println!("Copied {} bytes", bytes),
        Err(e) => eprintln!("Error: {}", e),
    }
}

fn do_move(src: &Path, dest: &Path) {
    todo!(
        "Move not yet implemented: {} -> {}",
        src.display(),
        dest.display()
    );
}

fn main() {
    match bin_name().as_str() {
        "yy" => {
            let args = ShortcutCli::parse();
            do_copy(&args.src, &args.dest);
        }
        "yx" => {
            let args = ShortcutCli::parse();
            do_move(&args.src, &args.dest);
        }
        _ => {
            let cli = Cli::parse();
            match cli.command {
                Commands::Cp { src, dest } => do_copy(&src, &dest),
                Commands::Mv { src, dest } => do_move(&src, &dest),
            }
        }
    }
}
