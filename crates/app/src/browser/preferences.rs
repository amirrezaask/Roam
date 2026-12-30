use objc2::rc::Retained;
use objc2_app_kit::{NSColor, NSFont};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

// Register bundled fonts for this process before creating AppKit controls.
pub(super) fn register_fonts(dir: &Path) {
    use std::{ffi::c_void, os::unix::ffi::OsStrExt, ptr};

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: *const c_void,
            bytes: *const u8,
            length: isize,
            is_directory: u8,
        ) -> *const c_void;
        fn CFRelease(value: *const c_void);
    }
    #[link(name = "CoreText", kind = "framework")]
    unsafe extern "C" {
        fn CTFontManagerRegisterFontsForURL(
            url: *const c_void,
            scope: u32,
            error: *mut *const c_void,
        ) -> u8;
    }

    for name in ["AnthropicSans.ttf", "AnthropicSans-Italic.ttf"] {
        let path = dir.join(name);
        if !path.is_file() {
            continue;
        }
        let bytes = path.as_os_str().as_bytes();
        // SAFETY: The URL constructor copies the path bytes. Release its owned result
        // after CoreText has registered the font for this process (scope 1).
        unsafe {
            let url = CFURLCreateFromFileSystemRepresentation(
                ptr::null(),
                bytes.as_ptr(),
                bytes.len() as isize,
                0,
            );
            if !url.is_null() {
                CTFontManagerRegisterFontsForURL(url, 1, ptr::null_mut());
                CFRelease(url);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    r: f64,
    g: f64,
    b: f64,
    a: f64,
}

impl Color {
    pub fn srgb(rgb: u32) -> Self {
        Self {
            r: f64::from((rgb >> 16) & 255) / 255.,
            g: f64::from((rgb >> 8) & 255) / 255.,
            b: f64::from(rgb & 255) / 255.,
            a: 1.,
        }
    }

    pub fn alpha(self, a: f32) -> Self {
        Self {
            a: f64::from(a),
            ..self
        }
    }

    pub fn ns(self) -> Retained<NSColor> {
        NSColor::colorWithSRGBRed_green_blue_alpha(self.r, self.g, self.b, self.a)
    }
}

#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: Color,
    pub text: Color,
    pub text_secondary: Color,
    pub control_off: Color,
}

#[derive(Serialize)]
pub struct Command {
    pub name: String,
    pub code: i32,
    category: &'static str,
    default: String,
}
fn commands() -> Vec<Command> {
    let mut rows = Vec::new();
    let mut add = |category, name: String, code, default: String| {
        rows.push(Command {
            category,
            name,
            code,
            default,
        })
    };
    for (category, items) in [
        (
            "Library",
            &[
                ("Bookmark Page", 57, "⌘B"),
                ("Search Bookmarks", 58, "⇧⌘B"),
                ("Search History", 59, "⌘Y"),
                ("New Private Window", 60, "⇧⌘N"),
                ("Downloads", 61, "⌘J"),
                ("Downloads Manager", 62, "⇧⌘J"),
                ("Save Page", 63, "⇧⌘S"),
                ("Remove Bookmark", 64, ""),
            ][..],
        ),
        (
            "Tabs",
            &[
                ("New Tab", 33, "⌘T"),
                ("New Group", 34, "⇧⌘G"),
                ("Rename Tab", 35, "⌥⌘L"),
                ("Toggle Sidebar", 28, "⌘S"),
                ("Next Tab", 27, "⇧⌘]"),
                ("Previous Tab", 26, "⇧⌘["),
                ("Close Tab", 29, "⇧⌘W"),
                ("Find Tab", 37, ""),
                ("Find Group", 38, ""),
            ][..],
        ),
        (
            "Navigation",
            &[
                ("Command Palette", 36, "⇧⌘P"),
                ("Open Address", 1, "⌘L"),
                ("Find on Page", 139, "⌘F"),
                ("Next Match", 141, "⌘G"),
                ("Previous Match", 142, "⇧⌘G"),
                ("Privacy", 65, "⌥⌘P"),
                ("Git Sync", 66, ""),
                ("Back", 2, "⌘["),
                ("Forward", 3, "⌘]"),
                ("Reload", 4, "⌘R"),
                ("Stop Loading", 67, ""),
                ("Developer Tools", 5, "⌥⌘I"),
            ],
        ),
        (
            "Panes",
            &[
                ("New Agent Pane", 133, "⌃⌘A"),
                ("New Conversation", 134, ""),
                ("Conversation History", 135, ""),
                ("Agent Activity", 136, ""),
                ("Stop Agent Turn", 137, ""),
                ("New Terminal Pane", 110, "⌃⌘T"),
                ("Find in Terminal", 111, ""),
                ("Clear Terminal", 112, ""),
                ("Terminal Directory", 113, ""),
                ("Terminal Passthrough", 114, "⌃⌘Y"),
                ("Previous Prompt", 115, ""),
                ("Select Last Output", 116, ""),
                ("Copy Last Command", 117, ""),
                ("Search All Terminals", 118, "⌃⇧⌘F"),
                ("New Browser Pane", 68, "⌃⌘B"),
                ("Choose Pane Type", 69, "⌃⌘P"),
                ("Split Right", 13, "⌘D"),
                ("Split Down", 14, "⇧⌘D"),
                ("Zoom In", 77, "⌘="),
                ("Zoom Out", 78, "⌘-"),
                ("Actual Size", 79, "⌘0"),
                ("Zoom Pane", 16, "⇧⌘Return"),
                ("Close Pane", 15, "⌘W"),
                ("Restore Closed Pane", 17, "⇧⌘T"),
                ("Rotate", 19, "⌥⌘R"),
                ("Equalize Panes", 20, "⌥⌘="),
                ("Duplicate Pane", 21, "⌥⌘D"),
                ("Extract Pane", 22, "⌥⌘T"),
                ("Merge", 23, "⌥⌘M"),
                ("Detach Pane", 24, "⌥⌘N"),
                ("Cycle Motion", 25, "⌥⌘A"),
            ],
        ),
    ] {
        for &(name, code, key) in items {
            add(category, name.into(), code, key.into());
        }
    }
    for (verb, base, prefix) in [
        ("Focus", 40, "⌥⌘"),
        ("Move", 44, "⌥⇧⌘"),
        ("Swap", 48, "⌃⌥"),
        ("Resize", 52, "⌃⌥⇧"),
    ] {
        for (i, (direction, key)) in ["Left", "Right", "Down", "Up"]
            .into_iter()
            .zip("←→↓↑".chars())
            .enumerate()
        {
            add(
                "Layout",
                format!("{verb} {direction}"),
                base + i as i32,
                format!("{prefix}{key}"),
            );
        }
    }
    for i in 1..=9 {
        add("Tabs", format!("Tab {i}"), 99 + i, format!("⌘{i}"));
    }
    if !super::TAB_GROUPS {
        rows.retain(|c| !matches!(c.code, 34 | 38));
    }
    rows
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    #[serde(deserialize_with = "split_preference")]
    pub split: String,
    mode: String,
    pub tabs: String,
    pub topics: String,
    accent: String,
    background: String,
    #[serde(alias = "mono", deserialize_with = "interface_font")]
    pub font: String,
    pub start_page: String,
    pub size: u8,
    pub density: String,
    pub tint: u8,
    pub blur: u8,
    pub gap: u8,
    pub radius: u8,
    pub motion: String,
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            split: "Browser".into(),
            mode: "System".into(),
            tabs: "Vertical".into(),
            topics: "Automatically Create Topics".into(),
            accent: "#0A84FF".into(),
            background: String::new(),
            font: "System".into(),
            start_page: "Plain".into(),
            size: 13,
            density: "Regular".into(),
            tint: 2,
            blur: 0,
            gap: 8,
            radius: 10,
            motion: "Normal".into(),
        }
    }
}
fn rgb(s: &str) -> Option<u32> {
    s.strip_prefix('#')
        .filter(|v| v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|v| u32::from_str_radix(v, 16).ok())
}
fn interface_font<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum SavedFont {
        Name(String),
        Mono(bool),
    }
    Ok(match SavedFont::deserialize(d)? {
        SavedFont::Name(name) => name,
        SavedFont::Mono(true) => "Monospaced".into(),
        SavedFont::Mono(false) => "Anthropic Sans".into(),
    })
}

