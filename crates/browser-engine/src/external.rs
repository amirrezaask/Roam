//! Launch Services sends URLs independently of command-line arguments.
use url::Url;

unsafe extern "C" {
    fn roam_next_url(bytes: *mut u8, capacity: usize) -> usize;
}

/// Only accept explicit absolute file addresses. URL parsing alone would
/// turn a relative file: reference into a path starting at the filesystem root.
pub fn local_file_url(raw: &str) -> Option<String> {
    let (scheme, path) = raw.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file")
        || !path.starts_with('/')
        || path.starts_with("////")
        || raw.chars().any(char::is_control)
        || path.contains('\\')
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    // The URL parser normalizes localhost to an empty host.
    let path = url.to_file_path().ok()?;
    let bytes = path.as_os_str().as_encoded_bytes();
    (url.host().is_none() && !bytes.starts_with(b"//") && !bytes.contains(&0)).then(|| url.into())
}

fn external_url(raw: &str) -> Option<String> {
    if raw.chars().any(char::is_control) || raw.trim() != raw {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    if url.scheme() == "file" {
        return local_file_url(raw);
    }
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.into())
}

impl super::Engine {
    pub fn external_link(&self) -> Option<String> {
        let mut bytes = [0; 8192];
        // SAFETY: the main-thread queue copies at most capacity bytes into this buffer.
        let n = unsafe { roam_next_url(bytes.as_mut_ptr(), bytes.len()) };
        if n == 0 {
            return None;
        }
        external_url(std::str::from_utf8(bytes.get(..n)?).ok()?)
    }
}

#[test]
fn external_links_are_never_commands_or_searches() {
    for s in [
        "hello",
        "file://remote/tmp/x",
        "javascript:void(0)",
        "chrome://settings",
        "https://user@site.test",
        "https://site.test/\n",
        "--private",
        "data:text/html,test",
    ] {
        assert!(external_url(s).is_none());
    }
    assert_eq!(
        external_url("HTTPS://ExAmple.org/a?x=1#b").as_deref(),
        Some("https://example.org/a?x=1#b")
    );
    assert!(external_url("http://localhost:9000/").is_some());
    assert_eq!(
        external_url("file:///tmp/My%20page.html#intro").as_deref(),
        Some("file:///tmp/My%20page.html#intro")
    );
}
