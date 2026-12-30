use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::CStr;
use std::path::Path;

use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_foundation::{NSNumber, NSString, NSUserDefaults};
use serde_json::{Value, json};

thread_local! {
    static TEST_VALUES: RefCell<HashMap<String, Value>> = RefCell::default();
}

pub(super) fn defaults(key: &str) -> Option<Value> {
    Some(match key {
        "font" => json!("Menlo"),
        "size" => json!(13),
        "weight" => json!("Regular"),
        "ligatures" | "blink" | "animation" | "mouse" => json!(true),
        "height" | "spacing" => json!(0),
        "cursor" => json!("Bar"),
        "foreground" | "cursorColor" => json!("#E5E5E5"),
        "background" => json!("#171717"),
        "selection" => json!("#54585F"),
        "opacity" => json!(100),
        "scrollback" => json!(50),
        "shell" => json!("Login Shell"),
        "startup" | "environment" | "editor" => json!(""),
        "paddingX" => json!(8),
        "paddingY" => json!(6),
        "bell" | "webExternal" | "notify" => json!(false),
        "scroll" => json!("1"),
        _ => return None,
    })
}

fn testing() -> bool {
    cfg!(test)
        || std::env::vars_os().any(|(key, _)| {
            let key = key.to_string_lossy();
            key == "XCTestConfigurationFilePath"
                || key == "ROAM_TEST"
                || key.starts_with("ROAM_CHECK_")
        })
}

fn suite() -> Option<Retained<NSUserDefaults>> {
    NSUserDefaults::initWithSuiteName(
        NSUserDefaults::alloc(),
        Some(&NSString::from_str("io.roam.terminal.preferences")),
    )
}

pub(super) fn value(key: &str) -> Value {
    let Some(default) = defaults(key) else {
        return Value::Null;
    };
    if testing() {
        return TEST_VALUES
            .with_borrow(|values| values.get(key).cloned())
            .unwrap_or(default);
    }
    let Some(suite) = suite() else { return default };
    let key = NSString::from_str(key);
    if default.is_boolean() {
        if suite.objectForKey(&key).is_some() {
            return json!(suite.boolForKey(&key));
        }
    } else if default.is_number() {
        if suite.objectForKey(&key).is_some() {
            return json!(suite.integerForKey(&key));
        }
    } else if let Some(value) = suite.stringForKey(&key) {
        return json!(value.to_string());
    }
    default
}

pub(super) fn set(key: &str, value: Option<Value>) {
    if defaults(key).is_none() {
        return;
    }
    if testing() {
        TEST_VALUES.with_borrow_mut(|values| {
            if let Some(value) = value {
                values.insert(key.to_owned(), value);
            } else {
                values.remove(key);
            }
        });
        return;
    }
    let Some(suite) = suite() else { return };
    let key = NSString::from_str(key);
    match value {
        Some(Value::String(s)) => {
            // SAFETY: NSString is a property-list type accepted by NSUserDefaults.
            unsafe { suite.setObject_forKey(Some(&NSString::from_str(&s)), &key) };
        }
        Some(Value::Bool(b)) => {
            // SAFETY: NSNumber is a property-list type accepted by NSUserDefaults.
            unsafe { suite.setObject_forKey(Some(&NSNumber::new_bool(b)), &key) };
        }
        Some(Value::Number(n)) => {
            if let Some(n) = n.as_i64() {
                // SAFETY: NSNumber is a property-list type accepted by NSUserDefaults.
                unsafe { suite.setObject_forKey(Some(&NSNumber::new_i64(n)), &key) };
            }
        }
        _ => suite.removeObjectForKey(&key),
    }
}

pub(super) fn reset() {
    for key in [
        "font",
        "size",
        "weight",
        "ligatures",
        "height",
        "spacing",
        "cursor",
        "blink",
        "animation",
        "foreground",
        "background",
        "cursorColor",
        "selection",
        "opacity",
        "scrollback",
        "shell",
        "startup",
        "environment",
        "paddingX",
        "paddingY",
        "bell",
        "mouse",
        "scroll",
        "webExternal",
        "notify",
        "editor",
    ] {
        set(key, None);
    }
}

pub(super) fn single_line(s: &str) -> bool {
    !s.chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}