fn split_preference<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let value = String::deserialize(d)?;
    Ok(if value == "Ask" {
        "Browser".into()
    } else {
        value
    })
}

impl Appearance {
    fn validate(&self) -> Result<(), String> {
        if !matches!(
            self.split.as_str(),
            "Browser" | "Terminal" | "Agent" | "Same type"
        ) || !matches!(self.mode.as_str(), "System" | "Light" | "Dark")
            || !matches!(self.tabs.as_str(), "Vertical" | "Horizontal")
            || !matches!(
                self.topics.as_str(),
                "Automatically Create Topics" | "Show Related Tabs" | "Never"
            )
            || !matches!(
                self.font.as_str(),
                "Anthropic Sans" | "System" | "Monospaced"
            )
            || !matches!(self.start_page.as_str(), "Plain" | "Mountains")
            || !matches!(self.motion.as_str(), "Normal" | "Fast" | "Off")
            || !matches!(self.density.as_str(), "Compact" | "Regular" | "Relaxed")
            || rgb(&self.accent).is_none()
            || (!self.background.is_empty() && rgb(&self.background).is_none())
            || !(11..=17).contains(&self.size)
            || self.tint > 20
            || self.blur > 32
            || !(4..=24).contains(&self.gap)
            || self.radius > 24
        {
            return Err("Invalid theme option, range or #RRGGBB color".into());
        }
        Ok(())
    }
}
type Bindings = BTreeMap<String, Vec<String>>;
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Keymap {
    browser: Bindings,
    inspector: Bindings,
}
fn valid(key: &str) -> bool {
    if matches!(
        key,
        "⌘," | "⌘Q" | "⌘C" | "⌘V" | "⌘X" | "⌘A" | "⌘Z" | "⇧⌘Z" | "⌃Tab" | "⌃⇧Tab"
    ) {
        return false;
    }
    let mut rest = key;
    for m in "⌃⌥⇧⌘".chars() {
        rest = rest.strip_prefix(m).unwrap_or(rest)
    }
    (key.contains('⌘') || key.contains('⌃') || key.contains('⌥'))
        && (matches!(rest, "Return" | "Tab" | "Space" | "←" | "→" | "↓" | "↑")
            || (rest.len() == 1
                && rest.as_bytes()[0].is_ascii_graphic()
                && !rest.as_bytes()[0].is_ascii_lowercase()))
}
impl Keymap {
    fn complete(&mut self, commands: &[Command]) -> Result<(), String> {
        for map in [&mut self.browser, &mut self.inspector] {
            // Older keymaps may contain the removed Overview command. Drop only
            // that entry before checking the remaining user bindings.
            map.remove("Overview");
            if !super::TAB_GROUPS {
                map.remove("New Group");
                map.remove("Find Group");
            }
            let claimed: BTreeSet<_> = map.values().flatten().cloned().collect();
            for c in commands {
                map.entry(c.name.clone()).or_insert_with(|| {
                    (!c.default.is_empty() && !claimed.contains(&c.default))
                        .then(|| c.default.clone())
                        .into_iter()
                        .collect()
                });
            }
            if map.len() != commands.len() {
                return Err("Unknown command in keymap".into());
            }
            let mut seen = BTreeSet::new();
            for key in map.values().flatten() {
                if !valid(key) || !seen.insert(key) {
                    return Err(format!("Reserved, invalid or duplicate shortcut {key}"));
                }
            }
        }
        Ok(())
    }
}
#[derive(Deserialize)]
struct Request {
    section: String,
    action: String,
    path: Option<PathBuf>,
    value: Option<serde_json::Value>,
}
type Stamp = Option<(SystemTime, u64)>;
#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Startup {
    pub restore: bool,
    pub remember: bool,
    pub suspend: bool,
    pub memory_saver: bool,
}
#[derive(Default)]
pub struct Preferences {
    chrome: Option<super::chrome::Job>,
    chrome_status: String,
    dir: Option<PathBuf>,
    pub commands: Vec<Command>,
    pub look: Appearance,
    pub startup: Startup,
    keys: Keymap,
    pub dark: bool,
    pub inspector: bool,
    checked: Option<Instant>,
    stamp: [Stamp; 3],
    error: String,
}
const FILES: [&str; 3] = ["config.toml", "keybindings.toml", "startup.toml"];
fn read<T: serde::de::DeserializeOwned + Default>(
    path: &Path,
    optional: bool,
) -> Result<T, String> {
    match fs::read_to_string(path) {
        Ok(s) => toml::from_str(&s).map_err(|e| {
            format!(
                "{} · {}",
                path.file_name().unwrap_or_default().to_string_lossy(),
                e.message()
            )
        }),
        Err(e) if optional && e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.to_string()),
    }
}
fn write(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let data = toml::to_string_pretty(value).map_err(|e| e.to_string())?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut f = fs::File::create_new(&tmp).map_err(|e| e.to_string())?;
    use std::io::Write;
    let result = f
        .write_all(data.as_bytes())
        .and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result.map_err(|e| e.to_string())
}
// Existing profiles without startup.toml used temporary storage. Only opt in
// on an empty profile, and persist the choice before opening Chromium.
fn initialize_storage(dir: &Path) -> std::io::Result<()> {
    use std::io::Write;
    fs::create_dir_all(dir)?;
    if fs::read_dir(dir)?.next().is_none() {
        fs::File::create_new(dir.join(FILES[2]))?.write_all(b"remember = true\n")?;
    }
    Ok(())
}

