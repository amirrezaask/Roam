//! One local Codex app-server connection, shared by all Agent panes.
//! Each start has its own channels so events from an old process cannot reach a new one.

use serde_json::{Value, json};
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(crate) struct Server {
    run: Option<Run>,
}

struct Run {
    executable: String,
    shared: Arc<Shared>,
    outgoing: Sender<Value>,
    incoming: Receiver<Value>,
    ready: bool,
}

#[derive(Default)]
struct Shared {
    stopped: AtomicBool,
    failed: AtomicBool,
    initialized: AtomicBool,
    writer_done: AtomicBool,
    child: Mutex<Option<Child>>,
}

impl Shared {
    fn fail(&self, events: &Sender<Value>, message: impl Into<String>) {
        if !self.stopped.load(Ordering::Acquire) && !self.failed.swap(true, Ordering::AcqRel) {
            let _ =
                events.send(json!({"method": "ply/error", "params": {"message": message.into()}}));
        }
    }
}

impl Server {
    /// Start asynchronously. An unchanged running connection is reused.
    pub(crate) fn start(&mut self, executable: &str) {
        if self.run.as_ref().is_some_and(|run| {
            run.executable == executable
                && !run.shared.failed.load(Ordering::Acquire)
                && !run.shared.stopped.load(Ordering::Acquire)
        }) {
            return;
        }
        self.stop();
        let (outgoing, commands) = mpsc::channel();
        let (events, incoming) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        let worker_shared = Arc::clone(&shared);
        let executable = executable.to_owned();
        let worker_executable = executable.clone();
        let worker_events = events.clone();
        if let Err(error) = thread::Builder::new()
            .name("ply-codex-server".into())
            .spawn(move || supervise(&worker_executable, &worker_shared, commands, &worker_events))
        {
            shared.fail(
                &events,
                format!("Could not start Codex connection: {error}"),
            );
        }
        self.run = Some(Run {
            executable,
            shared,
            outgoing,
            incoming,
            ready: false,
        });
    }

    /// Requests are accepted only after the ready event has been polled. Nothing is replayed.
    pub(crate) fn send(&mut self, message: Value) {
        if let Some(run) = &self.run
            && run.ready
            && !run.shared.failed.load(Ordering::Acquire)
            && !run.shared.stopped.load(Ordering::Acquire)
        {
            let _ = run.outgoing.send(message);
        }
    }

    pub(crate) fn poll(&mut self) -> Option<Value> {
        let run = self.run.as_mut()?;
        match run.incoming.try_recv() {
            Ok(event) => {
                match event.get("method").and_then(Value::as_str) {
                    Some("ply/ready") => run.ready = true,
                    Some("ply/error") => self.stop(),
                    _ => {}
                }
                Some(event)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.stop();
                Some(
                    json!({"method": "ply/error", "params": {"message": "Codex connection closed"}}),
                )
            }
        }
    }

