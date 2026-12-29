//! Dedicated bare storage. Never stage files from the user's profile or checkout.
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
pub type Snapshot = [Vec<u8>; 4];
const FILES: [&str; 4] = [
    "config.toml",
    "keybindings.toml",
    "library.json",
    "filters.json",
];
const BRANCH: &str = "refs/heads/roam";
const OLD_BRANCH: &str = "refs/heads/ply";
const UPSTREAM: &str = "refs/remotes/origin/roam";
type Result<T> = std::result::Result<T, String>;
fn valid(remote: &str) -> bool {
    if remote.chars().any(char::is_control) {
        return false;
    }
    if Path::new(remote).is_absolute() {
        return true;
    }
    url::Url::parse(remote).is_ok_and(|u| {
        matches!(u.scheme(), "https" | "ssh")
            && u.host().is_some()
            && (u.username().is_empty() || (u.scheme() == "ssh" && u.username() == "git"))
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
    })
}
#[derive(Serialize, Deserialize)]
struct Connection {
    remote: String,
    auto: bool,
    store: u128,
}
pub struct Repo {
    root: PathBuf,
    config: Connection,
}
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Status(&'static str),
    Conflict,
    Incoming(Snapshot, String),
}
impl Repo {
    pub fn open(root: &Path) -> Result<Self> {
        let config: Connection =
            serde_json::from_slice(&fs::read(root.join("git.json")).map_err(|e| e.to_string())?)
                .map_err(|_| "Invalid Git connection")?;
        if !valid(&config.remote) {
            return Err("Invalid remote".into());
        }
        let repo = Self {
            root: root.into(),
            config,
        };
        let head =
            fs::read_to_string(repo.dir().join("HEAD")).map_err(|_| "Local Git history missing")?;
        // Preserve the local commit chain when upgrading an existing bare store.
        if head.trim().strip_prefix("ref: ") == Some(OLD_BRANCH) {
            if repo.rev("HEAD").is_ok() {
                repo.git(&["branch", "-m", "roam"], None)?;
            } else {
                repo.git(&["symbolic-ref", "HEAD", BRANCH], None)?;
            }
        }
        Ok(repo)
    }
    pub fn connect(root: &Path, remote: String) -> Result<Self> {
        if !valid(&remote) {
            return Err(
                "Use a local absolute path, HTTPS or ssh://git@host/path without credentials"
                    .into(),
            );
        }
        let store = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let repo = Self {
            root: root.into(),
            config: Connection {
                remote,
                auto: false,
                store,
            },
        };
        fs::create_dir_all(repo.dir()).map_err(|e| e.to_string())?;
        repo.git(
            &["init", "--bare", "--template=", "--initial-branch=roam"],
            None,
        )?;
        repo.save()?;
        Ok(repo)
    }
    fn dir(&self) -> PathBuf {
        self.root.join(format!("sync-{}.git", self.config.store))
    }
    fn save(&self) -> Result<()> {
        let path = self.root.join("git.json");
        let tmp = path.with_extension("json.new");
        fs::write(&tmp, serde_json::to_vec(&self.config).unwrap()).map_err(|e| e.to_string())?;
        fs::rename(tmp, path).map_err(|e| e.to_string())
    }
    pub fn disconnect(&self) -> Result<()> {
        fs::remove_file(self.root.join("git.json")).map_err(|e| e.to_string())
    }
    pub fn remote(&self) -> &str {
        &self.config.remote
    }
    pub fn auto(&self) -> bool {
        self.config.auto
    }
    pub fn toggle(&mut self) -> Result<()> {
        self.config.auto = !self.config.auto;
        self.save()
            .inspect_err(|_| self.config.auto = !self.config.auto)
    }
    fn git(&self, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>> {
        let mut cmd = Command::new("/usr/bin/git");
        for (name, _) in std::env::vars_os() {
            if name.as_encoded_bytes().starts_with(b"GIT_") {
                cmd.env_remove(name);
            }
        }
        cmd.current_dir(self.dir())
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgSign=false",
                "-c",
                "user.name=Roam",
                "-c",
                "user.email=roam@localhost",
                "-c",
                "gc.auto=0",
            ])
            .args(args)
            .env("GIT_ALLOW_PROTOCOL", "https:ssh:file")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env(
                "GIT_SSH_COMMAND",
                "ssh -o BatchMode=yes -o ConnectTimeout=8",
            )
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .process_group(0);
        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        if matches!(args[0], "fetch" | "push" | "ls-remote") {
            let start = Instant::now();
            while child.try_wait().map_err(|e| e.to_string())?.is_none() {
                if start.elapsed() > Duration::from_secs(30) {
                    // SAFETY: this live child leads its own process group, including Git transport helpers.
                    unsafe {
                        libc::kill(-(child.id() as i32), libc::SIGKILL);
                    }
                    let _ = child.wait();
                    return Err("Git timed out. Local versions are safe.".into());
                }
                thread::sleep(Duration::from_millis(40));
            }
        }
        if let Some(bytes) = input {
            let _ = child.stdin.take().unwrap().write_all(bytes);
        }
        let output = child.wait_with_output().map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "Git {} failed. Check the repository and authentication.",
                args[0]
            ));
        }
        Ok(output.stdout)
    }
    fn id(&self, args: &[&str], data: Option<&[u8]>) -> Result<String> {
        String::from_utf8(self.git(args, data)?)
            .map(|s| s.trim().into())
            .map_err(|_| "Invalid Git response".into())
    }
    fn rev(&self, name: &str) -> Result<String> {
        self.id(&["rev-parse", "--verify", name], None)
    }
    fn tree(&self, data: &Snapshot) -> Result<String> {
        let mut tree = String::new();
        for (name, bytes) in FILES.iter().zip(data) {
            if bytes.len() > 8 * 1024 * 1024 {
                return Err("Settings exceed 8 MiB per file".into());
            }
            let blob = self.id(&["hash-object", "-w", "--stdin"], Some(bytes))?;
            tree.push_str(&format!("100644 blob {blob}\t{name}\n"));
        }
        self.id(&["mktree"], Some(tree.as_bytes()))
    }
    fn read(&self, id: &str) -> Result<Snapshot> {
        let mut data = Snapshot::default();
        for (name, bytes) in FILES.iter().zip(&mut data) {
            let path = format!("{id}:{name}");
            if self
                .id(&["cat-file", "-s", &path], None)?
                .parse::<usize>()
                .unwrap_or(usize::MAX)
                > 8 * 1024 * 1024
            {
                return Err("Remote settings are too large".into());
            }
            *bytes = self.git(&["cat-file", "blob", &path], None)?;
        }
        if self.tree(&data)? != self.rev(&format!("{id}^{{tree}}"))? {
            return Err("Unexpected files on the roam branch".into());
        }
        Ok(data)
    }
    fn commit(&self, data: &Snapshot, parent: Option<&str>, message: &str) -> Result<()> {
        let tree = self.tree(data)?;
        let head = self.rev(BRANCH).ok();
        if parent.is_none() && self.rev("HEAD^{tree}").ok().as_ref() == Some(&tree) {
            return Ok(());
        }
        let mut args = vec!["commit-tree", &tree, "-m", message];
        for p in [head.as_deref(), parent].into_iter().flatten() {
            args.extend(["-p", p]);
        }
        let next = self.id(&args, None)?;
        self.git(
            &["update-ref", BRANCH, &next, head.as_deref().unwrap_or("")],
            None,
        )?;
        Ok(())
    }
    pub fn record(&self, data: &Snapshot) -> Result<bool> {
        let old = self.rev(BRANCH).ok();
        self.commit(data, None, "Save Roam settings")?;
        Ok(old != self.rev(BRANCH).ok())
    }
    pub fn history(&self) -> Vec<String> {
        self.id(
            &[
                "log",
                "--first-parent",
                "-25",
                "--format=%H %ad",
                "--date=short",
            ],
            None,
        )
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect()
    }
    pub fn restore(&self, id: &str) -> Result<Outcome> {
        if !self
            .history()
            .iter()
            .any(|entry| entry.split_once(' ').is_some_and(|(hash, _)| hash == id))
        {
            return Err("Version unavailable".into());
        }
        Ok(Outcome::Incoming(self.read(id)?, String::new()))
    }
    pub fn sync(&self, push: bool) -> Result<Outcome> {
        let remote = self.remote();
        // An older remote remains readable until the first push to the new branch.
        let heads = self.git(&["ls-remote", "--heads", remote, BRANCH, OLD_BRANCH], None)?;
        let heads = String::from_utf8_lossy(&heads);
        let source = [BRANCH, OLD_BRANCH].into_iter().find(|name| {
            heads.lines().any(|line| {
                line.split_once('\t')
                    .is_some_and(|(_, branch)| branch == *name)
            })
        });
        if let Some(source) = source {
            self.git(
                &[
                    "fetch",
                    "--no-tags",
                    "--no-recurse-submodules",
                    remote,
                    &format!("+{source}:{UPSTREAM}"),
                ],
                None,
            )?;
            let tip = self.rev(UPSTREAM)?;
            if self.rev(BRANCH)? == tip && (!push || source == BRANCH) {
                return Ok(Outcome::Status("Up to date"));
            }
            if self
                .git(&["merge-base", "--is-ancestor", &tip, BRANCH], None)
                .is_err()
            {
                let data = self.read(&tip)?;
                if self.rev("HEAD^{tree}")? == self.rev("refs/remotes/origin/roam^{tree}")? {
                    // Preserve identical but independently created local histories.
                    let old = self.rev(BRANCH)?;
                    self.git(&["update-ref", &format!("refs/backup/{old}"), &old], None)?;
                    self.git(&["update-ref", BRANCH, &tip, &old], None)?;
                    return Ok(Outcome::Status("Up to date"));
                }
                if self
                    .git(&["merge-base", "--is-ancestor", BRANCH, &tip], None)
                    .is_err()
                {
                    return Ok(Outcome::Conflict);
                }
                return Ok(Outcome::Incoming(data, tip));
            }
        }
        if push {
            self.git(
                &[
                    "push",
                    "--no-follow-tags",
                    "--recurse-submodules=no",
                    remote,
                    &format!("{BRANCH}:{BRANCH}"),
                ],
                None,
            )?;
            Ok(Outcome::Status("Pushed to roam"))
        } else {
            Ok(Outcome::Status("Saved locally · Push to publish"))
        }
    }
    pub fn theirs(&self) -> Result<Outcome> {
        let tip = self.rev(UPSTREAM)?;
        Ok(Outcome::Incoming(self.read(&tip)?, tip))
    }
    pub fn accept(&self, data: &Snapshot, tip: &str) -> Result<()> {
        if tip.is_empty() {
            return self.commit(data, None, "Restore Roam settings");
        }
        if self.rev(UPSTREAM)? != tip {
            return Err("Remote changed. Sync again.".into());
        }
        if self
            .git(&["merge-base", "--is-ancestor", BRANCH, tip], None)
            .is_ok()
            && self.tree(data)? == self.rev("refs/remotes/origin/roam^{tree}")?
        {
            self.git(&["update-ref", BRANCH, tip], None)?;
            return Ok(());
        }
        self.commit(data, Some(tip), "Resolve Roam settings conflict")
    }
    pub fn keep(&self, data: &Snapshot) -> Result<()> {
        self.accept(data, &self.rev(UPSTREAM)?)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_credentials() {
        for url in [
            "https://alice:pass@example.com/r",
            "https://example.com/r?token=secret",
            "ext::foo",
            "-c",
            "http://example.com",
        ] {
            assert!(!valid(url));
        }
    }
    #[test]
    fn two_profiles_offline_conflict_and_restore() {
        let root = std::env::temp_dir().join(format!("roam-sync-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let remote = root.join("origin.git");
        assert!(
            Command::new("/usr/bin/git")
                .args(["init", "--bare", "--quiet"])
                .arg(&remote)
                .status()
                .unwrap()
                .success()
        );
        let connect =
            |name: &str| Repo::connect(&root.join(name), remote.to_str().unwrap().into()).unwrap();
        let a = connect("a");
        let b = connect("b");
        let data = |x: u8| [vec![x], vec![2], vec![3], vec![4]];
        fs::write(a.root.join("cookies"), "PRIVATE_SENTINEL").unwrap();
        a.record(&data(1)).unwrap();
        a.git(&["branch", "-m", "ply"], None).unwrap();
        let a = Repo::open(&a.root).unwrap();
        assert_eq!(a.rev(BRANCH).unwrap(), a.rev("HEAD").unwrap());
        a.record(&data(1)).unwrap();
        assert_eq!(a.history().len(), 1);
        a.sync(false).unwrap();
        assert!(a.git(&["ls-remote", a.remote()], None).unwrap().is_empty());
        a.git(
            &["push", a.remote(), &format!("{BRANCH}:{OLD_BRANCH}")],
            None,
        )
        .unwrap();
        assert!(matches!(
            a.sync(false).unwrap(),
            Outcome::Status("Up to date")
        ));
        a.sync(true).unwrap();
        assert!(
            !a.git(&["ls-remote", a.remote(), BRANCH], None)
                .unwrap()
                .is_empty()
        );
        b.record(&data(1)).unwrap();
        b.sync(false).unwrap();
        assert_eq!(a.read("HEAD").unwrap(), data(1));
        let offline = root.join("offline");
        fs::rename(&remote, &offline).unwrap();
        a.record(&data(2)).unwrap();
        assert!(a.sync(true).is_err());
        fs::rename(&offline, &remote).unwrap();
        a.sync(true).unwrap();
        let b = Repo::open(&root.join("b")).unwrap();
        let Outcome::Incoming(bytes, tip) = b.sync(false).unwrap() else {
            panic!()
        };
        assert_eq!(bytes, data(2));
        b.accept(&bytes, &tip).unwrap();
        a.record(&data(3)).unwrap();
        a.sync(true).unwrap();
        b.record(&data(4)).unwrap();
        assert_eq!(b.sync(true).unwrap(), Outcome::Conflict);
        assert_eq!(b.read("HEAD").unwrap(), data(4));
        b.keep(&data(4)).unwrap();
        b.sync(true).unwrap();
        let Outcome::Incoming(bytes, tip) = b
            .restore(b.history()[2].split_once(' ').unwrap().0)
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(bytes, data(2));
        b.accept(&bytes, &tip).unwrap();
        assert_eq!(b.read("HEAD").unwrap(), data(2));
        b.sync(true).unwrap();
        a.record(&data(5)).unwrap();
        assert_eq!(a.sync(false).unwrap(), Outcome::Conflict);
        let Outcome::Incoming(bytes, tip) = a.theirs().unwrap() else {
            panic!()
        };
        a.accept(&bytes, &tip).unwrap();
        assert_eq!(a.read("HEAD").unwrap(), data(2));
        assert_eq!(a.read("HEAD^").unwrap(), data(5));
        a.disconnect().unwrap();
        assert!(Repo::open(&a.root).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
