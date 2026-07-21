use std::fmt::Display;
use std::path::Path;

/// Return the parent path, using "." for bare filenames.
pub fn parent_or_cwd(path: &Path) -> &Path {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

/// "N bytes", or a human-readable unit like "1.5 MB" when `human` (-H) is set.
pub fn format_size(bytes: u64, human: bool) -> String {
    if human {
        human_size(bytes)
    } else {
        format!("{} bytes", bytes)
    }
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 7] = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];

    if bytes < 1024 {
        return format!("{} B", bytes);
    }

    let mut exp = ((63 - bytes.leading_zeros()) / 10) as usize;
    let mut size = bytes as f64 / (1u64 << (exp * 10)) as f64;

    // Avoid printing 1024.0 KB; roll over to the next unit instead.
    if size >= 1023.95 && exp < UNITS.len() - 1 {
        exp += 1;
        size = bytes as f64 / (1u64 << (exp * 10)) as f64;
    }

    format!("{:.1} {}", size, UNITS[exp])
}

pub fn die(msg: impl Display) -> ! {
    eprintln!("Error: {}", msg);
    std::process::exit(1);
}
