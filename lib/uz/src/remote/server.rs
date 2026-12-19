// License-Identifier: HGL
// Copyright (C) The uzcode Authors (see AUTHORS)

//! `uz --remote`: the agent with no chat of its own, for `uz --tui`.
//!
//! It listens on the usual port, or the first free one after it, and keeps
//! its identity, its pairing token and the TUIs it knows in
//! `~/.local/state/uzcode/remote/<port>`: each port is a remote of its own,
//! so several can run on one machine. It prints the pairing URL, and listens.
//! Every session is a uz of its own, started in the remote's working
//! directory (or the one `open` names) with the flags `uz --remote` was
//! given, talking to it over a socket (see `chat::headless`); what it prints
//! besides comes in as `raw` events. A session is only the chat: every line a
//! TUI sends goes to the model, none runs as a command the way a line starting
//! with a program does in `uz` on a terminal. A session goes on when the TUIs that
//! opened it leave, and every paired TUI sees and can type into every one,
//! like tmux. They end when their uz exits, are closed, or the remote stops.

use super::{Identity, MAX_HELLO, MAX_LINE, recv, send};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::io::Read;
use std::net::SocketAddr;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::process::{ExitCode, Stdio};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{broadcast, mpsc};

/// What a session keeps for TUIs that come later, about this many bytes.
const MAX_LOG: usize = 4 << 20;
/// What a session's title is cut to.
const MAX_TITLE: usize = 48;

/// The chat's flags, handed on to every session's uz.
const SESSION_FLAGS: &[&str] = &[
    "--ask",
    "--output",
    "--commands",
    "--no-shell",
    "--long-cache",
    "--no-subagents",
    "--drive",
    "--parallel",
    "--exa",
    "--duckduckgo",
];

const USAGE: &str = "usage: uz --remote [--listen ADDR] [--new-url] [--ask] [--output] \
                     [--commands] [--no-shell] [--long-cache] [--parallel|--exa|--duckduckgo]";

/// A TUI the remote knows, by its certificate.
#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct Client {
    fp: String,
    name: String,
    paired: u64,
}

struct Session {
    title: String,
    cwd: String,
    /// `starting`, `ready`, `busy`, `waiting` (a question) or `exited`.
    state: String,
    log: VecDeque<Value>,
    size: usize,
    /// Lines to its uz; None once it has exited.
    input: Option<mpsc::UnboundedSender<Value>>,
    /// The file its uz saves it in, once it has said; a TUI reopens it by it.
    file: String,
}

impl Session {
    fn meta(&self, id: u64) -> Value {
        json!({"id": id, "title": self.title, "cwd": self.cwd, "state": self.state, "file": self.file})
    }

    /// Keeps `event` for later TUIs, the reply's pieces run together.
    fn keep(&mut self, event: &Value) {
        let kind = event["type"].as_str().unwrap_or_default();
        let text = event["text"].as_str().unwrap_or_default();
        // What was before a clear is gone for a TUI that joins later too.
        if kind == "clear" {
            self.log.clear();
            self.size = 0;
        }
        self.size += text.len() + 32;
        if matches!(kind, "text" | "raw" | "output")
            && let Some(last) = self.log.back_mut()
            && last["type"] == kind
            && last["job"] == event["job"]
        {
            let joined = format!("{}{text}", last["text"].as_str().unwrap_or_default());
            last["text"] = Value::String(joined);
        } else {
            self.log.push_back(event.clone());
        }
        while self.size > MAX_LOG {
            let Some(old) = self.log.pop_front() else {
                break;
            };
            self.size -= old["text"].as_str().map_or(0, str::len) + 32;
        }
    }
}

/// What every connection and session shares.
struct Hub {
    /// The remote's name for the TUIs: the host, with the port when it isn't
    /// the usual one.
    host: String,
    /// Its state, `~/.local/state/uzcode/remote/<port>`: read again each
    /// time, so `--new-url` and a pairing count at once.
    dir: PathBuf,
    sessions: Mutex<BTreeMap<u64, Session>>,
    next: Mutex<u64>,
    tx: broadcast::Sender<Arc<str>>,
    /// The uz to start sessions with, and the flags for it.
    exe: PathBuf,
    flags: Vec<String>,
}

