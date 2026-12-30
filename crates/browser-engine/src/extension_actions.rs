//! Present extension-owned popups outside the workspace and its history.
use super::{extensions::Windows, roam_detach};
use cef::*;
use serde_json::Value as Json;
use std::{
    cell::Cell,
    ffi::{CStr, c_char, c_void},
    path::{Path, PathBuf},
    rc::Rc,
};

const SETTINGS: &str = "extensions.settings";
pub(super) const BITWARDEN: &str = "nngceckbapebfimnlniiiahkandclblb";

#[derive(serde::Serialize, PartialEq)]
struct Action {
    id: String,
    name: String,
    icon: Option<PathBuf>,
    #[serde(skip)]
    url: String,
}

fn asset(root: &Path, path: &str) -> Option<PathBuf> {
    let file = root
        .join(path.trim_start_matches('/'))
        .canonicalize()
        .ok()?;
    let meta = file.metadata().ok()?;
    (file.starts_with(root) && meta.is_file() && meta.len() <= 2_097_152).then_some(file)
}

fn icon_path(icon: &Json) -> Option<&str> {
    icon.as_str().or_else(|| {
        icon.as_object()?
            .iter()
            .filter_map(|(size, path)| {
                Some((size.parse::<u32>().ok()?.abs_diff(32), path.as_str()?))
            })
            .min_by_key(|(delta, _)| *delta)
            .map(|(_, path)| path)
    })
}

fn popup_url(id: &str, path: &str) -> Option<String> {
    if id.len() != 32 || !id.bytes().all(|b| (b'a'..=b'p').contains(&b)) || path.trim().is_empty() {
        return None;
    }
    let origin = format!("chrome-extension://{id}/");
    let url = url::Url::parse(&origin).ok()?.join(path).ok()?;
    url.as_str().starts_with(&origin).then(|| url.into())
}

fn action(profile: &Path, id: &str, entry: &Json) -> Option<Action> {
    // Chromium locations 1, 4 and 8 are installed, unpacked and command-line
    // extensions. Component extensions are internal browser implementation details.
    let location = entry["location"].as_u64()?;
    if !matches!(location, 1 | 4 | 8)
        || entry["state"] == 0
        || entry["blocklist_state"].as_u64().unwrap_or_default() != 0
        || !entry["disable_reasons"].is_null()
            && entry["disable_reasons"] != 0
            && !entry["disable_reasons"]
                .as_array()
                .is_some_and(Vec::is_empty)
    {
        return None;
    }
    let path = Path::new(entry["path"].as_str()?);
    let root = if location == 1 {
        let base = profile.join("Default/Extensions").join(id);
        let root = profile
            .join("Default/Extensions")
            .join(path)
            .canonicalize()
            .ok()?;
        if !root.starts_with(&base) {
            return None;
        }
        root
    } else {
        if !path.is_absolute() {
            return None;
        }
        path.canonicalize().ok()?
    };
    let disk;
    let manifest = if entry["manifest"].is_object() {
        &entry["manifest"]
    } else {
        disk = serde_json::from_slice::<Json>(&std::fs::read(asset(&root, "manifest.json")?).ok()?)
            .ok()?;
        &disk
    };
    let action = manifest
        .get("action")
        .or_else(|| manifest.get("browser_action"))?;
    let url = popup_url(id, action["default_popup"].as_str()?)?;
    let name = if id == BITWARDEN {
        "Bitwarden"
    } else {
        ["name", "short_name"]
            .iter()
            .filter_map(|k| manifest[*k].as_str())
            .find(|s| !s.starts_with("__MSG_") && !s.is_empty())
            .or_else(|| root.file_name()?.to_str())
            .unwrap_or(id)
    };
    let icon = icon_path(&action["default_icon"])
        .or_else(|| icon_path(&manifest["icons"]))
        .and_then(|path| asset(&root, path));
    Some(Action {
        id: id.into(),
        name: name.into(),
        icon,
        url,
    })
}

wrap_preference_observer! {
    struct Changed { dirty:Rc<Cell<bool>>, }
    impl PreferenceObserver {
        fn on_preference_changed(&self,_name:Option<&CefString>){self.dirty.set(true);}
    }
}

unsafe extern "C" {
    fn roam_extension_actions(bytes: *const u8, len: usize);
    fn roam_extension_probe_host() -> bool;
    fn roam_extension_probe() -> bool;
    fn roam_extension_click() -> *const c_char;
    fn roam_extension_show(width: i32, height: i32) -> *mut c_void;
    fn roam_extension_visible() -> bool;
    fn roam_extension_close();
}

#[derive(Default)]
pub(super) struct Toolbar {
    observer: Option<Registration>,
    dirty: Rc<Cell<bool>>,
    items: Vec<Action>,
    popup: Option<Browser>,
}

impl Toolbar {
    pub(super) fn watch(&mut self, context: &RequestContext) {
        let mut observer = Changed::new(self.dirty.clone());
        self.observer =
            context.add_preference_observer(Some(&CefString::from(SETTINGS)), Some(&mut observer));
        self.dirty.set(true);
    }