impl Preferences {
    pub fn new() -> Self {
        let dir = if cfg!(test) || browser_engine::private_window() {
            None
        } else {
            std::env::var_os("ROAM_CONFIG_DIR")
                .map(PathBuf::from)
                .or_else(browser_engine::data_dir)
        };
        if let Some(root) = &dir
            && browser_engine::data_dir().as_ref() == Some(root)
            && let Err(error) = initialize_storage(root)
        {
            eprintln!("Could not initialize website storage: {error}");
        }
        let startup = dir
            .as_ref()
            .and_then(|d| read(&d.join(FILES[2]), true).ok())
            .unwrap_or_default();
        let mut p = Self {
            dir,
            startup,
            commands: commands(),
            dark: true,
            ..Default::default()
        };
        p.keys
            .complete(&p.commands)
            .expect("valid default shortcuts");
        p
    }
    pub(super) fn pending_edit(&self) -> bool {
        self.chrome.is_some()
            || self
                .dir
                .as_ref()
                .is_some_and(|dir| Self::stamps(dir) != self.stamp)
    }
    pub(super) fn portable(&self) -> Result<[Vec<u8>; 2], String> {
        if self.dir.is_none() || !self.error.is_empty() {
            return Err("Check local settings before syncing".into());
        }
        let encode = |v: Result<String, toml::ser::Error>| {
            v.map(String::into_bytes).map_err(|e| e.to_string())
        };
        Ok([
            encode(toml::to_string_pretty(&self.look))?,
            encode(toml::to_string_pretty(&self.keys))?,
        ])
    }
    pub(super) fn install(&mut self, data: &sync::Snapshot) -> Result<(), String> {
        let dir = self.dir.as_ref().ok_or("Settings unavailable")?;
        let text = |i: usize| std::str::from_utf8(&data[i]).map_err(|_| "Invalid UTF-8");
        let look: Appearance = toml::from_str(text(0)?).map_err(|_| "Invalid theme")?;
        look.validate()?;
        let mut keys: Keymap = toml::from_str(text(1)?).map_err(|_| "Invalid keymap")?;
        keys.complete(&self.commands)?;
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        write(&dir.join(FILES[0]), &look)?;
        write(&dir.join(FILES[1]), &keys)?;
        self.look = look;
        self.keys = keys;
        self.checked = None;
        Ok(())
    }
    pub fn theme(&self) -> Theme {
        let (bg, text, secondary, control) = if self.dark {
            (
                0x121314,
                0xeff0f2,
                0xa2a5aa,
                Color::srgb(0xffffff).alpha(0.085),
            )
        } else {
            (
                0xf0f1f4,
                0x1a1c1f,
                0x606369,
                Color::srgb(0x14161b).alpha(0.24),
            )
        };
        Theme {
            bg: rgb(&self.look.background)
                .map(Color::srgb)
                .unwrap_or_else(|| Color::srgb(bg)),
            text: Color::srgb(text),
            text_secondary: Color::srgb(secondary),
            control_off: control,
        }
    }

