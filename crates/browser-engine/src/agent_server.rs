//! One local Codex app-server connection, shared by all Agent panes.
//! Each start has its own channels so events from an old process cannot reach a new one.

use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    env, fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_EVENT_BYTES: usize = 4 * 1024 * 1024;
const MAX_EVENTS: usize = 1024;
const MAX_DELTA_BYTES: usize = 64 * 1024;

struct QueuedEvent {
    value: Value,
    bytes: usize,
    since: Instant,
}

#[derive(Default)]
struct EventState {
    events: VecDeque<QueuedEvent>,
    bytes: usize,
    closed: bool,
    finished: bool,
}

#[derive(Default)]
struct EventQueue {
    state: Mutex<EventState>,
    space: Condvar,
}

struct Producer(Arc<EventQueue>);

impl Drop for Producer {
    fn drop(&mut self) {
        self.0
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .finished = true;
    }
}

#[derive(Clone)]
struct EventSender(Arc<Producer>);

struct EventReceiver {
    queue: Arc<EventQueue>,
    last_warning: Option<Instant>,
}

fn event_channel() -> (EventSender, EventReceiver) {
    let queue = Arc::new(EventQueue::default());
    (
        EventSender(Arc::new(Producer(Arc::clone(&queue)))),
        EventReceiver {
            queue,
            last_warning: None,
        },
    )
}

fn delta_method(value: &Value) -> bool {
    value.as_object().is_some_and(|object| object.len() == 2)
        && matches!(
            value.get("method").and_then(Value::as_str),
            Some(
                "item/agentMessage/delta"
                    | "item/plan/delta"
                    | "item/commandExecution/outputDelta"
                    | "item/fileChange/outputDelta"
                    | "item/reasoning/textDelta"
                    | "item/reasoning/summaryTextDelta"
            )
        )
        && value
            .pointer("/params/delta")
            .and_then(Value::as_str)
            .is_some()
}

// Only adjacent notifications with identical routing and other parameters can be combined.
fn merge_delta(previous: &mut Value, next: &Value) -> bool {
    if !delta_method(previous) || !delta_method(next) || previous["method"] != next["method"] {
        return false;
    }
    let Some(a) = previous["params"].as_object() else {
        return false;
    };
    let Some(b) = next["params"].as_object() else {
        return false;
    };
    if a.len() != b.len()
        || a.iter()
            .any(|(key, value)| key != "delta" && b.get(key) != Some(value))
    {
        return false;
    }
    let old = a["delta"].as_str().unwrap();
    let new = b["delta"].as_str().unwrap();
    if old.len().saturating_add(new.len()) > MAX_DELTA_BYTES {
        return false;
    }
    let Some(Value::String(combined)) = previous["params"].get_mut("delta") else {
        return false;
    };
    combined.push_str(new);
    true
}

