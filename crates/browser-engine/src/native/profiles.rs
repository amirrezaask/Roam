// Chrome's Local State supplies display names and ordering only. Paths always
// come from entries in the selected directory, and symlinks are not followed.
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSFont, NSFontDescriptor, NSFontFamilyAttribute, NSFontTraitsAttribute, NSFontWeightTrait,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};
use serde_json::Value;

const STATE_LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(super) struct ChromeProfile {
    pub(super) name: String,
    pub(super) path: PathBuf,
    pub(super) history: bool,
    pub(super) bookmarks: bool,
}

fn regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

fn state(path: &Path) -> Value {
    let path = path.join("Local State");
    if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= STATE_LIMIT) {
        return Value::Null;
    }
    let mut bytes = Vec::new();
    if fs::File::open(path)
        .and_then(|f| f.take(STATE_LIMIT + 1).read_to_end(&mut bytes))
        .is_err()
        || bytes.len() as u64 > STATE_LIMIT
    {
        return Value::Null;
    }
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

// Compare digit runs numerically without parsing into a bounded integer.
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    while !a.is_empty() && !b.is_empty() {
        let digit_a = a[0].is_ascii_digit();
        let digit_b = b[0].is_ascii_digit();
        let na = a
            .iter()
            .take_while(|c| c.is_ascii_digit() == digit_a)
            .count();
        let nb = b
            .iter()
            .take_while(|c| c.is_ascii_digit() == digit_b)
            .count();
        let (aa, rest_a) = a.split_at(na);
        let (bb, rest_b) = b.split_at(nb);
        let order = if digit_a && digit_b {
            let trim = |s: &[u8]| s.iter().position(|c| *c != b'0').unwrap_or(s.len());
            let aa = &aa[trim(aa)..];
            let bb = &bb[trim(bb)..];
            aa.len().cmp(&bb.len()).then_with(|| aa.cmp(bb))
        } else {
            aa.iter()
                .map(u8::to_ascii_lowercase)
                .cmp(bb.iter().map(u8::to_ascii_lowercase))
        };
        if order != Ordering::Equal {
            return order;
        }
        a = rest_a;
        b = rest_b;
    }
    a.len().cmp(&b.len())
}

pub(super) fn discover(root: &Path) -> Vec<ChromeProfile> {
    let state = state(root);
    let metadata = &state["profile"];
    let cache = &metadata["info_cache"];
    let last = metadata["last_used"].as_str();
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut entries: Vec<_> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            entry
                .file_name()
                .into_string()
                .ok()
                .map(|name| (name, entry.path()))
        })
        .collect();
    entries.sort_by(|(a, _), (b, _)| natural_cmp(a, b).then_with(|| a.cmp(b)));
    let mut profiles = Vec::new();
    let mut names = BTreeSet::new();
    for (key, path) in entries {
        if key.starts_with('.') || key == "Guest Profile" || key == "System Profile" {
            continue;
        }
        if key != "Default" && !key.starts_with("Profile ") && cache.get(&key).is_none() {
            continue;
        }
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let history = regular_file(&path.join("History"));
        let bookmarks = regular_file(&path.join("Bookmarks"));
        if !history && !bookmarks {
            continue;
        }
        let mut name = cache[&key]["name"]
            .as_str()
            .filter(|n| !n.is_empty())
            .unwrap_or(&key)
            .to_owned();
        if names.contains(&name) {
            name = format!("{name} ({key})");
        }
        names.insert(name.clone());
        let profile = ChromeProfile {
            name,
            path,
            history,
            bookmarks,
        };
        if last == Some(key.as_str()) {
            profiles.insert(0, profile);
        } else {
            profiles.push(profile);
        }
    }
    profiles
}

