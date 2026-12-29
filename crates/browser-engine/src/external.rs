//! Launch Services sends URLs independently of command-line arguments.
use url::Url;

unsafe extern "C" {
    fn ply_next_url(bytes: *mut u8, capacity: usize) -> usize;
}

fn web_link(raw: &str) -> Option<String> {
    if raw.chars().any(char::is_control) || raw.trim() != raw {
        return None;
    }
    let url = Url::parse(raw).ok()?;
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
        let n = unsafe { ply_next_url(bytes.as_mut_ptr(), bytes.len()) };
        if n == 0 {
            return None;
        }
        web_link(std::str::from_utf8(bytes.get(..n)?).ok()?)
    }
}

#[test]
fn external_links_are_never_commands_or_searches() {
    for s in [
        "hello",
        "file:///tmp/x",
        "javascript:void(0)",
        "chrome://settings",
        "https://user@site.test",
        "https://site.test/\n",
        "--private",
        "data:text/html,test",
    ] {
        assert!(web_link(s).is_none());
    }
    assert_eq!(
        web_link("HTTPS://ExAmple.org/a?x=1#b").as_deref(),
        Some("https://example.org/a?x=1#b")
    );
    assert!(web_link("http://localhost:9000/").is_some());
}
