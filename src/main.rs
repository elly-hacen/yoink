use clap::{Parser, Subcommand};
use std::path::PathBuf;
use yoink::copy_file;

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

fn main() {
    let cli = Cli::parse();

    match cli.command {
        Commands::Cp { src, dest } => match copy_file(&src, &dest) {
            Ok(bytes) => println!("Copied {} bytes", bytes),
            Err(e) => eprintln!("Error: {}", e),
        },
        Commands::Mv { src, dest } => {
            todo!("Move not yet implemented: {} -> {}", src.display(), dest.display());
        }
    }
}
