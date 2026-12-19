use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Enforce a maximum directory size in megabytes by deleting the oldest files first (LRU),
/// never deleting `protected_file` if provided.
pub fn enforce_dir_size_limit(
    dir: &Path,
    max_mb: u32,
    protected_file: Option<&Path>,
) -> std::io::Result<u64> {
    if !dir.exists() {
        return Ok(0);
    }
    let max_bytes = u64::from(max_mb.max(32)) * 1024 * 1024;

    let mut entries: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total_bytes: u64 = 0;

    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        if meta.is_file() {
            let len = meta.len();
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            total_bytes += len;
            entries.push((entry.path(), len, modified));
        }
    }

    if total_bytes <= max_bytes {
        return Ok(0);
    }

    // Oldest modified files first
    entries.sort_by_key(|(_, _, mtime)| *mtime);

    let mut freed: u64 = 0;
    for (path, len, _) in entries {
        if total_bytes <= max_bytes {
            break;
        }
        if protected_file.map(|p| p == path.as_path()).unwrap_or(false) {
            continue;
        }
        if fs::remove_file(&path).is_ok() {
            total_bytes = total_bytes.saturating_sub(len);
            freed += len;
        }
    }

    Ok(freed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_zero_for_missing_dir() {
        let freed =
            enforce_dir_size_limit(Path::new("nonexistent_redpotify_cache_dir_xyz"), 64, None)
                .expect("no error");
        assert_eq!(freed, 0);
    }
}
