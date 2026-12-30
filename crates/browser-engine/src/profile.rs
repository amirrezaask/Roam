use std::{
    env,
    fs::{self, File},
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub fn private_window() -> bool {
    static PRIVATE: OnceLock<bool> = OnceLock::new();
    *PRIVATE.get_or_init(|| {
        env::args_os().skip(1).any(|s| s == "--private") || env::var_os("ROAM_PRIVATE").is_some()
    })
}

// A named profile is a separate application data root and CEF root cache path.
// The default profile continues to use the original root without migration.
const PROFILE_ENV: &str = "ROAM_PROFILE_ID";

fn base_dir() -> Option<PathBuf> {
    env::var_os("ROAM_DATA_DIR").map(PathBuf::from).or_else(|| {
        Some(profile_root(
            &PathBuf::from(env::var_os("HOME")?).join("Library/Application Support"),
        ))
    })
}

pub fn data_dir() -> Option<PathBuf> {
    if cfg!(test) || private_window() || env::var_os("ROAM_CHECK_URL").is_some() {
        return None;
    }
    let base = base_dir()?;
    match env::var(PROFILE_ENV) {
        Ok(id) => named_root(&base, &id),
        Err(env::VarError::NotPresent) => Some(base),
        Err(env::VarError::NotUnicode(_)) => None,
    }
}

#[derive(Clone, Debug)]
pub(super) struct NamedProfile {
    pub id: String,
    pub name: String,
}

fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name == name.trim()
        && name.chars().count() <= 60
        && !name.chars().any(char::is_control)
}

fn real_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn named_root(base: &Path, id: &str) -> Option<PathBuf> {
    if !valid_id(id) || !real_directory(&base.join("Profiles")) {
        return None;
    }
    let path = base.join("Profiles").join(id);
    if !real_directory(&path) || read_name(&path).is_none() {
        return None;
    }
    Some(path)
}

fn read_name(path: &Path) -> Option<String> {
    use std::io::Read;
    let file = path.join("profile.json");
    if !fs::symlink_metadata(&file).is_ok_and(|m| m.is_file() && m.len() <= 4096) {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(file)
        .ok()?
        .take(4097)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 4096 {
        return None;
    }
    let name = serde_json::from_slice::<String>(&bytes).ok()?;
    valid_name(&name).then_some(name)
}

pub(super) fn named_profiles(base: &Path) -> Vec<NamedProfile> {
    let dir = base.join("Profiles");
    if !real_directory(&dir) {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut profiles: Vec<_> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let id = entry.file_name().into_string().ok()?;
            let path = named_root(base, &id)?;
            Some(NamedProfile {
                id,
                name: read_name(&path)?,
            })
        })
        .collect();
    profiles.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.id.cmp(&b.id))
    });
    profiles
}

pub(super) fn profile_base() -> Option<PathBuf> {
    if private_window() || env::var_os("ROAM_CHECK_URL").is_some() {
        return None;
    }
    base_dir()
}

pub(super) fn current_id() -> Option<String> {
    env::var(PROFILE_ENV).ok()
}