/// What an `open` asks of `--drive`: on, and the forge repo.
struct Drive<'a> {
    on: bool,
    repo: Option<&'a str>,
}

impl Hub {
    /// Sends `msg` to every TUI; with the sessions locked, so a TUI's
    /// `hello` and what it gets after line up.
    fn broadcast(&self, msg: &Value) {
        let _ = self.tx.send(Arc::from(msg.to_string()));
    }

    fn clients(&self) -> Vec<Client> {
        std::fs::read(self.dir.join(CLIENTS))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn known(&self, fp: &str) -> Option<String> {
        self.clients()
            .into_iter()
            .find(|c| c.fp == fp)
            .map(|c| c.name)
    }

    fn token(&self) -> String {
        std::fs::read_to_string(self.dir.join(TOKEN))
            .map(|t| t.trim().to_string())
            .unwrap_or_default()
    }

    /// Adds the TUI `fp` to the ones known, with the file locked, so
    /// nothing else writing it at the same time loses a pairing.
    fn pair(&self, fp: &str, name: &str) -> Result<()> {
        let _lock = lock(&self.dir.join("clients.lock"))?;
        let mut clients = self.clients();
        clients.retain(|c| c.fp != fp);
        clients.push(Client {
            fp: fp.into(),
            name: name.into(),
            paired: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
        });
        super::write_private(
            &self.dir.join(CLIENTS),
            &serde_json::to_vec_pretty(&clients)?,
        )
    }

    /// Everything so far, and a receiver for what comes next.
    fn hello(&self) -> (Value, broadcast::Receiver<Arc<str>>) {
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let rx = self.tx.subscribe();
        let list: Vec<Value> = sessions
            .iter()
            .map(|(id, s)| {
                let mut meta = s.meta(*id);
                meta["log"] = Value::Array(s.log.iter().cloned().collect());
                meta
            })
            .collect();
        (
            json!({"ev": "hello", "host": self.host, "sessions": list}),
            rx,
        )
    }

    /// A session's uz said `event`.
    fn event(&self, id: u64, event: Value) {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let Some(session) = sessions.get_mut(&id) else {
            return;
        };
        let state = match event["type"].as_str() {
            Some("ready") => {
                if let Some(cwd) = event["cwd"].as_str() {
                    session.cwd = cwd.into();
                }
                Some("ready")
            }
            Some("question" | "ask") => Some("waiting"),
            // A reopened session's earlier lines: the first names it again.
            Some("user") if session.title.is_empty() => {
                session.title = title(event["text"].as_str().unwrap_or_default());
                self.broadcast(&json!({"ev": "session", "session": session.meta(id)}));
                None
            }
            // A cleared context is a new chat: its next line names it.
            Some("clear") => {
                session.title.clear();
                self.broadcast(&json!({"ev": "session", "session": session.meta(id)}));
                None
            }
            // Where it's saved isn't something to show either.
            Some("saved") => {
                session.file = event["path"].as_str().unwrap_or_default().into();
                self.broadcast(&json!({"ev": "session", "session": session.meta(id)}));
                return;
            }
            _ => None,
        };
        // A prompt isn't something to show: it is the state.
        if event["type"] != "ready" {
            session.keep(&event);
            self.broadcast(&json!({"ev": "event", "session": id, "event": event}));
        }
        if let Some(state) = state {
            session.state = state.into();
            self.broadcast(&json!({"ev": "session", "session": session.meta(id)}));
        }
    }

    /// `text` from `by` for session `id`: kept, shown to every TUI, and
    /// sent to its uz.
    fn line(&self, id: u64, text: &str, by: &str) {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let Some(session) = sessions.get_mut(&id) else {
            return;
        };
        let Some(input) = &session.input else {
            return;
        };
        let _ = input.send(json!({"type": "line", "text": text}));
        let event = json!({"type": "user", "text": text, "by": by});
        session.keep(&event);
        self.broadcast(&json!({"ev": "event", "session": id, "event": event}));
        if session.title.is_empty() && session.state == "ready" && !text.trim().is_empty() {
            session.title = title(text);
        }
        if session.state == "ready" || session.state == "waiting" {
            session.state = "busy".into();
        }
        self.broadcast(&json!({"ev": "session", "session": session.meta(id)}));
    }

    fn stop(&self, id: u64) {
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(input) = sessions.get(&id).and_then(|s| s.input.as_ref()) {
            let _ = input.send(json!({"type": "stop"}));
        }
    }

    /// Ctrl-L for session `id`: its uz clears its context, and says `clear`
    /// back, which empties every TUI's tab and the log kept for new ones.
    fn clear(&self, id: u64) {
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(input) = sessions.get(&id).and_then(|s| s.input.as_ref()) {
            let _ = input.send(json!({"type": "clear"}));
        }
    }

    /// Ends session `id`: its uz is stopped and it leaves every TUI.
    fn close(&self, id: u64) {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        // Dropping its input closes the socket, and the uz exits.
        if sessions.remove(&id).is_some() {
            self.broadcast(&json!({"ev": "gone", "session": id}));
        }
    }

    fn exited(&self, id: u64, code: Option<i32>) {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let Some(session) = sessions.get_mut(&id) else {
            return;
        };
        session.input = None;
        session.state = "exited".into();
        let event = json!({"type": "exited", "code": code});
        session.keep(&event);
        self.broadcast(&json!({"ev": "event", "session": id, "event": event}));
        self.broadcast(&json!({"ev": "session", "session": session.meta(id)}));
    }

    /// Starts a uz for a new session in `dir`, carrying on in the saved
    /// session `checkout` if given; its id.
    fn open(
        self: &Arc<Self>,
        dir: Option<&str>,
        checkout: Option<&str>,
        tag: &Value,
        drive: Drive<'_>,
    ) -> Result<u64> {
        let checkout = checkout.filter(|c| !c.is_empty());
        if let Some(file) = checkout
            && !std::path::Path::new(file).is_file()
        {
            bail!("{file}: no such session to reopen");
        }
        let dir = match dir.filter(|d| !d.is_empty()) {
            Some("~") => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()),
            Some(d) => crate::chat::expand_home(d),
            None => std::env::current_dir()?,
        };
        if !dir.is_dir() {
            bail!("{}: not a directory", dir.display());
        }
        let (ours, theirs) = std::os::unix::net::UnixStream::pair()?;
        let (out_r, out_w) = std::io::pipe()?;
        let mut command = tokio::process::Command::new(&self.exe);
        command.args(&self.flags);
        // A TUI with `--drive` asks for it, on top of the remote's flags.
        if drive.on && !self.flags.iter().any(|f| f == "--drive") {
            command.arg("--drive");
        }
        if let Some(repo) = drive.repo.filter(|r| !r.is_empty()) {
            command.env("UZ_DRIVE_REPO", repo);
        }
        command
            .current_dir(&dir)
            .env(crate::chat::headless::FD_VAR, "3")
            .env_remove("UZ_REMOTE")
            .env_remove("UZ_TUI")
            .env(
                crate::chat::headless::CHECKOUT_VAR,
                checkout.unwrap_or_default(),
            )
            .stdin(Stdio::null())
            .stdout(out_w.try_clone()?)
            .stderr(out_w)
            .kill_on_drop(true);
        let fd = theirs.as_raw_fd();
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe {
            command.pre_exec(move || {
                if fd == 3 {
                    libc::fcntl(3, libc::F_SETFD, 0);
                } else if libc::dup2(fd, 3) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                // Its own session: a Ctrl-C to the remote isn't one to it.
                libc::setsid();
                Ok(())
            });
        }
        let mut child = command
            .spawn()
            .with_context(|| format!("starting {}", self.exe.display()))?;
        drop(command);
        drop(theirs);
        let id = {
            let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
            *next += 1;
            *next
        };
        let (input, mut lines) = mpsc::unbounded_channel::<Value>();
        {
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = Session {
                title: String::new(),
                cwd: dir.display().to_string(),
                state: "starting".into(),
                log: VecDeque::new(),
                size: 0,
                input: Some(input),
                file: checkout.unwrap_or_default().into(),
            };
            let mut meta = session.meta(id);
            meta["tag"] = tag.clone();
            sessions.insert(id, session);
            self.broadcast(&json!({"ev": "session", "session": meta}));
        }
        ours.set_nonblocking(true)?;
        let ours = tokio::net::UnixStream::from_std(ours)?;
        let (read, mut write) = ours.into_split();
        tokio::spawn(async move {
            while let Some(line) = lines.recv().await {
                let mut text = line.to_string();
                text.push('\n');
                if write.write_all(text.as_bytes()).await.is_err() {
                    break;
                }
            }
            // The session was closed: its uz goes with the socket.
        });
        let hub = self.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Ok(event) = serde_json::from_str::<Value>(&line) {
                    hub.event(id, event);
                }
            }
        });
        let hub = self.clone();
        std::thread::spawn(move || {
            let mut out_r = out_r;
            let mut buf = [0u8; 8192];
            while let Ok(n) = out_r.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let text = crate::chat::headless::plain(&String::from_utf8_lossy(&buf[..n]));
                if !text.is_empty() {
                    hub.event(id, json!({"type": "raw", "text": text}));
                }
            }
        });
        let hub = self.clone();
        tokio::spawn(async move {
            let code = child.wait().await.ok().and_then(|s| s.code());
            eprintln!("· session {id} ended");
            hub.exited(id, code);
        });
        Ok(id)
    }
}

