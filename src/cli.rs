use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "yoink", about = "Smarter, faster cp & mv -- CoW cloning")]
pub struct Cli {
    /// Source file path(s)
    pub src: Vec<PathBuf>,

    /// Destination path
    #[arg(short = 'd', long = "dest")]
    pub dest: Option<PathBuf>,

    /// Move instead of copy
    #[arg(short = 'm', long = "move")]
    pub r#move: bool,

    /// Show size in human-readable format (KB, MB, GB)
    #[arg(short = 'H', long = "human")]
    pub human: bool,

    /// Create parent directories if they don't exist
    #[arg(short = 'p', long = "parents")]
    pub parents: bool,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Paste clipboard contents to current directory
    /// Supports: 0 1 2, 0,1,2, 0..3, ..3
    Paste {
        /// Index expressions (e.g. 0,1 0..3 ..3)
        indexes: Vec<String>,
    },

    /// List files in clipboard
    List,

    /// Clear the clipboard
    Clear,
}

pub fn bin_name() -> String {
    std::env::args()
        .next()
        .and_then(|arg| {
            Path::new(&arg)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| "yoink".to_string())
}

/// Parse index expressions into a flat Vec<usize>
/// Supports: "0" "1,2,3" "0..3" "..3"
pub fn parse_indexes(args: &[String]) -> Result<Vec<usize>, String> {
    let mut result = Vec::new();
    for arg in args {
        for part in arg.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            if let Some(range) = part.strip_prefix("..") {
                // ..3 -> 0,1,2,3
                let end: usize = range.parse().map_err(|_| format!("invalid index: {}", part))?;
                result.extend(0..=end);
            } else if part.contains("..") {
                // 0..3 -> 0,1,2,3
                let parts: Vec<&str> = part.split("..").collect();
                if parts.len() != 2 {
                    return Err(format!("invalid range: {}", part));
                }
                let start: usize = parts[0].parse().map_err(|_| format!("invalid index: {}", parts[0]))?;
                let end: usize = parts[1].parse().map_err(|_| format!("invalid index: {}", parts[1]))?;
                result.extend(start..=end);
            } else {
                // single number
                let idx: usize = part.parse().map_err(|_| format!("invalid index: {}", part))?;
                result.push(idx);
            }
        }
    }
    Ok(result)
}
