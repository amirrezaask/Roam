use super::sidebar::{Group, Link};
use super::*;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const VERSION: u32 = 1;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_BOOKMARKS: usize = 10_000;
const MAX_GROUPS: usize = 1_000;
const MAX_LINKS: usize = 20_000;
const MAX_TEXT: usize = 4_096;
const MAX_URL: usize = 2_048;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    version: u32,
    bookmarks: Vec<Bookmark>,
    groups: Vec<SavedGroup>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bookmark {
    url: String,
    title: String,
    tags: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedGroup {
    name: String,
    color: usize,
    icon: usize,
    links: Vec<SavedLink>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedLink {
    name: String,
    url: String,
}

fn text_ok(text: &str) -> bool {
    text.len() <= MAX_TEXT && !text.chars().any(char::is_control)
}

// Only ordinary public web addresses are portable. Queries, fragments, user
// information, encoded paths and common secret-bearing paths remain local.
fn portable_url(value: &str) -> bool {
    if value == HOME {
        return true;
    }
    if value.len() > MAX_URL
        || !value.is_ascii()
        || value
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        || value.contains(['?', '#', '@', '%', '\\'])
    {
        return false;
    }
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || (url.as_str() != value && url.as_str().strip_suffix('/') != Some(value))
    {
        return false;
    }
    let Some(url::Host::Domain(host)) = url.host() else {
        return false;
    };
    const SENSITIVE: &[&str] = &[
        "auth",
        "oauth",
        "token",
        "tokens",
        "secret",
        "secrets",
        "session",
        "sessions",
        "password",
        "reset",
        "login",
        "verify",
        "invite",
        "key",
        "apikey",
        "credential",
        "credentials",
    ];
    let host = host.to_ascii_lowercase();
    if !host.contains('.')
        || host.ends_with('.')
        || [".local", ".localhost", ".internal", ".lan", ".home"]
            .iter()
            .any(|suffix| host.ends_with(suffix))
        || host.split('.').any(|label| label.len() > 32)
        || host
            .split(['.', '-', '_'])
            .any(|word| SENSITIVE.contains(&word))
    {
        return false;
    }
    url.path().split('/').all(|segment| {
        let lower = segment.to_ascii_lowercase();
        segment.len() <= 32
            && segment
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            && segment.chars().filter(char::is_ascii_digit).count() <= 8
            && !lower
                .split(['-', '_', '.'])
                .any(|word| SENSITIVE.contains(&word))
    })
}

fn bookmark_ok(bookmark: &Bookmark) -> bool {
    bookmark.url != HOME
        && portable_url(&bookmark.url)
        && text_ok(&bookmark.title)
        && text_ok(&bookmark.tags)
}

fn group_ok(group: &SavedGroup) -> bool {
    !group.name.trim().is_empty()
        && text_ok(&group.name)
        && group.color < 6
        && group.icon < 4
        && group
            .links
            .iter()
            .all(|link| text_ok(&link.name) && portable_url(&link.url))
}

fn local_group(group: &Group, links: &[Link]) -> SavedGroup {
    SavedGroup {
        name: group.name.clone(),
        color: group.color,
        icon: group.icon,
        links: links
            .iter()
            .map(|link| SavedLink {
                name: link.name.clone(),
                url: link.url.clone(),
            })
            .collect(),
    }
}

fn read_bookmarks(db: &Connection) -> Result<Vec<Bookmark>, String> {
    let mut statement = db
        .prepare("SELECT url, title, tags FROM bookmarks ORDER BY url")
        .map_err(|e| e.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok(Bookmark {
                url: row.get(0)?,
                title: row.get(1)?,
                tags: row.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| e.to_string())
}

fn check(snapshot: &Snapshot) -> Result<(), String> {
    if snapshot.version != VERSION {
        return Err("Unsupported portable library version".into());
    }
    if snapshot.bookmarks.len() > MAX_BOOKMARKS || snapshot.groups.len() > MAX_GROUPS {
        return Err("Portable library contains too many items".into());
    }
    let mut urls = BTreeSet::new();
    for bookmark in &snapshot.bookmarks {
        if !bookmark_ok(bookmark) || !urls.insert(&bookmark.url) {
            return Err("Invalid or duplicate portable bookmark".into());
        }
    }
    let mut names = BTreeSet::new();
    let mut links = 0usize;
    for group in &snapshot.groups {
        links = links.saturating_add(group.links.len());
        if links > MAX_LINKS || !group_ok(group) || !names.insert(&group.name) {
            return Err("Invalid or duplicate portable group".into());
        }
    }
    Ok(())
}

fn decode(bytes: &[u8]) -> Result<Snapshot, String> {
    if bytes.len() > MAX_BYTES {
        return Err("Portable library exceeds the size limit".into());
    }
    let snapshot: Snapshot = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    check(&snapshot)?;
    Ok(snapshot)
}

pub(super) fn export(ws: &Workspace) -> Result<Vec<u8>, String> {
    if browser_engine::private_window() {
        return Err("Portable libraries are unavailable in private windows".into());
    }
    let db = ws.bookmarks.connection().map_err(|e| e.to_string())?;
    let bookmarks = read_bookmarks(db)?
        .into_iter()
        .filter(bookmark_ok)
        .collect();
    // A group with any nonportable link stays entirely local.
    let groups = ws
        .side
        .library
        .saved
        .iter()
        .map(|(group, links)| local_group(group, links))
        .filter(group_ok)
        .collect();
    let snapshot = Snapshot {
        version: VERSION,
        bookmarks,
        groups,
    };
    check(&snapshot)?;
    let bytes = serde_json::to_vec_pretty(&snapshot).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err("Portable library exceeds the size limit".into());
    }
    Ok(bytes)
}

pub(super) fn validate(bytes: &[u8]) -> Result<(), String> {
    decode(bytes).map(|_| ())
}

// Replace the portable subset. Local-only records are retained, and any
// collision with them aborts the import before writing.
pub(super) fn import(ws: &mut Workspace, bytes: &[u8]) -> Result<(), String> {
    if browser_engine::private_window() {
        return Err("Portable libraries are unavailable in private windows".into());
    }
    let snapshot = decode(bytes)?;
    let db = ws.bookmarks.connection().map_err(|e| e.to_string())?;
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
    let existing = read_bookmarks(&tx)?;
    let local_urls: BTreeSet<_> = existing
        .iter()
        .filter(|bookmark| !bookmark_ok(bookmark))
        .map(|bookmark| bookmark.url.as_str())
        .collect();
    if snapshot
        .bookmarks
        .iter()
        .any(|bookmark| local_urls.contains(bookmark.url.as_str()))
    {
        return Err("A bookmark conflicts with a local-only bookmark".into());
    }
    let mut saved: Vec<_> = ws
        .side
        .library
        .saved
        .iter()
        .filter(|(group, links)| !group_ok(&local_group(group, links)))
        .cloned()
        .collect();
    if snapshot
        .groups
        .iter()
        .any(|incoming| saved.iter().any(|(local, _)| local.name == incoming.name))
    {
        return Err("A group conflicts with a local-only saved group".into());
    }
    for bookmark in existing.iter().filter(|bookmark| bookmark_ok(bookmark)) {
        tx.execute("DELETE FROM bookmarks WHERE url = ?1", [&bookmark.url])
            .map_err(|e| e.to_string())?;
    }
    for bookmark in &snapshot.bookmarks {
        tx.execute(
            "INSERT INTO bookmarks(url, title, tags) VALUES (?1, ?2, ?3)",
            params![bookmark.url, bookmark.title, bookmark.tags],
        )
        .map_err(|e| e.to_string())?;
    }
    for group in snapshot.groups {
        saved.push((
            Group {
                id: ws.side.key(),
                name: group.name,
                color: group.color,
                icon: group.icon,
                collapsed: false,
            },
            group
                .links
                .into_iter()
                .map(|link| Link {
                    name: link.name,
                    url: link.url,
                })
                .collect(),
        ));
    }
    let previous = std::mem::replace(&mut ws.side.library.saved, saved);
    if let Err(error) = ws.side.save() {
        ws.side.library.saved = previous;
        return Err(format!("Could not save groups: {error}"));
    }
    if let Err(error) = tx.commit() {
        ws.side.library.saved = previous;
        let rollback = ws.side.save();
        return Err(match rollback {
            Ok(()) => format!("Could not save bookmarks: {error}"),
            Err(rollback) => {
                format!("Could not save bookmarks: {error}; could not restore groups: {rollback}")
            }
        });
    }
    ws.bookmarks.changed();
    Ok(())
}

impl Workspace {
    pub(super) fn portable_revision(&self) -> (u64, u64) {
        (self.bookmarks.revision(), self.side.revision())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bookmark(ws: &mut Workspace, url: &str, title: &str) {
        ws.bookmarks.pending = Some((url.into(), title.into()));
        ws.bookmarks.save("research").unwrap();
    }

    fn group(ws: &mut Workspace, name: &str, urls: &[&str]) {
        let id = ws.side.key();
        ws.side.library.saved.push((
            Group {
                id,
                name: name.into(),
                color: 2,
                icon: 1,
                collapsed: false,
            },
            urls.iter()
                .map(|url| Link {
                    name: "Page".into(),
                    url: (*url).into(),
                })
                .collect(),
        ));
    }

    #[test]
    fn export_omits_local_secrets_and_live_state() {
        let mut ws = Workspace::new();
        bookmark(&mut ws, "https://example.org/article", "Portable");
        for (url, title) in [
            ("https://user:password@example.org/", "Credential"),
            ("https://example.org/?token=sentinel", "Query"),
            ("https://example.org/#sentinel", "Fragment"),
            ("https://example.org/reset/sentinel", "Reset"),
            ("https://sentinel-secret.example.org/", "Host"),
            ("https://example.org/token/../public", "Normalized"),
            ("http://private.local./", "Local domain"),
            ("http://localhost/private", "Local"),
            ("file:///sentinel", "File"),
        ] {
            bookmark(&mut ws, url, title);
        }
        group(&mut ws, "Public group", &["https://example.org/article"]);
        group(
            &mut ws,
            "Mixed private group",
            &[
                "https://example.org/article",
                "https://example.org/?token=sentinel",
            ],
        );
        let Pane::Browser(nav) = ws.panes.get_mut(&0).unwrap() else {
            unreachable!()
        };
        nav.url = "https://example.org/live-sentinel".into();
        let bytes = export(&ws).unwrap();
        let json = String::from_utf8(bytes.clone()).unwrap();
        assert!(json.contains("Portable") && json.contains("Public group"));
        for excluded in [
            "password",
            "sentinel",
            "Credential",
            "Query",
            "Fragment",
            "Reset",
            "Local",
            "Mixed private group",
            "live-sentinel",
            "Normalized",
            "Local domain",
        ] {
            assert!(!json.contains(excluded), "{excluded}");
        }
        validate(&bytes).unwrap();
    }

    #[test]
    fn import_replaces_only_portable_records() {
        let mut source = Workspace::new();
        bookmark(&mut source, "https://example.org/new", "New");
        group(&mut source, "New group", &["https://example.org/new"]);
        let bytes = export(&source).unwrap();

        let mut target = Workspace::new();
        bookmark(&mut target, "https://example.org/old", "Old");
        bookmark(&mut target, "https://example.org/?token=sentinel", "Local");
        group(&mut target, "Old group", &["https://example.org/old"]);
        group(
            &mut target,
            "Local group",
            &["https://example.org/?token=sentinel"],
        );
        let revision = target.portable_revision();
        import(&mut target, &bytes).unwrap();
        assert_ne!(target.portable_revision(), revision);
        let bookmarks = read_bookmarks(target.bookmarks.connection().unwrap()).unwrap();
        assert!(bookmarks.iter().any(|b| b.title == "New"));
        assert!(bookmarks.iter().any(|b| b.title == "Local"));
        assert!(!bookmarks.iter().any(|b| b.title == "Old"));
        let names: Vec<_> = target
            .side
            .library
            .saved
            .iter()
            .map(|(g, _)| g.name.as_str())
            .collect();
        assert_eq!(names, ["Local group", "New group"]);
    }

    #[test]
    fn malformed_or_conflicting_import_leaves_state_unchanged() {
        let mut source = Workspace::new();
        group(&mut source, "Collision", &["https://example.org/public"]);
        let bytes = export(&source).unwrap();
        let mut target = Workspace::new();
        bookmark(&mut target, "https://example.org/old", "Old");
        group(
            &mut target,
            "Collision",
            &["https://example.org/?secret=sentinel"],
        );
        let before = export(&target).unwrap();
        let revision = target.portable_revision();
        assert!(import(&mut target, &bytes).is_err());
        assert_eq!(export(&target).unwrap(), before);
        assert_eq!(target.side.library.saved[0].0.name, "Collision");
        assert_eq!(target.portable_revision(), revision);

        let invalid = br#"{"version":1,"bookmarks":[{"url":"https://example.org/?token=x","title":"","tags":""}],"groups":[]}"#;
        assert!(validate(invalid).is_err());
        assert!(import(&mut target, invalid).is_err());
        assert!(validate(br#"{"version":1,"bookmarks":[],"groups":[],"session":{}}"#).is_err());
        assert!(validate(br#"{"version":2,"bookmarks":[],"groups":[]}"#).is_err());
        assert!(validate(&vec![b' '; MAX_BYTES + 1]).is_err());
        assert_eq!(export(&target).unwrap(), before);
    }

    #[test]
    fn sqlite_failure_rolls_back_without_changing_groups() {
        let mut source = Workspace::new();
        bookmark(&mut source, "https://example.org/new", "New");
        group(&mut source, "New group", &["https://example.org/new"]);
        let bytes = export(&source).unwrap();
        let mut target = Workspace::new();
        bookmark(&mut target, "https://example.org/old", "Old");
        group(&mut target, "Old group", &["https://example.org/old"]);
        target.bookmarks.connection().unwrap().execute_batch(
            "CREATE TRIGGER reject_import BEFORE INSERT ON bookmarks BEGIN SELECT RAISE(FAIL, 'test'); END;"
        ).unwrap();
        let before = export(&target).unwrap();
        assert!(import(&mut target, &bytes).is_err());
        assert_eq!(export(&target).unwrap(), before);
    }
}