    pub fn tile_color(&self, key: usize) -> Color {
        // Original six OKLCH accents converted once to sRGB.
        let colors = if self.dark {
            [0x4392f7, 0xa473ee, 0xee5b9a, 0xf48d2f, 0x3aba6a, 0x888c94]
        } else {
            [0x2f7fe3, 0x9260da, 0xd94788, 0xdf7b0c, 0x1da758, 0x777a82]
        };
        Color::srgb(colors[key % colors.len()])
    }

    pub fn accent(&self) -> Color {
        Color::srgb(rgb(&self.look.accent).unwrap_or_default())
    }

    pub fn font(&self, size: f64) -> Retained<NSFont> {
        self.shell_font(size, 400)
    }

    // The original shell used the italic face of the bundled variable family.
    // Keep this separate from the upright font used by the native toolbar.
    pub fn shell_font(&self, size: f64, weight: u16) -> Retained<NSFont> {
        let native = match weight {
            600 => 0.3,
            500 => 0.23,
            _ => 0.,
        };
        let name = match weight {
            600 => "AnthropicSansVariable-TextSemiboldItalic",
            500 => "AnthropicSansVariable-TextMediumItalic",
            _ => "AnthropicSansVariable-TextRegularItalic",
        };
        match self.look.font.as_str() {
            "Monospaced" => NSFont::monospacedSystemFontOfSize_weight(size, native),
            "Anthropic Sans" => {
                NSFont::fontWithName_size(&objc2_foundation::NSString::from_str(name), size)
                    .unwrap_or_else(|| NSFont::systemFontOfSize_weight(size, native))
            }
            _ => NSFont::systemFontOfSize_weight(size, native),
        }
    }

