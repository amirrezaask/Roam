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

pub fn data_dir() -> Option<PathBuf> {
    if cfg!(test)
        || private_window()
        || env::var_os("ROAM_CHECK_URL").is_some()
        || env::var_os("ROAM_M0").is_some()
    {
        return None;
    }
    env::var_os("ROAM_DATA_DIR").map(PathBuf::from).or_else(|| {
        Some(profile_root(
            &PathBuf::from(env::var_os("HOME")?).join("Library/Application Support"),
        ))
    })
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
