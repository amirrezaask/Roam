use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use url::Url;

const MAX_LIST_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SOURCE_BYTES: usize = 8192;
const UPDATE_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Read validated last-good lists in the order selected by the user.
pub(super) fn cached(dir: &Path, urls: &[String]) -> Vec<String> {
    urls.iter()
        .filter_map(|source| read_cache(dir, source).map(|(body, _)| body))
        .collect()
}

/// Refresh selected lists at most once per day unless forced. Failed downloads
/// never replace the last-good cache. Other lists are still attempted on error.
pub(super) fn update(dir: &Path, urls: &[String], force: bool) -> Result<Vec<String>, String> {
    if urls.is_empty() {
        return Ok(Vec::new());
    }
    fs::create_dir_all(dir).map_err(|error| format!("Cannot create list cache: {error}"))?;
    let mut errors = Vec::new();
    for (index, source) in urls.iter().enumerate() {
        let result = (|| {
            validate_source(source)?;
            if !force
                && read_cache(dir, source)
                    .and_then(|(_, modified)| SystemTime::now().duration_since(modified).ok())
                    .is_some_and(|age| age < UPDATE_INTERVAL)
            {
                return Ok(());
            }
            let body = fetch(source)?;
            validate_list(&body)?;
            write_cache(dir, source, &body)
        })();
        if let Err(error) = result {
            errors.push(format!("Filter list {}: {error}", index + 1));
        }
    }
    if errors.is_empty() {
        Ok(cached(dir, urls))
    } else {
        Err(errors.join("; "))
    }
}

pub(super) fn validate_source(source: &str) -> Result<(), String> {
    if source.is_empty() || source.len() > MAX_SOURCE_BYTES || source.contains(['\n', '\r', '\0']) {
        return Err("Invalid list source".into());
    }
    if Path::new(source).is_absolute() {
        return Ok(());
    }
    let url = Url::parse(source).map_err(|_| "Expected an HTTPS URL or absolute file path")?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Expected an HTTPS URL without credentials or an absolute file path".into());
    }
    Ok(())
}

fn fetch(source: &str) -> Result<String, String> {
    let path = Path::new(source);
    if path.is_absolute() {
        if !fs::metadata(path)
            .map_err(|error| format!("Cannot inspect list: {error}"))?
            .is_file()
        {
            return Err("List source is not a regular file".into());
        }
        let file = File::open(path).map_err(|error| format!("Cannot open list: {error}"))?;
        if !file
            .metadata()
            .map_err(|error| format!("Cannot inspect list: {error}"))?
            .is_file()
        {
            return Err("List source is not a regular file".into());
        }
        return read_body(file);
    }

    // Ignore curl configuration files and allow HTTPS for the initial request
    // and every redirect. Bound both transfer time and the bytes read.
    let mut child = Command::new("/usr/bin/curl")
        .args([
            "--disable",
            "--globoff",
            "--silent",
            "--fail",
            "--location",
            "--max-redirs",
            "5",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "10",
            "--max-time",
            "90",
            "--max-filesize",
            "33554432",
            "--",
            source,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("Cannot start HTTPS download: {error}"))?;
    let result = match child.stdout.take() {
        Some(stdout) => read_body(stdout),
        None => Err("Cannot read HTTPS download".into()),
    };
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child
        .wait()
        .map_err(|error| format!("Cannot finish HTTPS download: {error}"))?;
    let body = result?;
    if !status.success() {
        return Err(format!("HTTPS download failed ({status})"));
    }
    Ok(body)
}

fn read_body(reader: impl Read) -> Result<String, String> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_LIST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read list: {error}"))?;
    if bytes.len() as u64 > MAX_LIST_BYTES {
        return Err("List exceeds the 32 MiB limit".into());
    }
    String::from_utf8(bytes).map_err(|_| "List is not UTF-8".into())
}