    pub fn row(&self) -> f32 {
        match self.look.density.as_str() {
            "Compact" => 30.,
            "Relaxed" => 40.,
            _ => 37.,
        }
    }
    pub fn bindings(&self) -> &Bindings {
        if self.inspector {
            &self.keys.inspector
        } else {
            &self.keys.browser
        }
    }
    fn stamps(dir: &Path) -> [Stamp; 3] {
        FILES.map(|file| {
            let m = fs::metadata(dir.join(file)).ok()?;
            Some((m.modified().ok()?, m.len()))
        })
    }
    fn load(&mut self, dir: &Path) -> Result<(), String> {
        let look: Appearance = read(&dir.join(FILES[0]), true)?;
        look.validate()?;
        let mut keys: Keymap = read(&dir.join(FILES[1]), true)?;
        keys.complete(&self.commands)?;
        self.startup = read(&dir.join(FILES[2]), true)?;
        self.look = look;
        self.keys = keys;
        Ok(())
    }
    fn apply(&mut self, dir: &Path, r: Request) -> Result<(), String> {
        if r.action == "chrome" {
            if self.chrome.is_some() {
                return Err("Chrome import already running.".into());
            }
            let profile = r
                .path
                .ok_or("Chrome profile unavailable. Reopen Settings and retry.")?;
            let selection = serde_json::from_value(r.value.unwrap_or_default())
                .map_err(|_| "Choose data to import.")?;
            self.chrome = Some(super::chrome::start(profile, selection)?);
            self.chrome_status = "Importing from Chrome…".into();
            return Ok(());
        }
        let index = match r.section.as_str() {
            "look" => 0,
            "keys" => 1,
            "startup" => 2,
            _ => return Err("Unknown section".into()),
        };
        let path = dir.join(FILES[index]);
        let transfer = || r.path.as_deref().ok_or("Choose a TOML file".to_owned());
        if index == 2 && !matches!(r.action.as_str(), "edit" | "reset") {
            return Err("Startup options stay local".into());
        }
        if r.action == "export" {
            return if index == 0 {
                write(transfer()?, &self.look)
            } else {
                write(transfer()?, &self.keys)
            };
        }
        if r.action != "reset" && self.stamp != Self::stamps(dir) {
            return Err("Files changed or invalid. Reload or reset the affected section.".into());
        }
        if r.action != "reset" {
            self.load(dir)?;
        }
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        macro_rules! edit {
            ($ty:ty) => {
                match r.action.as_str() {
                    "import" => read::<$ty>(transfer()?, false)?,
                    "reset" => <$ty>::default(),
                    "edit" => serde_json::from_value::<$ty>(r.value.unwrap_or_default())
                        .map_err(|e| e.to_string())?,
                    _ => return Err("Unknown edit".into()),
                }
            };
        }
        if index == 2 {
            write(&path, &edit!(Startup))?
        } else if index == 0 {
            let a = edit!(Appearance);
            a.validate()?;
            write(&path, &a)?
        } else {
            let mut keys = edit!(Keymap);
            keys.complete(&self.commands)?;
            write(&path, &keys)?
        }
        self.stamp = Self::stamps(dir);
        self.load(dir)
    }
    fn reload(&mut self, dir: &Path, first: bool) -> bool {
        let stamp = Self::stamps(dir);
        if !first && stamp == self.stamp {
            return false;
        }
        self.stamp = stamp;
        self.error = self.load(dir).err().unwrap_or_default();
        true
    }
    pub fn poll(
        &mut self,
        engine: &browser_engine::Engine,
        inspector: bool,
        _tx: &mut super::Tx,
    ) -> bool {
        let request = engine.settings_request();
        let first = self.checked.is_none();
        let mut changed = first;
        if self.chrome.as_ref().is_some_and(|job| job.is_finished())
            && let Some(job) = self.chrome.take()
        {
            self.chrome_status = job
                .join()
                .unwrap_or(Err("Import interrupted."))
                .unwrap_or_else(String::from);
            changed = true;
        }
        if let Some(raw) = request {
            let result = self
                .dir
                .clone()
                .ok_or("No settings directory".to_string())
                .and_then(|dir| {
                    self.apply(&dir, serde_json::from_str(&raw).map_err(|e| e.to_string())?)
                });
            self.error = result.err().unwrap_or_default();
            changed = true;
        }
        if changed
            || self
                .checked
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(450))
        {
            self.checked = Some(Instant::now());
            if let Some(dir) = self.dir.clone() {
                changed |= self.reload(&dir, first);
            }
            let dark = match self.look.mode.as_str() {
                "Dark" => true,
                "Light" => false,
                _ => engine.dark_mode(),
            };
            changed |= dark != self.dark;
            self.dark = dark;
        }
        if changed {
            let model = serde_json::json!({
                "chromeStatus":self.chrome_status, "importing":self.chrome.is_some(),
                "startup":self.startup, "private":browser_engine::private_window(),
                "look":self.look, "keys":self.keys, "commands":self.commands,
                "dark":self.dark, "error":self.error
            });
            engine.settings_sync(&model.to_string());
        }
        self.inspector = inspector;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_palette_preserves_original_light_and_dark_accents() {
        let mut prefs = Preferences::new();
        for (dark, background, first, second) in [
            (false, 0xf0f1f4, 0x9260da, 0xd94788),
            (true, 0x121314, 0xa473ee, 0xee5b9a),
        ] {
            prefs.dark = dark;
            assert_eq!(prefs.theme().bg, Color::srgb(background));
            assert_eq!(prefs.tile_color(1), Color::srgb(first));
            assert_eq!(prefs.tile_color(2), Color::srgb(second));
            assert_eq!(prefs.tile_color(7), prefs.tile_color(1));
        }
    }