/// The TUIs a remote knows, in its state.
const CLIENTS: &str = "clients.json";
/// Its pairing token.
const TOKEN: &str = "token";
/// How many ports up from the usual one `uz --remote` looks for a free one.
const MORE_PORTS: u16 = 20;

/// `path` locked for writing until the file it returns is dropped.
fn lock(path: &std::path::Path) -> Result<std::fs::File> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    // SAFETY: flock on a descriptor the file owns; unlocked when it closes.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(std::io::Error::last_os_error()).context("locking the TUIs known");
    }
    Ok(file)
}

/// The state of the remote on `port`, with what the remote kept before
/// remotes had one each moved into the usual port's.
fn port_dir(port: u16) -> Result<PathBuf> {
    let dir = super::state_dir(&format!("remote/{port}"))?;
    let old = dir.parent().context("no parent")?.to_path_buf();
    if port == super::DEFAULT_PORT && !dir.join("identity.crt").exists() {
        for name in ["identity.crt", "identity.key", TOKEN, CLIENTS] {
            if old.join(name).is_file() {
                std::fs::rename(old.join(name), dir.join(name))?;
            }
        }
    }
    Ok(dir)
}

/// Listens on `listen`, or with none given on the usual port, else the
/// first free one after it.
async fn bind(listen: Option<&str>) -> Result<tokio::net::TcpListener> {
    if let Some(listen) = listen {
        let addr: SocketAddr = listen
            .parse()
            .with_context(|| format!("--listen {listen}: not an address like 0.0.0.0:4778"))?;
        return tokio::net::TcpListener::bind(addr)
            .await
            .with_context(|| format!("listening on {addr}"));
    }
    let last = super::DEFAULT_PORT + MORE_PORTS;
    for port in super::DEFAULT_PORT..=last {
        match tokio::net::TcpListener::bind(("0.0.0.0", port)).await {
            Ok(listener) => return Ok(listener),
            Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => continue,
            Err(err) => return Err(err).with_context(|| format!("listening on port {port}")),
        }
    }
    bail!(
        "ports {}-{last} are all taken: give one with --listen",
        super::DEFAULT_PORT
    )
}