    pub(crate) fn stop(&mut self) {
        if let Some(run) = self.run.take() {
            run.shared.stopped.store(true, Ordering::Release);
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

fn executable_file(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_executable(configured: &str) -> Result<PathBuf, String> {
    if !configured.is_empty() {
        let path = PathBuf::from(configured);
        return if path.is_absolute() && executable_file(&path) {
            Ok(path)
        } else {
            Err("The configured Codex path must be an absolute path to an executable file".into())
        };
    }
    if let Some(paths) = env::var_os("PATH") {
        for directory in env::split_paths(&paths) {
            // Ignore relative PATH entries so discovery cannot depend on the working directory.
            if directory.is_absolute() {
                let path = directory.join("codex");
                if executable_file(&path) {
                    return Ok(path);
                }
            }
        }
    }
    for candidate in [
        "/Applications/Codex.app/Contents/Resources/codex",
        "/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
        "/Applications/ChatGPT.app/Contents/Resources/codex",
        "/opt/homebrew/bin/codex",
        "/usr/local/bin/codex",
    ] {
        let path = PathBuf::from(candidate);
        if executable_file(&path) {
            return Ok(path);
        }
    }
    Err("Codex was not found. Install Codex or choose its executable in Agent Options".into())
}

fn write_message(input: &mut impl Write, message: &Value) -> std::io::Result<()> {
    serde_json::to_writer(&mut *input, message)?;
    input.write_all(b"\n")?;
    input.flush()
}

fn supervise(
    executable: &str,
    shared: &Arc<Shared>,
    commands: Receiver<Value>,
    events: &Sender<Value>,
) {
    let path = match find_executable(executable) {
        Ok(path) => path,
        Err(message) => {
            shared.fail(events, message);
            return;
        }
    };
    if shared.stopped.load(Ordering::Acquire) {
        return;
    }
    let mut child = match Command::new(path)
        .args(["app-server", "--stdio"])
        // A parent Codex session must not claim threads created by Ply.
        .env_remove("CODEX_INTERNAL_ORIGINATOR_OVERRIDE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            shared.fail(events, format!("Could not launch Codex: {error}"));
            return;
        }
    };
    let input = child.stdin.take().expect("piped Codex stdin");
    let output = child.stdout.take().expect("piped Codex stdout");
    {
        let mut slot = shared.child.lock().unwrap_or_else(|e| e.into_inner());
        // stop() may have run while Command::spawn was in progress.
        if shared.stopped.load(Ordering::Acquire) {
            drop(slot);
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        *slot = Some(child);
    }
    let reader_shared = Arc::clone(shared);
    let reader_events = events.clone();
    let reader = thread::Builder::new()
        .name("ply-codex-reader".into())
        .spawn(move || read_server(input, output, commands, &reader_shared, &reader_events));
    if let Err(error) = reader {
        shared.fail(events, format!("Could not read Codex output: {error}"));
    }

    let started = Instant::now();
    loop {
        if shared.stopped.load(Ordering::Acquire) {
            // Let the writer flush already submitted interrupts. Discard all other
            // pending requests on shutdown, and bound the wait for a stalled pipe.
            let deadline = Instant::now() + Duration::from_millis(500);
            while Instant::now() < deadline {
                let exited = {
                    let mut slot = shared.child.lock().unwrap_or_else(|e| e.into_inner());
                    slot.as_mut()
                        .and_then(|child| child.try_wait().ok())
                        .flatten()
                };
                if exited.is_some() {
                    break;
                }
                if shared.writer_done.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(50));
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            break;
        }
        if shared.failed.load(Ordering::Acquire) {
            break;
        }
        if !shared.initialized.load(Ordering::Acquire) && started.elapsed() > INITIALIZE_TIMEOUT {
            shared.fail(events, "Codex initialization timed out");
            break;
        }
        let exited = {
            let mut slot = shared.child.lock().unwrap_or_else(|e| e.into_inner());
            slot.as_mut()
                .and_then(|child| child.try_wait().ok())
                .flatten()
        };
        if let Some(status) = exited {
            shared.fail(events, format!("Codex exited ({status})"));
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    // Reap even when stop() raced with startup or the protocol failed.
    let child = shared
        .child
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn read_event(reader: &mut impl BufRead, line: &mut String) -> Result<Value, String> {
    line.clear();
    match reader.read_line(line) {
        Ok(0) => Err("Codex connection closed. Check the executable and its version".into()),
        Ok(_) => serde_json::from_str(line)
            .map_err(|error| format!("Invalid Codex protocol message: {error}")),
        Err(error) => Err(format!("Could not read Codex output: {error}")),
    }
}

fn read_server(
    mut input: impl Write + Send + 'static,
    output: impl std::io::Read,
    commands: Receiver<Value>,
    shared: &Arc<Shared>,
    events: &Sender<Value>,
) {
    let initialize = json!({
        "id": 0,
        "method": "initialize",
        "params": {
            "clientInfo": {"name": "ply", "title": "Ply", "version": env!("CARGO_PKG_VERSION")},
            "capabilities": {"experimentalApi": true}
        }
    });
    if let Err(error) = write_message(&mut input, &initialize) {
        shared.fail(events, format!("Could not initialize Codex: {error}"));
        return;
    }
    let mut early_events = Vec::new();
    let mut reader = BufReader::new(output);
    let mut line = String::new();
    let result = loop {
        let event = match read_event(&mut reader, &mut line) {
            Ok(event) => event,
            Err(error) => {
                shared.fail(events, error);
                return;
            }
        };
        if event.get("id") == Some(&json!(0)) && event.get("method").is_none() {
            if let Some(error) = event.get("error") {
                shared.fail(events, format!("Codex initialization failed: {error}"));
                return;
            }
            let Some(result) = event
                .get("result")
                .filter(|value| value.get("userAgent").and_then(Value::as_str).is_some())
            else {
                shared.fail(
                    events,
                    "Codex returned an unsupported initialization response",
                );
                return;
            };
            break result.clone();
        }
        early_events.push(event);
    };
    if let Err(error) = write_message(&mut input, &json!({"method": "initialized"})) {
        shared.fail(
            events,
            format!("Could not finish Codex initialization: {error}"),
        );
        return;
    }
    let writer_shared = Arc::clone(shared);
    let writer_events = events.clone();
    let writer = thread::Builder::new()
        .name("ply-codex-writer".into())
        .spawn(move || {
            while let Ok(message) = commands.recv() {
                if writer_shared.failed.load(Ordering::Acquire) {
                    break;
                }
                if writer_shared.stopped.load(Ordering::Acquire)
                    && message.get("method").and_then(Value::as_str) != Some("turn/interrupt")
                {
                    continue;
                }
                if let Err(error) = write_message(&mut input, &message) {
                    writer_shared.fail(&writer_events, format!("Could not send to Codex: {error}"));
                    break;
                }
            }
            writer_shared.writer_done.store(true, Ordering::Release);
        });
    if let Err(error) = writer {
        shared.fail(events, format!("Could not write to Codex: {error}"));
        return;
    }
    shared.initialized.store(true, Ordering::Release);
    let _ = events.send(json!({"method": "ply/ready", "params": result}));
    for event in early_events {
        let _ = events.send(event);
    }
    loop {
        match read_event(&mut reader, &mut line) {
            Ok(event) => {
                let _ = events.send(event);
            }
            Err(error) => {
                shared.fail(events, error);
                return;
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{os::unix::fs::PermissionsExt, sync::atomic::AtomicUsize};

    static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

    struct Fixture(PathBuf);

    impl Fixture {
        fn new(body: &str) -> Self {
            let directory = env::temp_dir().join(format!(
                "ply-codex-test-{}-{}",
                std::process::id(),
                NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&directory).unwrap();
            let executable = directory.join("codex");
            fs::write(&executable, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
            Self(directory)
        }

        fn executable(&self) -> String {
            self.0.join("codex").to_str().unwrap().to_owned()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn wait_for(server: &mut Server, method: Option<&str>) -> Value {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(event) = server.poll() {
                if event.get("method").and_then(Value::as_str) == method {
                    return event;
                }
                assert_ne!(
                    event.get("method").and_then(Value::as_str),
                    Some("ply/error"),
                    "{event}"
                );
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("Timed out waiting for {method:?}");
    }

    const FAKE_SERVER: &str = r#"
while IFS= read -r line; do
    case "$line" in
        *'"method":"initialize"'*) printf '%s\n' '{"id":0,"result":{"userAgent":"fake"}}' ;;
        *'"method":"initialized"'*) printf '%s\n' '{"method":"test/initialized","params":{}}' ;;
        *'"method":"test/request"'*) printf '%s\n' '{"id":1,"result":{"ok":true}}' ;;
    esac
done
"#;

    #[test]
    fn initializes_once_and_passes_messages_through() {
        let fixture = Fixture::new(FAKE_SERVER);
        let mut server = Server::default();
        server.start(&fixture.executable());
        assert_eq!(
            wait_for(&mut server, Some("ply/ready"))["params"]["userAgent"],
            "fake"
        );
        wait_for(&mut server, Some("test/initialized"));
        server.start(&fixture.executable());
        server.send(json!({"id": 1, "method": "test/request", "params": {}}));
        assert_eq!(
            wait_for(&mut server, None),
            json!({"id": 1, "result": {"ok": true}})
        );
        server.stop();
        assert!(server.poll().is_none());
    }

    #[test]
    fn failed_initialization_and_invalid_paths_are_reported() {
        let fixture = Fixture::new(
            r#"IFS= read -r line
printf '%s\n' '{"id":0,"error":{"message":"unsupported"}}'
while IFS= read -r line; do :; done"#,
        );
        let mut server = Server::default();
        server.start(&fixture.executable());
        let error = wait_for(&mut server, Some("ply/error"));
        assert_eq!(error["method"], "ply/error");
        assert!(
            error["params"]["message"]
                .as_str()
                .unwrap()
                .contains("unsupported")
        );
        server.start("relative/codex");
        assert_eq!(
            wait_for(&mut server, Some("ply/error"))["method"],
            "ply/error"
        );
    }

    #[test]
    fn restart_drops_old_events_and_unsent_messages() {
        let fixture = Fixture::new(FAKE_SERVER);
        let mut server = Server::default();
        server.start(&fixture.executable());
        wait_for(&mut server, Some("ply/ready"));
        server.send(json!({"id": 1, "method": "test/request"}));
        server.stop();
        server.start(&fixture.executable());
        wait_for(&mut server, Some("ply/ready"));
        wait_for(&mut server, Some("test/initialized"));
        assert!(server.poll().is_none());
        server.send(json!({"id": 1, "method": "test/request"}));
        assert_eq!(wait_for(&mut server, None)["id"], 1);
    }
}