    #[test]
    fn start_page_defaults_to_plain_and_keeps_mountains_optional() {
        let mut look = Appearance::default();
        assert_eq!(look.start_page, "Plain");
        look.start_page = "Mountains".into();
        look.validate().unwrap();
        let saved = toml::to_string(&look).unwrap();
        assert_eq!(toml::from_str::<Appearance>(&saved).unwrap(), look);
        look.start_page = "unknown".into();
        assert!(look.validate().is_err());
    }

    #[test]
    fn interface_font_defaults_and_migration() {
        for (saved, expected) in [
            ("", "System"),
            ("font = 'Anthropic Sans'", "Anthropic Sans"),
            ("mono = false", "Anthropic Sans"),
            ("mono = true", "Monospaced"),
            ("font = 'System'", "System"),
        ] {
            let appearance: Appearance = toml::from_str(saved).unwrap();
            assert_eq!(appearance.font, expected);
            appearance.validate().unwrap();
            let saved = toml::to_string(&appearance).unwrap();
            assert_eq!(toml::from_str::<Appearance>(&saved).unwrap(), appearance);
        }
        let invalid: Appearance = toml::from_str("font = 'unknown'").unwrap();
        assert!(invalid.validate().is_err());
    }

    #[test]
    fn split_defaults_to_browser_and_migrates_old_picker() {
        assert_eq!(Appearance::default().split, "Browser");
        for (saved, expected) in [
            ("Ask", "Browser"),
            ("Agent", "Agent"),
            ("Same type", "Same type"),
        ] {
            let appearance: Appearance = toml::from_str(&format!("split = '{saved}'")).unwrap();
            assert_eq!(appearance.split, expected);
        }
    }
    #[test]
    fn existing_shortcuts_take_priority_over_new_pane_defaults() {
        let mut keys = Keymap::default();
        keys.browser.insert("New Tab".into(), vec!["⌃⌘B".into()]);
        keys.complete(&commands()).unwrap();
        assert!(keys.browser["New Browser Pane"].is_empty());
        assert_eq!(keys.inspector["New Browser Pane"], ["⌃⌘B"]);
        assert_eq!(keys.browser["Zoom In"], ["⌘="]);
        assert_eq!(keys.browser["Zoom Out"], ["⌘-"]);
        assert_eq!(keys.browser["Actual Size"], ["⌘0"]);
        assert_eq!(keys.browser["Choose Pane Type"], ["⌃⌘P"]);
    }
    #[test]
    fn system_is_default_and_removed_overview_bindings_migrate() {
        assert_eq!(Appearance::default().mode, "System");
        let commands = commands();
        assert!(!commands.iter().any(|c| c.name == "Overview"));
        let mut keys = Keymap::default();
        keys.browser.insert("New Group".into(), vec!["⇧⌘G".into()]);
        keys.inspector.insert("Find Group".into(), vec![]);
        keys.browser.insert("Overview".into(), vec!["⌘T".into()]);
        keys.inspector.insert("Overview".into(), vec!["⌘L".into()]);
        keys.complete(&commands).unwrap();
        assert!(!keys.browser.contains_key("Overview"));
        assert!(!keys.browser.contains_key("New Group"));
        assert!(!keys.inspector.contains_key("Find Group"));
        assert!(!keys.inspector.contains_key("Overview"));
        assert_eq!(keys.browser["New Tab"], ["⌘T"]);
        keys.browser.insert("Unknown".into(), vec![]);
        assert!(keys.complete(&commands).is_err());
    }
    #[test]
    fn storage_only_defaults_on_for_new_profiles() {
        let dir = std::env::temp_dir().join(format!("roam-storage-{}", std::process::id()));
        initialize_storage(&dir).unwrap();
        let startup = dir.join(FILES[2]);
        assert!(read::<Startup>(&startup, false).unwrap().remember);
        fs::write(&startup, "remember = false").unwrap();
        initialize_storage(&dir).unwrap();
        assert!(!read::<Startup>(&startup, false).unwrap().remember);
        fs::rename(&startup, dir.join("config.toml")).unwrap();
        initialize_storage(&dir).unwrap();
        assert!(!startup.exists());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn shortcuts_are_unique_and_contextual() {
        let mut p = Preferences::new();
        assert_eq!(p.bindings()["Command Palette"], ["⇧⌘P"]);
        p.keys.browser.insert("New Tab".into(), vec!["⌘L".into()]);
        assert!(p.keys.complete(&p.commands).is_err());
        p.keys
            .browser
            .insert("Open Address".into(), vec!["⌥⌘U".into(), "⌃L".into()]);
        p.keys.complete(&p.commands).unwrap();
        assert_eq!(p.bindings()["New Tab"], ["⌘L"]);
        assert_eq!(p.bindings()["Open Address"], ["⌥⌘U", "⌃L"]);
        p.inspector = true;
        assert_eq!(p.bindings()["Open Address"], ["⌘L"]);
        assert_eq!(p.bindings()["New Tab"], ["⌘T"]);
        for k in ["A", "⇧F", "⌘Q", "⌃Tab", "⌘,", "⌘⌘A"] {
            assert!(!valid(k));
        }
    }
    #[test]
    fn transfer_reset_and_invalid_reload() {
        let dir = std::env::temp_dir().join(format!("roam-prefs-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let mut p = Preferences::new();
        let action = |section: &str, action: &str, value| Request {
            section: section.into(),
            action: action.into(),
            path: Some(dir.join(section)),
            value,
        };
        for section in ["keys", "look"] {
            p.apply(&dir, action(section, "export", None)).unwrap();
            p.apply(&dir, action(section, "reset", None)).unwrap();
            p.apply(&dir, action(section, "import", None)).unwrap();
        }
        let path = dir.join(FILES[0]);
        fs::write(&path, "mode = 'Light'").unwrap();
        assert!(p.reload(&dir, false));
        assert!(!p.reload(&dir, false));
        for bad in ["mode =", "size = 0", "accent = 'green'", "unknown = 1"] {
            fs::write(&path, bad).unwrap();
            assert!(p.reload(&dir, false));
            assert!(!p.error.is_empty());
            assert_eq!(p.look.mode, "Light");
            assert_eq!(fs::read_to_string(&path).unwrap(), bad);
        }
        fs::write(&path, "mode = 'System'").unwrap();
        assert!(p.reload(&dir, false));
        assert!(p.error.is_empty());
        assert_eq!(p.look.mode, "System");
        p.apply(&dir, action("look", "reset", None)).unwrap();
        assert_eq!(p.look, Appearance::default());
        fs::remove_dir_all(dir).unwrap();
    }
}