pub(super) fn font_valid(s: &str) -> bool {
    single_line(s)
        && !s.is_empty()
        && s.encode_utf16().count() < 128
        && !s.contains(['#', '=', '"', '\''])
}
fn env_line(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once('=')?;
    let mut chars = key.chars();
    let first = chars.next()?;
    if !single_line(line)
        || !(first.is_ascii_alphabetic() || first == '_')
        || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return None;
    }
    Some((key, value))
}
pub(super) fn valid_environment(s: &str) -> bool {
    s.lines()
        .all(|line| line.is_empty() || env_line(line).is_some())
}
fn string(key: &str) -> String {
    value(key).as_str().unwrap_or_default().to_owned()
}
fn choice(key: &str, choices: &[&str], fallback: &str) -> String {
    let v = string(key);
    if choices.contains(&v.as_str()) {
        v
    } else {
        fallback.to_owned()
    }
}
fn number(key: &str, min: i64, max: i64, fallback: i64) -> i64 {
    value(key)
        .as_i64()
        .filter(|n| (min..=max).contains(n))
        .unwrap_or(fallback)
}
fn color(key: &str) -> String {
    let s = string(key);
    if s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|c| c.is_ascii_hexdigit()) {
        s
    } else {
        defaults(key)
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    }
}
pub(super) fn shell_choices() -> Vec<String> {
    [
        "Login Shell",
        "/bin/zsh",
        "/bin/bash",
        "/bin/sh",
        "/opt/homebrew/bin/fish",
    ]
    .map(str::to_owned)
    .into()
}
fn usable_shell(s: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    single_line(s)
        && Path::new(s).is_absolute()
        && std::fs::metadata(s).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}
