//! Only session checkpoints are asynchronous. Explicit library transactions
//! drain the writer first so a delayed checkpoint cannot undo an import.
use super::{Library, PathBuf};
use std::io;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

type Job = (PathBuf, Library);

#[derive(Default)]
pub(super) struct Writer {
    pending: Arc<Mutex<Option<Job>>>,
    worker: Option<(std::sync::mpsc::SyncSender<()>, JoinHandle<()>)>,
}

impl Writer {
    pub(super) fn schedule(&mut self, path: PathBuf, library: Library) {
        *self.pending.lock().unwrap() = Some((path, library));
        let (wake, _) = self.worker.get_or_insert_with(|| {
            let (send, receive) = std::sync::mpsc::sync_channel(1);
            let work = self.pending.clone();
            let worker = std::thread::spawn(move || {
                while receive.recv().is_ok() {
                    let job = work.lock().unwrap().take();
                    if let Some((path, library)) = job
                        && let Err(e) = write(&path, &library)
                    {
                        eprintln!("Roam session save failed: {e}");
                    }
                }
            });
            (send, worker)
        });
        // A queued wake will pick up the newest complete snapshot.
        let _ = wake.try_send(());
    }

    pub(super) fn flush(&mut self) {
        if let Some((wake, worker)) = self.worker.take() {
            drop(wake);
            worker.join().expect("session writer");
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.flush();
    }
}

pub(super) fn write(path: &std::path::Path, library: &Library) -> io::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(library)?)?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flush_preserves_last_checkpoint_and_allows_restart() {
        let path = std::env::temp_dir().join(format!("roam-session-{}.json", std::process::id()));
        let mut writer = Writer::default();
        for n in [20, 1] {
            for i in 1..=n {
                writer.schedule(
                    path.clone(),
                    Library {
                        width: Some(i as f32),
                        ..Default::default()
                    },
                );
            }
            writer.flush();
            let saved: Library = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(saved.width, Some(n as f32));
        }
        std::fs::remove_file(path).unwrap();
    }
}
