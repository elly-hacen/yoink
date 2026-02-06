use clap::{Parser, Subcommand};
use std::path::PathBuf;
use yoink::copy_file;

#[derive(Parser)]
#[command(name = "yoink", about = "Yet another yoink.")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Copy a file from source to destination
    Copy {
        /// Source file path
        src: PathBuf,

        /// Destination file path
        dest: PathBuf,
    },
}

fn main() {
    let cli = Cli::parse();

    match cli.command {
        Commands::Copy { src, dest } => match copy_file(&src, &dest) {
            Ok(bytes) => println!("Copied {} bytes", bytes),
            Err(e) => eprintln!("Error: {}", e),
        },
    }
}