/// A session's title: its first line, cut short.
fn title(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default();
    if line.chars().count() > MAX_TITLE {
        let cut: String = line.chars().take(MAX_TITLE - 1).collect();
        format!("{cut}…")
    } else {
        line.to_string()
    }
}

pub fn main(args: &[String]) -> ExitCode {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}\n");
        println!("Runs the coding agent with no chat of its own, for `uz --tui`: it prints a");
        println!("uz:// URL, and `uz --tui URL` on this machine or another pairs with it, with");
        println!("certificates both ways, and from then on connects without it. Every session");
        println!("a TUI opens is a whole uz here, in this directory, with the flags given");
        println!("here; it goes on when the TUI leaves, and every paired TUI sees them all.");
        println!(
            "It listens on 0.0.0.0:{}, or the next free port when that one is taken",
            super::DEFAULT_PORT
        );
        println!("(another uz --remote), unless --listen ADDR (UZ_LISTEN) says otherwise.");
        println!("Each port is a remote of its own, with its own certificate and URL, so");
        println!("one TUI can talk to several on the same machine. The URL pairs any number");
        println!("of TUIs until --new-url makes a new one; the TUIs paired before stay known.");
        return ExitCode::SUCCESS;
    }
    let mut listen = None;
    let mut new_url = false;
    let mut flags = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--remote" => {}
            "--new-url" => new_url = true,
            "--listen" => listen = rest.next().cloned(),
            a if a.starts_with("--listen=") => listen = Some(a["--listen=".len()..].into()),
            a if SESSION_FLAGS.contains(&a) => flags.push(a.to_string()),
            other => {
                eprintln!("uz --remote: unknown argument '{other}'\n{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let new_url = new_url || crate::flag::on(args, "--new-url");
    let listen = crate::flag::value(listen, "--listen");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");
    match runtime.block_on(run(listen.as_deref(), new_url, flags)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("uz --remote: {err:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(listen: Option<&str>, new_url: bool, flags: Vec<String>) -> Result<()> {
    let listener = bind(listen).await?;
    let addr = listener.local_addr()?;
    let dir = port_dir(addr.port())?;
    let host = match addr.port() {
        super::DEFAULT_PORT => super::hostname(),
        port => format!("{}-{port}", super::hostname()),
    };
    let identity = Identity::load_or_create(&dir, &format!("uz remote {host}"))?;
    let token_file = dir.join(TOKEN);
    let token = match std::fs::read_to_string(&token_file) {
        Ok(t) if !new_url && !t.trim().is_empty() => t.trim().to_string(),
        _ => {
            let t = super::random_token(18)?;
            super::write_private(&token_file, t.as_bytes())?;
            t
        }
    };
    let exe = std::env::current_exe().context("finding uz itself")?;
    let (tx, _) = broadcast::channel(4096);
    let hub = Arc::new(Hub {
        host: host.clone(),
        dir,
        sessions: Mutex::new(BTreeMap::new()),
        next: Mutex::new(0),
        tx,
        exe,
        flags,
    });
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(super::server_tls(&identity)?));
    let shown = if addr.ip().is_unspecified() {
        format!("{}:{}", super::hostname(), addr.port())
    } else if addr.is_ipv6() {
        format!("[{}]:{}", addr.ip(), addr.port())
    } else {
        addr.to_string()
    };
    let url = super::PairUrl {
        address: shown,
        token,
        fp: identity.fingerprint(),
    };
    println!(
        "uz remote listening on {addr}, in {}",
        std::env::current_dir()?.display()
    );
    println!(
        "pair a TUI with it (here or anywhere that reaches {}):\n",
        url.host()
    );
    println!("  uz --tui '{}'\n", url.to_url());
    println!("the URL pairs any number of TUIs until `uz --remote --new-url` makes a new one");
    tokio::spawn({
        let hub = hub.clone();
        async move {
            let _ = tokio::signal::ctrl_c().await;
            hub.sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            std::process::exit(0);
        }
    });
    loop {
        let (tcp, peer) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(err) => {
                eprintln!("· accept: {err}");
                continue;
            }
        };
        let acceptor = acceptor.clone();
        let hub = hub.clone();
        tokio::spawn(async move {
            if let Err(err) = connection(acceptor, tcp, hub).await {
                eprintln!("· {peer}: {err:#}");
            }
        });
    }
}

/// One TUI, from the handshake till it goes.
async fn connection(
    acceptor: tokio_rustls::TlsAcceptor,
    tcp: tokio::net::TcpStream,
    hub: Arc<Hub>,
) -> Result<()> {
    let peer = tcp.peer_addr()?;
    let tls = tokio::time::timeout(std::time::Duration::from_secs(15), acceptor.accept(tcp))
        .await
        .context("TLS handshake timed out")??;
    let cert = tls
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|c| c.first())
        .context("no client certificate")?;
    let fp = super::fingerprint(cert);
    let (read, mut write) = tokio::io::split(tls);
    let mut read = BufReader::new(read);
    let name = match hub.known(&fp) {
        Some(name) => name,
        None => {
            // Not known: the first thing it says has to be the token.
            let msg = tokio::time::timeout(
                std::time::Duration::from_secs(15),
                recv(&mut read, MAX_HELLO),
            )
            .await
            .context("waited too long to pair")??
            .context("left before pairing")?;
            let token = hub.token();
            let given = msg["token"].as_str().unwrap_or_default();
            if msg["op"] != "pair" || token.is_empty() || !super::same_secret(given, &token) {
                let error = "not paired: run uz --tui with this remote's URL";
                send(&mut write, &json!({"ev": "error", "message": error})).await?;
                bail!("an unknown TUI without the pairing token");
            }
            let name: String = msg["name"]
                .as_str()
                .unwrap_or("someone")
                .chars()
                .filter(|c| !c.is_control())
                .take(64)
                .collect();
            hub.pair(&fp, &name)?;
            eprintln!("· paired {name} from {peer}");
            send(&mut write, &json!({"ev": "paired", "host": hub.host})).await?;
            name
        }
    };
    eprintln!("· {name} connected from {peer}");
    let (hello, mut rx) = hub.hello();
    send(&mut write, &hello).await?;
    // Its own errors, beside what goes to everyone.
    let (own_tx, mut own_rx) = mpsc::unbounded_channel::<Value>();
    let writer = {
        let hub = hub.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    got = rx.recv() => match got {
                        Ok(line) => {
                            let mut line = line.to_string();
                            line.push('\n');
                            if write.write_all(line.as_bytes()).await.is_err() {
                                break;
                            }
                            let _ = write.flush().await;
                        }
                        // Too far behind: everything again, from the start.
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            let (hello, again) = hub.hello();
                            rx = again;
                            if send(&mut write, &hello).await.is_err() {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    },
                    Some(msg) = own_rx.recv() => {
                        if send(&mut write, &msg).await.is_err() {
                            break;
                        }
                    }
                }
            }
        })
    };
    while let Some(msg) = recv(&mut read, MAX_LINE).await? {
        let id = msg["session"].as_u64().unwrap_or_default();
        match msg["op"].as_str() {
            Some("open") => {
                let checkout = msg["checkout"].as_str();
                let drive = Drive {
                    on: msg["drive"].as_bool().unwrap_or(false),
                    repo: msg["drive_repo"].as_str(),
                };
                if let Err(err) = hub.open(msg["dir"].as_str(), checkout, &msg["tag"], drive) {
                    let _ = own_tx.send(json!({"ev": "error", "message": format!("{err:#}")}));
                } else if checkout.is_some() {
                    eprintln!("· {name} reopened a session");
                } else {
                    eprintln!("· {name} opened a session");
                }
            }
            Some("line") => hub.line(id, msg["text"].as_str().unwrap_or_default(), &name),
            Some("stop") => hub.stop(id),
            Some("clear") => hub.clear(id),
            Some("close") => hub.close(id),
            Some("pair") => {}
            other => {
                let message = format!("unknown op {other:?}");
                let _ = own_tx.send(json!({"ev": "error", "message": message}));
            }
        }
    }
    writer.abort();
    eprintln!("· {name} left");
    Ok(())
}