fn validate_list(body: &str) -> Result<(), String> {
    let body = body.trim_start_matches('\u{feff}').trim_start();
    if body.starts_with(['<', '{', '[']) && !body.starts_with("[Adblock") {
        return Err("Response is not a filter list".into());
    }
    if body
        .chars()
        .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
    {
        return Err("List contains control characters".into());
    }
    // Accept network rules, cosmetic rules, and hosts-file entries. Ignore
    // comments and list headers so an empty or error response cannot replace
    // a working list.
    let has_rule = body.lines().any(|line| {
        let line = line.trim();
        !line.is_empty()
            && !line.starts_with(['!', '[', ';'])
            && (!line.starts_with('#') || line.starts_with("##") || line.starts_with("#@#"))
            && line.contains(['.', '/', '|', '^', '*', '#'])
    });
    if !has_rule {
        return Err("List contains no recognizable filter rules".into());
    }
    Ok(())
}

fn cache_path(dir: &Path, source: &str) -> PathBuf {
    // Stable FNV-1a, with the original source checked in the file header.
    let hash = source.bytes().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    dir.join(format!("list-{hash:016x}.txt"))
}

fn read_cache(dir: &Path, source: &str) -> Option<(String, SystemTime)> {
    validate_source(source).ok()?;
    let file = File::open(cache_path(dir, source)).ok()?;
    let modified = file.metadata().ok()?.modified().ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_LIST_BYTES + MAX_SOURCE_BYTES as u64 * 6 + 2)
        .read_to_end(&mut bytes)
        .ok()?;
    let newline = bytes.iter().position(|byte| *byte == b'\n')?;
    let header: String = serde_json::from_slice(&bytes[..newline]).ok()?;
    if header != source {
        return None;
    }
    bytes.drain(..=newline);
    let body = String::from_utf8(bytes).ok()?;
    if body.len() as u64 > MAX_LIST_BYTES || validate_list(&body).is_err() {
        return None;
    }
    Some((body, modified))
}

fn write_cache(dir: &Path, source: &str, body: &str) -> Result<(), String> {
    let header = serde_json::to_string(source).map_err(|error| error.to_string())?;
    let (temporary, mut file) = loop {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!(".list-{}-{sequence}.tmp", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(file) => break (path, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("Cannot create cache file: {error}")),
        }
    };
    let result = (|| {
        writeln!(file, "{header}")?;
        file.write_all(body.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, cache_path(dir, source))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|error| format!("Cannot save list cache: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("roam-lists-test-{}-{sequence}", std::process::id()));
            fs::create_dir_all(&dir).expect("create test directory");
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn rejects_invalid_sources_and_responses() {
        assert!(validate_source("http://example.com/list").is_err());
        assert!(validate_source("file:///tmp/list").is_err());
        assert!(validate_source("https://user@example.com/list").is_err());
        assert!(validate_source("https://example.com/list").is_ok());
        assert!(validate_list("<html>error</html>").is_err());
        assert!(validate_list("! header only\n").is_err());
        assert!(validate_list("[Adblock Plus 2.0]\n||ads.example^\n").is_ok());
        assert!(validate_list("example.com##.ad\n").is_ok());
    }

    #[test]
    fn daily_refresh_and_invalid_update_preserve_last_good() {
        let dir = TestDir::new();
        let source = dir.0.join("custom.txt");
        let cache = dir.0.join("cache");
        fs::write(&source, "||ads.example^\n").expect("write source");
        let urls = vec![source.to_string_lossy().into_owned()];
        let original = update(&cache, &urls, false).expect("initial update");
        fs::write(&source, "<html>error</html>").expect("write invalid source");
        assert_eq!(update(&cache, &urls, false).expect("fresh cache"), original);
        assert!(update(&cache, &urls, true).is_err());
        assert_eq!(cached(&cache, &urls), original);
        fs::write(&source, "||new.example^\n").expect("write valid source");
        assert_eq!(
            update(&cache, &urls, true).expect("forced update"),
            vec!["||new.example^\n".to_string()]
        );
    }

    #[test]
    fn independent_lists_are_updated_after_a_failure() {
        let dir = TestDir::new();
        let source = dir.0.join("valid.txt");
        fs::write(&source, "||ads.example^\n").expect("write source");
        let urls = vec![
            "http://example.com/list".into(),
            source.to_string_lossy().into_owned(),
        ];
        let cache = dir.0.join("cache");
        assert!(update(&cache, &urls, true).is_err());
        assert_eq!(cached(&cache, &urls), vec!["||ads.example^\n".to_string()]);
    }
}