impl EventSender {
    fn send(&self, value: Value) -> bool {
        struct Count(usize);
        impl Write for Count {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0 = self.0.saturating_add(bytes.len());
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut count = Count(0);
        let _ = serde_json::to_writer(&mut count, &value);
        self.send_sized(value, count.0)
    }

    fn send_sized(&self, value: Value, bytes: usize) -> bool {
        let queue = &self.0.0;
        let mut state = queue.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if state.closed {
                return false;
            }
            // An individual oversized message can occupy the queue alone.
            let fits =
                state.events.is_empty() || state.bytes.saturating_add(bytes) <= MAX_EVENT_BYTES;
            if fits {
                if let Some(last) = state.events.back_mut()
                    && merge_delta(&mut last.value, &value)
                {
                    last.bytes = last.bytes.saturating_add(bytes);
                    state.bytes = state.bytes.saturating_add(bytes);
                    return true;
                }
                if state.events.len() < MAX_EVENTS {
                    state.bytes = state.bytes.saturating_add(bytes);
                    state.events.push_back(QueuedEvent {
                        value,
                        bytes,
                        since: Instant::now(),
                    });
                    return true;
                }
            }
            state = queue.space.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl EventReceiver {
    fn try_recv(&mut self) -> Result<Value, TryRecvError> {
        let mut state = self.queue.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(event) = state.events.pop_front() else {
            return Err(if state.finished {
                TryRecvError::Disconnected
            } else {
                TryRecvError::Empty
            });
        };
        state.bytes = state.bytes.saturating_sub(event.bytes);
        let age = event.since.elapsed();
        if age >= Duration::from_secs(2)
            && self
                .last_warning
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(10))
        {
            eprintln!(
                "Codex event backlog: oldest {:.1}s, {} bytes queued",
                age.as_secs_f64(),
                state.bytes
            );
            self.last_warning = Some(Instant::now());
        }
        self.queue.space.notify_all();
        Ok(event.value)
    }
}

impl Drop for EventReceiver {
    fn drop(&mut self) {
        self.queue
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .closed = true;
        self.queue.space.notify_all();
    }
}

#[derive(Default)]
pub(crate) struct Server {
    run: Option<Run>,
}

struct Run {
    executable: String,
    shared: Arc<Shared>,
    outgoing: Sender<Value>,
    incoming: EventReceiver,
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
    fn fail(&self, events: &EventSender, message: impl Into<String>) {
        if !self.stopped.load(Ordering::Acquire) && !self.failed.swap(true, Ordering::AcqRel) {
            let _ =
                events.send(json!({"method": "roam/error", "params": {"message": message.into()}}));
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
        let (events, incoming) = event_channel();
        let shared = Arc::new(Shared::default());
        let worker_shared = Arc::clone(&shared);
        let executable = executable.to_owned();
        let worker_executable = executable.clone();
        let worker_events = events.clone();
        if let Err(error) = thread::Builder::new()
            .name("roam-codex-server".into())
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
                    Some("roam/ready") => run.ready = true,
                    Some("roam/error") => self.stop(),
                    _ => {}
                }
                Some(event)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.stop();
                Some(
                    json!({"method": "roam/error", "params": {"message": "Codex connection closed"}}),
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
    events: &EventSender,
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
        // A parent Codex session must not claim threads created by Roam.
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
        .name("roam-codex-reader".into())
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
    events: &EventSender,
) {
    let initialize = json!({
        "id": 0,
        "method": "initialize",
        "params": {
            "clientInfo": {"name": "roam", "title": "Roam", "version": env!("CARGO_PKG_VERSION")},
            "capabilities": {"experimentalApi": true}
        }
    });
    if let Err(error) = write_message(&mut input, &initialize) {
        shared.fail(events, format!("Could not initialize Codex: {error}"));
        return;
    }
    let mut early_events = Vec::new();
    let mut early_bytes = 0usize;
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
        early_bytes = early_bytes.saturating_add(line.len());
        if early_bytes > MAX_EVENT_BYTES || early_events.len() >= MAX_EVENTS {
            shared.fail(events, "Codex sent too many messages before initialization");
            return;
        }
        early_events.push((event, line.len()));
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
        .name("roam-codex-writer".into())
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
    if !events.send(json!({"method": "roam/ready", "params": result})) {
        return;
    }
    for (event, bytes) in early_events {
        if !events.send_sized(event, bytes) {
            return;
        }
    }
    loop {
        match read_event(&mut reader, &mut line) {
            Ok(event) => {
                if !events.send_sized(event, line.len()) {
                    return;
                }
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
                "roam-codex-test-{}-{}",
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
                    Some("roam/error"),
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
    fn adjacent_deltas_merge_without_crossing_replies_or_routes() {
        let (sender, mut receiver) = event_channel();
        let delta = |item: &str, text: &str| {
            json!({
                "method": "item/agentMessage/delta",
                "params": {"threadId": "thread", "turnId": "turn", "itemId": item, "delta": text}
            })
        };
        assert!(sender.send(delta("a", "one")));
        assert!(sender.send(delta("a", " two")));
        assert!(sender.send(json!({"id": 9, "result": {"ok": true}})));
        assert!(sender.send(delta("a", " three")));
        assert!(sender.send(delta("b", "four")));
        assert!(sender.send(json!({"id": "approval", "method": "item/commandExecution/requestApproval", "params": {}})));
        assert!(sender.send(delta("b", "five")));
        drop(sender);
        assert_eq!(receiver.try_recv().unwrap()["params"]["delta"], "one two");
        assert_eq!(receiver.try_recv().unwrap()["id"], 9);
        assert_eq!(receiver.try_recv().unwrap()["params"]["delta"], " three");
        assert_eq!(receiver.try_recv().unwrap()["params"]["itemId"], "b");
        assert_eq!(receiver.try_recv().unwrap()["id"], "approval");
        assert_eq!(receiver.try_recv().unwrap()["params"]["delta"], "five");
        assert_eq!(receiver.try_recv(), Err(TryRecvError::Disconnected));
    }

    #[test]
    fn full_queue_backpressures_and_shutdown_releases_producer() {
        let (sender, receiver) = event_channel();
        assert!(sender.send_sized(json!({"id": 1}), MAX_EVENT_BYTES));
        let (done, result) = mpsc::channel();
        let producer = thread::spawn(move || {
            done.send(sender.send(json!({"id": 2}))).unwrap();
        });
        assert!(result.recv_timeout(Duration::from_millis(30)).is_err());
        drop(receiver);
        assert!(!result.recv_timeout(Duration::from_secs(2)).unwrap());
        producer.join().unwrap();
    }

    #[test]
    fn draining_a_full_queue_preserves_every_reply() {
        let (sender, mut receiver) = event_channel();
        for id in 0..MAX_EVENTS {
            assert!(sender.send(json!({"id": id, "result": {}})));
        }
        let producer = thread::spawn(move || sender.send(json!({"id": MAX_EVENTS, "result": {}})));
        for id in 0..=MAX_EVENTS {
            let deadline = Instant::now() + Duration::from_secs(2);
            let event = loop {
                if let Ok(event) = receiver.try_recv() {
                    break event;
                }
                assert!(Instant::now() < deadline);
                thread::yield_now();
            };
            assert_eq!(event["id"], id);
        }
        assert!(producer.join().unwrap());
    }

    #[test]
    fn initializes_once_and_passes_messages_through() {
        let fixture = Fixture::new(FAKE_SERVER);
        let mut server = Server::default();
        server.start(&fixture.executable());
        assert_eq!(
            wait_for(&mut server, Some("roam/ready"))["params"]["userAgent"],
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
        let error = wait_for(&mut server, Some("roam/error"));
        assert_eq!(error["method"], "roam/error");
        assert!(
            error["params"]["message"]
                .as_str()
                .unwrap()
                .contains("unsupported")
        );
        server.start("relative/codex");
        assert_eq!(
            wait_for(&mut server, Some("roam/error"))["method"],
            "roam/error"
        );
    }

    #[test]
    fn restart_drops_old_events_and_unsent_messages() {
        let fixture = Fixture::new(FAKE_SERVER);
        let mut server = Server::default();
        server.start(&fixture.executable());
        wait_for(&mut server, Some("roam/ready"));
        server.send(json!({"id": 1, "method": "test/request"}));
        server.stop();
        server.start(&fixture.executable());
        wait_for(&mut server, Some("roam/ready"));
        wait_for(&mut server, Some("test/initialized"));
        assert!(server.poll().is_none());
        server.send(json!({"id": 1, "method": "test/request"}));
        assert_eq!(wait_for(&mut server, None)["id"], 1);
    }
}