fn font_for(family: &str, size: f64, weight: f64) -> Retained<NSFont> {
    if family == "Monospaced" {
        return NSFont::monospacedSystemFontOfSize_weight(size, weight);
    }
    if family == "Anthropic Sans" {
        let name = NSString::from_str(family);
        let number = NSNumber::new_f64(weight);
        // SAFETY: AppKit exports these immutable font attribute keys.
        let (family_key, traits_key, weight_key) = unsafe {
            (
                NSFontFamilyAttribute,
                NSFontTraitsAttribute,
                NSFontWeightTrait,
            )
        };
        let traits = NSDictionary::<NSString, AnyObject>::from_slices(&[weight_key], &[&number]);
        let attrs = NSDictionary::<NSString, AnyObject>::from_slices(
            &[family_key, traits_key],
            &[&name, &traits],
        );
        // SAFETY: The dictionary contains the family and traits attributes
        // documented for NSFontDescriptor, with an NSNumber weight trait.
        let descriptor =
            unsafe { NSFontDescriptor::fontDescriptorWithFontAttributes(Some(&attrs)) };
        if let Some(font) = NSFont::fontWithDescriptor_size(&descriptor, size)
            && font.familyName().is_some_and(|n| n.to_string() == family)
        {
            return font;
        }
    }
    NSFont::systemFontOfSize_weight(size, weight)
}

pub(super) fn font(size: f64, weight: f64) -> Retained<NSFont> {
    let settings = super::settings::snapshot();
    font_for(
        settings["look"]["font"]
            .as_str()
            .unwrap_or("Anthropic Sans"),
        size,
        weight,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "roam-chrome-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, AtomicOrdering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn profile(&self, name: &str, files: &[&str]) {
            let dir = self.0.join(name);
            fs::create_dir(&dir).unwrap();
            for file in files {
                fs::write(dir.join(file), b"").unwrap();
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn chrome_discovery_and_settings_data() {
        let f = Fixture::new();
        f.profile("Default", &["History", "Bookmarks"]);
        f.profile("Profile 2", &["History"]);
        f.profile("Profile 10", &["Bookmarks"]);
        f.profile("Guest Profile", &["History"]);
        f.profile("System Profile", &["History"]);
        f.profile(".hidden", &["History"]);
        f.profile("Profile empty", &[]);
        fs::write(
            f.0.join("Local State"),
            br#"{"profile":{"last_used":"Profile 2","info_cache":{"Profile 2":{"name":"Work"},"Default":{"name":"Work"},"../outside":{"name":"Outside"}}}}"#,
        ).unwrap();
        let profiles = discover(&f.0);
        assert_eq!(profiles.len(), 3);
        assert_eq!(profiles[0].name, "Work (Profile 2)");
        assert_eq!(profiles[0].path, f.0.join("Profile 2"));
        assert!(profiles[0].history && !profiles[0].bookmarks);
        assert_eq!(profiles[1].name, "Work");
        assert!(profiles[1].history && profiles[1].bookmarks);
        assert_eq!(profiles[2].name, "Profile 10");
        assert!(!profiles[2].history && profiles[2].bookmarks);
        fs::write(f.0.join("Local State"), b"invalid").unwrap();
        let profiles = discover(&f.0);
        assert_eq!(profiles[0].name, "Default");
        assert_eq!(profiles[1].name, "Profile 2");
        assert_eq!(profiles[2].name, "Profile 10");
        fs::remove_file(f.0.join("Profile 2/History")).unwrap();
        assert_eq!(discover(&f.0).len(), 2);
    }

    #[test]
    fn chrome_discovery_rejects_symlinks_and_large_state() {
        use std::os::unix::fs::symlink;
        let f = Fixture::new();
        f.profile("Default", &[]);
        f.profile("Profile 1", &["History"]);
        symlink(f.0.join("Profile 1/History"), f.0.join("Default/History")).unwrap();
        symlink(f.0.join("Profile 1"), f.0.join("Profile 2")).unwrap();
        let state = fs::File::create(f.0.join("Local State")).unwrap();
        state.set_len(STATE_LIMIT + 1).unwrap();
        let profiles = discover(&f.0);
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].name, "Profile 1");
    }

    #[test]
    fn chrome_interface_font_selection() {
        for family in ["Anthropic Sans", "System", "Monospaced", "unknown"] {
            let font = font_for(family, 18.0, 0.3);
            assert_eq!(font.pointSize(), 18.0);
        }
        assert!(font_for("Monospaced", 18.0, 0.3).isFixedPitch());
        let system = NSFont::systemFontOfSize_weight(18.0, 0.3)
            .fontName()
            .to_string();
        assert_eq!(font_for("System", 18.0, 0.3).fontName().to_string(), system);
        assert_eq!(
            font_for("unknown", 18.0, 0.3).fontName().to_string(),
            system
        );
    }
}