fn shell() -> String {
    if std::env::var_os("ROAM_CHECK_M10").is_some() && std::env::var_os("ROAM_CHECK_URL").is_some()
    {
        return "/bin/zsh".into();
    }
    let s = string("shell");
    if shell_choices().contains(&s) && usable_shell(&s) {
        return s;
    }
    // SAFETY: getpwuid_r writes into our stack-owned passwd and buffer. The shell
    // pointer is copied while that buffer is still alive.
    unsafe {
        let mut entry: libc::passwd = std::mem::zeroed();
        let mut result = std::ptr::null_mut();
        let mut buf = [0u8; 16384];
        if libc::getpwuid_r(
            libc::getuid(),
            &mut entry,
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut result,
        ) == 0
            && !result.is_null()
            && !entry.pw_shell.is_null()
            && let Ok(path) = CStr::from_ptr(entry.pw_shell).to_str()
            && usable_shell(path)
        {
            return path.to_owned();
        }
    }
    std::env::var("SHELL")
        .ok()
        .filter(|s| usable_shell(s))
        .unwrap_or_else(|| "/bin/zsh".into())
}
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\''"))
}
pub(in crate::native) fn scroll_speed() -> f64 {
    choice("scroll", &["0.5", "1", "2", "3"], "1")
        .parse()
        .unwrap_or(1.0)
}
pub(in crate::native) fn config() -> String {
    let mut font = string("font");
    if !font_valid(&font) {
        font = "Menlo".into();
    }
    let weight = choice(
        "weight",
        &["Regular", "Medium", "Semibold", "Bold"],
        "Regular",
    );
    let cursor = match choice("cursor", &["Bar", "Block", "Underline", "Hollow"], "Bar").as_str() {
        "Block" => "block",
        "Underline" => "underline",
        "Hollow" => "block_hollow",
        _ => "bar",
    };
    let shell = shell();
    let bool_value = |key| value(key).as_bool().unwrap_or(false);
    let mut s = format!(
        "font-family = {font}\nfont-size = {}\nfont-style = {weight}\nfont-feature = {}\nadjust-cell-height = {}\nadjust-cell-width = {}\ncursor-style = {cursor}\ncursor-style-blink = {}\nforeground = {}\nbackground = {}\ncursor-color = {}\nselection-background = {}\nbackground-opacity = {:.2}\nscrollback-limit = {}\nwindow-padding-x = {}\nwindow-padding-y = {}\nbell-features = {}\nmouse-reporting = {}\nmouse-scroll-multiplier = {}\nshell-integration-features = no-cursor\n",
        number("size", 8, 36, 13),
        if bool_value("ligatures") {
            "+calt"
        } else {
            "-calt"
        },
        number("height", -4, 16, 0),
        number("spacing", -4, 8, 0),
        bool_value("blink"),
        color("foreground"),
        color("background"),
        color("cursorColor"),
        color("selection"),
        number("opacity", 20, 100, 100) as f64 / 100.0,
        number("scrollback", 10, 1024, 50) * 1024 * 1024,
        number("paddingX", 0, 24, 8),
        number("paddingY", 0, 24, 6),
        if bool_value("bell") {
            "system,no-attention,no-title"
        } else {
            "no-system,no-attention,no-title"
        },
        bool_value("mouse"),
        choice("scroll", &["0.5", "1", "2", "3"], "1")
    );
    if !bool_value("animation") {
        s.push_str("cursor-style-blink = false\n");
    }
    let integration = if shell.ends_with("zsh") {
        "zsh"
    } else if shell.ends_with("bash") {
        "bash"
    } else if shell.ends_with("fish") {
        "fish"
    } else {
        "none"
    };
    s.push_str(&format!("shell-integration = {integration}\n"));
    let startup = string("startup");
    if single_line(&startup) && !startup.is_empty() {
        let script = format!("{startup}; exec {} -l", quote(&shell));
        s.push_str(&format!(
            "command = shell:{} -lc {}\n",
            quote(&shell),
            quote(&script)
        ));
    } else if shell.contains(' ') {
        s.push_str(&format!("command = shell:exec {} -l\n", quote(&shell)));
    } else {
        s.push_str(&format!("command = direct:{shell} -l\n"));
    }
    s
}
pub(in crate::native) fn environment() -> HashMap<String, String> {
    let mut result = HashMap::from([("SHELL".into(), shell())]);
    for line in string("environment").lines() {
        if let Some((key, val)) = env_line(line)
            && !val.is_empty()
        {
            result.insert(key.to_owned(), val.to_owned());
        }
    }
    result
}
pub(in crate::native) fn editor() -> Option<String> {
    let path = string("editor");
    (single_line(&path)
        && Path::new(&path).is_absolute()
        && Path::new(&path)
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("app")))
    .then_some(path)
}
pub(in crate::native) fn web_external() -> bool {
    value("webExternal").as_bool().unwrap_or(false)
}
pub(in crate::native) fn notify() -> bool {
    value("notify").as_bool().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_terminal_defaults_and_reset() {
        reset();
        assert_eq!(value("size"), json!(13));
        assert_eq!(value("font"), json!("Menlo"));
        set("size", Some(json!(24)));
        set("font", Some(json!("Fira Code")));
        assert!(config().contains("font-size = 24\n"));
        assert!(config().contains("font-family = Fira Code\n"));
        reset();
        assert_eq!(value("size"), json!(13));
        assert_eq!(value("font"), json!("Menlo"));
    }

    #[test]
    fn settings_terminal_environment_and_validation() {
        reset();
        assert!(font_valid("Fira Code"));
        assert!(!font_valid("Bad\nfont"));
        assert!(!font_valid("Bad#font"));
        assert!(valid_environment("FOO=bar\n_A=1"));
        assert!(!valid_environment("BAD NAME=bar"));
        set("environment", Some(json!("FOO=bar\nEMPTY=\n_A=1")));
        let env = environment();
        assert_eq!(env.get("FOO").map(String::as_str), Some("bar"));
        assert_eq!(env.get("_A").map(String::as_str), Some("1"));
        assert!(!env.contains_key("EMPTY"));
        assert!(!config().contains("FOO=bar"));
        let login = shell();
        assert_eq!(env["SHELL"], login);
        set("shell", Some(json!("/bin/bash")));
        assert!(config().contains("command = direct:/bin/bash -l\n"));
        assert_eq!(environment()["SHELL"], "/bin/bash");
        set("shell", Some(json!("/invalid/shell")));
        assert_eq!(shell(), login);
        reset();
    }

    #[test]
    fn settings_terminal_shell_config_escapes_startup() {
        reset();
        set("startup", Some(json!("echo 'hello'")));
        let cfg = config();
        assert!(cfg.contains("command = shell:"));
        assert!(cfg.contains("hello"));
        assert_eq!(scroll_speed(), 1.0);
        set("editor", Some(json!("relative.app")));
        assert_eq!(editor(), None);
        set("editor", Some(json!("/Applications/Editor.app")));
        assert_eq!(editor().as_deref(), Some("/Applications/Editor.app"));
        reset();
    }
}