    pub(super) fn watching(&self) -> bool {
        self.observer.is_some()
    }
    pub(super) fn fixture_ready(&self, id: &str) -> bool {
        self.items.first().is_some_and(|item| item.id == id)
    }
    pub(super) fn probe(&self, close: bool) {
        // SAFETY: the isolated UI checks drive the native toolbar on the main thread.
        unsafe {
            if close {
                assert!(self.popup.is_some() && roam_extension_visible());
                assert!(roam_extension_probe_host());
                roam_extension_close();
            } else {
                assert!(roam_extension_probe());
            }
        }
    }

    fn refresh(&mut self, profile: &Path) {
        let Some(mut prefs) = request_context_get_global_context()
            .and_then(|c| c.preference(Some(&CefString::from(SETTINGS))))
        else {
            return;
        };
        let raw = CefString::from(&write_json(Some(&mut prefs), JsonWriterOptions::default()))
            .to_string();
        let Ok(entries) = serde_json::from_str::<serde_json::Map<String, Json>>(&raw) else {
            return;
        };
        let mut items: Vec<_> = entries
            .iter()
            .filter_map(|(id, e)| action(profile, id, e))
            .collect();
        items.sort_by_key(|a| (a.id != BITWARDEN, a.name.to_lowercase()));
        if items == self.items {
            return;
        }
        self.dismiss();
        self.items = items;
        let data = serde_json::to_vec(&self.items).unwrap();
        // SAFETY: AppKit copies the serialized metadata synchronously on the UI thread.
        unsafe { roam_extension_actions(data.as_ptr(), data.len()) };
    }

    pub(super) fn pump(&mut self, profile: &Path, windows: &Windows) {
        if self.dirty.replace(false) {
            self.refresh(profile);
        }
        // SAFETY: AppKit owns the popover and the selected ID on this thread.
        if self.popup.is_some() && !unsafe { roam_extension_visible() } {
            self.dismiss();
        }
        // SAFETY: retained by AppKit until the next poll.
        let ptr = unsafe { roam_extension_click() };
        if ptr.is_null() {
            return;
        }
        // SAFETY: non-null UTF8String is NUL terminated and remains live for this lookup.
        let id = unsafe { CStr::from_ptr(ptr) }.to_bytes();
        self.dismiss();
        let Some(item) = self.items.iter().find(|a| a.id.as_bytes() == id) else {
            return;
        };
        let bounds = Rect {
            x: 0,
            y: 0,
            width: 400,
            height: 600,
        };
        // SAFETY: AppKit retains the popover's content view until dismissal.
        let parent = unsafe { roam_extension_show(bounds.width, bounds.height) };
        if parent.is_null() {
            return;
        }
        self.popup = windows.popup(parent, bounds, &item.url);
        if let Some(host) = self.popup.as_ref().and_then(ImplBrowser::host) {
            host.set_focus(1);
        } else {
            self.dismiss();
        }
    }

    fn dismiss(&mut self) {
        if let Some(browser) = self.popup.take()
            && browser.is_valid() != 0
            && let Some(host) = browser.host()
        {
            // SAFETY: detach the live Alloy child before releasing its AppKit parent.
            unsafe { roam_detach(host.window_handle()) };
        }
        // SAFETY: called on the main thread after detaching any live browser.
        unsafe { roam_extension_close() };
    }

    pub(super) fn stop(&mut self) {
        self.observer = None;
        self.dismiss();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_popup_to_its_extension() {
        assert_eq!(
            popup_url(BITWARDEN, "popup/index.html").unwrap(),
            format!("chrome-extension://{BITWARDEN}/popup/index.html")
        );
        for bad in [
            "",
            "//other/popup",
            "https://example.com",
            "javascript:alert(1)",
            "data:text/html,test",
        ] {
            assert!(popup_url(BITWARDEN, bad).is_none());
        }
    }
    #[test]
    fn store_action_requires_enabled_popup_and_scoped_icon() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("roam-actions-{}", std::process::id()));
        let relative = format!("{BITWARDEN}/1.0_0");
        let base = root.join("Default/Extensions").join(&relative);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("icon.png"), []).unwrap();
        std::fs::write(base.parent().unwrap().join("outside.png"), []).unwrap();
        let mut entry = serde_json::json!({"location":1,"path":relative,"disable_reasons":[],
            "manifest":{"name":"__MSG_name__","action":{"default_popup":"popup/index.html","default_icon":"icon.png"}}});
        let item = action(&root, BITWARDEN, &entry).unwrap();
        assert_eq!(item.name, "Bitwarden");
        assert_eq!(item.icon, Some(base.join("icon.png")));
        entry["manifest"]["action"]["default_icon"] = "../outside.png".into();
        assert!(action(&root, BITWARDEN, &entry).unwrap().icon.is_none());
        entry["disable_reasons"] = serde_json::json!([1]);
        assert!(action(&root, BITWARDEN, &entry).is_none());
        entry["disable_reasons"] = Json::Null;
        entry["manifest"]["action"]["default_popup"] = Json::Null;
        assert!(action(&root, BITWARDEN, &entry).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn icon_prefers_retina_size() {
        assert_eq!(
            icon_path(&serde_json::json!({"16":"small","32":"best","128":"large"})),
            Some("best")
        );
    }
}
