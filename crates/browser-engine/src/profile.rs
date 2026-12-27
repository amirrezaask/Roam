use std::{
    env,
    fs::{self, File},
    path::PathBuf,
    sync::OnceLock,
};

pub fn private_window() -> bool {
    static PRIVATE: OnceLock<bool> = OnceLock::new();
    *PRIVATE.get_or_init(|| {
        env::args_os().skip(1).any(|s| s == "--private") || env::var_os("PLY_PRIVATE").is_some()
    })
}

pub fn data_dir() -> Option<PathBuf> {
    if cfg!(test)
        || private_window()
        || env::var_os("PLY_CHECK_URL").is_some()
        || env::var_os("PLY_M0").is_some()
    {
        return None;
    }
    env::var_os("PLY_DATA_DIR").map(PathBuf::from).or_else(|| {
        Some(PathBuf::from(env::var_os("HOME")?).join("Library/Application Support/Ply"))
    })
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
                    "Ply cannot open the website profile ({e}). Using temporary website storage."
                ),
            }
        }
        let path = env::temp_dir().join(format!("ply-session-{}", std::process::id()));
        fs::create_dir(&path).expect("fresh isolated profile");
        Self { path, lock: None }
    }
    fn persistent(path: &std::path::Path) -> std::io::Result<Self> {
        fs::create_dir_all(path)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.join("ply.lock"))?;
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