pub(super) fn create_named(base: &Path, name: &str) -> std::io::Result<NamedProfile> {
    use std::io::{Error, ErrorKind, Write};
    use std::time::{SystemTime, UNIX_EPOCH};
    let invalid = || {
        Error::new(
            ErrorKind::InvalidInput,
            "Choose a unique profile name of up to 60 characters.",
        )
    };
    if !valid_name(name)
        || name.eq_ignore_ascii_case("Default")
        || named_profiles(base)
            .iter()
            .any(|p| p.name.to_lowercase() == name.to_lowercase())
    {
        return Err(invalid());
    }
    let dir = base.join("Profiles");
    fs::create_dir_all(&dir)?;
    if !real_directory(&dir) {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "The profile directory is not a regular directory.",
        ));
    }
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(Error::other)?
        .as_nanos();
    for offset in 0..128 {
        let id = format!("{:032x}", timestamp + offset);
        let path = dir.join(&id);
        match fs::create_dir(&path) {
            Ok(()) => {
                let result = (|| {
                    let mut file = File::options()
                        .write(true)
                        .create_new(true)
                        .open(path.join("profile.json"))?;
                    serde_json::to_writer(&mut file, name).map_err(Error::other)?;
                    file.flush()?;
                    // The app treats nonempty roots without startup.toml as legacy
                    // profiles. Named profiles are new and should persist website data.
                    File::options()
                        .write(true)
                        .create_new(true)
                        .open(path.join("startup.toml"))?
                        .write_all(b"remember = true\n")
                })();
                if let Err(e) = result {
                    let _ = fs::remove_dir_all(&path);
                    return Err(e);
                }
                return Ok(NamedProfile {
                    id,
                    name: name.to_owned(),
                });
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(Error::new(
        ErrorKind::AlreadyExists,
        "Could not allocate a profile directory.",
    ))
}

pub(super) fn launch_profile(base: &Path, id: Option<&str>) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    use std::process::Command;
    let root = match id {
        Some(id) => named_root(base, id)
            .ok_or_else(|| Error::new(ErrorKind::NotFound, "Profile not found."))?,
        None => base.to_path_buf(),
    };
    // Avoid starting a second CEF instance on an already locked profile.
    // The startup lock remains authoritative if two launches race.
    let chromium = root.join("Chromium");
    let lock_path = if chromium.join("ply.lock").exists() {
        chromium.join("ply.lock")
    } else {
        chromium.join("roam.lock")
    };
    if lock_path.exists() {
        let lock = File::options().write(true).open(lock_path)?;
        lock.try_lock()
            .map_err(|_| Error::new(ErrorKind::WouldBlock, "This profile is already open."))?;
    }
    let mut command = Command::new(env::current_exe()?);
    if let Some(id) = id {
        command.env(PROFILE_ENV, id);
    } else {
        command.env_remove(PROFILE_ENV);
    }
    let mut child = command.spawn()?;
    // Reap the child without blocking the AppKit thread.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

// Keep existing profiles in place. Chromium and saved drafts can contain absolute paths.
fn profile_root(support: &Path) -> PathBuf {
    let current = support.join("Roam");
    let previous = support.join("Ply");
    if !current.exists() && previous.is_dir() {
        previous
    } else {
        current
    }
}

pub(super) struct Profile {
    pub path: PathBuf,
    lock: Option<File>,
}
impl Profile {
    pub fn new(remember: bool) -> Self {
        if remember
            && let Some(dir) = data_dir()
            && !env::args_os().nth(1).is_some_and(|s| s == "--open-group")
        {
            match Self::persistent(&dir.join("Chromium")) {
                Ok(profile) => return profile,
                Err(e) => eprintln!(
                    "Roam cannot open the website profile ({e}). Using temporary website storage."
                ),
            }
        }
        let path = env::temp_dir().join(format!("roam-session-{}", std::process::id()));
        fs::create_dir(&path).expect("fresh isolated profile");
        Self { path, lock: None }
    }
    fn persistent(path: &Path) -> std::io::Result<Self> {
        fs::create_dir_all(path)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(if path.join("ply.lock").exists() {
                path.join("ply.lock")
            } else {
                path.join("roam.lock")
            })?;
        lock.try_lock()?;
        Ok(Self {
            path: path.canonicalize()?,
            lock: Some(lock),
        })
    }
    pub fn temporary(&self) -> bool {
        self.lock.is_none()
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        if self.temporary() {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn existing_profiles_keep_their_location_and_lock() {
        let root = &env::temp_dir().join(format!("roam-upgrade-{}", std::process::id()));
        fs::create_dir(root).unwrap();
        assert_eq!(profile_root(root), root.join("Roam"));
        let previous = root.join("Ply");
        fs::create_dir(&previous).unwrap();
        assert_eq!(profile_root(root), previous);
        let lock = File::create(previous.join("ply.lock")).unwrap();
        lock.try_lock().unwrap();
        assert!(Profile::persistent(&previous).is_err());
        fs::create_dir(root.join("Roam")).unwrap();
        assert_eq!(profile_root(root), root.join("Roam"));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn named_profiles_are_separate_and_reject_unsafe_paths() {
        let root = env::temp_dir().join(format!("roam-named-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let first = create_named(&root, "Work").unwrap();
        let second = create_named(&root, "Personal").unwrap();
        assert_ne!(first.id, second.id);
        assert_eq!(
            named_root(&root, &first.id),
            Some(root.join("Profiles").join(&first.id))
        );
        assert_eq!(named_profiles(&root).len(), 2);
        assert_eq!(
            fs::read_to_string(root.join("Profiles").join(&first.id).join("startup.toml")).unwrap(),
            "remember = true\n"
        );
        assert!(create_named(&root, "work").is_err());
        assert!(create_named(&root, "Default").is_err());
        assert!(create_named(&root, "bad\nname").is_err());
        assert!(named_root(&root, "../outside").is_none());
        assert!(!root.join("Chromium").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn named_profiles_ignore_symlinks() {
        use std::os::unix::fs::symlink;
        let root = env::temp_dir().join(format!("roam-named-symlink-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let outside = root.join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("profile.json"), b"\"Outside\"").unwrap();
        let profiles = root.join("Profiles");
        fs::create_dir(&profiles).unwrap();
        let id = "00000000000000000000000000000001";
        symlink(&outside, profiles.join(id)).unwrap();
        assert!(named_root(&root, id).is_none());
        assert!(named_profiles(&root).is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn profile_lifetime_and_exclusion() {
        let temp = Profile::new(false);
        let path = temp.path.clone();
        drop(temp);
        assert!(!path.exists());
        let persistent = Profile::persistent(&path).unwrap();
        assert!(Profile::persistent(&path).is_err());
        drop(persistent);
        assert!(path.exists());
        fs::remove_dir_all(path).unwrap();
    }
}
