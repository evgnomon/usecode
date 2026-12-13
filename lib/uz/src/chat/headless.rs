// License-Identifier: HGL
// Copyright (C) The Usecode Authors (see AUTHORS)

//! uz as one session of `uz --remote`: the same chat, with no terminal.
//!
//! `uz --remote` starts this uz with `UZ_SESSION_FD` naming a Unix socket
//! it holds the other end of. Over it go JSON lines, one object each:
//!
//! - out, what a terminal would have shown: `{"type": "text", "text": ...}`
//!   (a piece of the reply), `reply_end`, `note`, `raw`, `output`, `diff`
//!   (`path`, `text`), `clear`; and what it waits for: `ready` (the prompt,
//!   with `prompt` and `cwd`), `question` (`question`, `options`) and `ask`
//!   (`prompt`, a yes or no or any other line); and `saved` (`path`), the
//!   file the session is saved in, to reopen it by;
//! - in: `{"type": "line", "text": ...}`, a line typed at the prompt or the
//!   answer to what it asks, `{"type": "stop"}`, Esc, and `{"type": "clear"}`,
//!   Ctrl-L: the screen and the context are cleared, as at uz's prompt.
//!
//! Anything else uz prints goes to stdout and stderr, which `uz --remote`
//! reads too.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::fd::FromRawFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};

/// The variable naming the socket's descriptor.
pub const FD_VAR: &str = "UZ_SESSION_FD";
/// The variable naming a saved session to carry on in, for a session the
/// TUI reopens (Ctrl-Shift-T).
pub const CHECKOUT_VAR: &str = "UZ_SESSION_CHECKOUT";

/// What comes in on the socket.
enum Msg {
    Line(String),
    Stop,
}

struct Link {
    out: Mutex<UnixStream>,
    lines: Mutex<Receiver<Msg>>,
}

static LINK: OnceLock<Link> = OnceLock::new();
/// A read is waiting for a line: a stop goes to it, not to a later one.
static WAITING: AtomicBool = AtomicBool::new(false);

/// Whether this uz is a session of `uz --remote`.
pub(super) fn on() -> bool {
    LINK.get().is_some()
}

/// Takes the socket `UZ_SESSION_FD` names, if any; once, at the start.
pub(super) fn start() {
    let Some(fd) = std::env::var(FD_VAR)
        .ok()
        .and_then(|v| v.parse::<i32>().ok())
    else {
        return;
    };
    let checkout = std::env::var_os(CHECKOUT_VAR).filter(|p| !p.is_empty());
    // SAFETY: not passed on to what this uz runs, and only taken here.
    unsafe {
        std::env::remove_var(FD_VAR);
        std::env::remove_var(CHECKOUT_VAR);
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
    }
    if let Some(path) = checkout {
        *super::START.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(super::Start::Checkout(path.into()));
    }
    // SAFETY: `uz --remote` hands this descriptor over, and nothing else owns it.
    let stream = unsafe { UnixStream::from_raw_fd(fd) };
    let Ok(reader) = stream.try_clone() else {
        return;
    };
    let (tx, rx) = channel();
    std::thread::spawn(move || read_socket(reader, tx));
    let _ = LINK.set(Link {
        out: Mutex::new(stream),
        lines: Mutex::new(rx),
    });
}

/// The socket's lines, to the reads; a stop also stops the model.
fn read_socket(stream: UnixStream, tx: Sender<Msg>) {
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        match msg["type"].as_str() {
            Some("line") => {
                let text = msg["text"].as_str().unwrap_or_default().to_string();
                if tx.send(Msg::Line(text)).is_err() {
                    break;
                }
            }
            Some("stop") if super::BUSY.load(Ordering::Relaxed) => {
                super::STOP.notify_waiters();
                if WAITING.load(Ordering::Relaxed) {
                    let _ = tx.send(Msg::Stop);
                }
            }
            // As Ctrl-L at the prompt: the prompt loop drops the context
            // before the next line, or once the turn on now has ended.
            Some("clear") => {
                super::CLEARED.store(true, Ordering::Relaxed);
                super::out::clear();
            }
            _ => {}
        }
    }
    // `uz --remote` is gone: so is this session.
    super::stop_jobs();
    std::process::exit(0);
}

/// Sends `event` to `uz --remote`.
pub(super) fn emit(event: Value) {
    if let Some(link) = LINK.get() {
        let mut out = link.out.lock().unwrap_or_else(|e| e.into_inner());
        let mut line = event.to_string();
        line.push('\n');
        let _ = out.write_all(line.as_bytes());
    }
}

/// The next line from `uz --remote`, after saying what it is for with
/// `event`; None when it is gone, Stopped when the user stopped the turn.
pub(super) fn read(event: Value) -> anyhow::Result<Option<String>> {
    let Some(link) = LINK.get() else {
        return Ok(None);
    };
    emit(event);
    let lines = link.lines.lock().unwrap_or_else(|e| e.into_inner());
    WAITING.store(true, Ordering::Relaxed);
    let got = lines.recv();
    WAITING.store(false, Ordering::Relaxed);
    match got {
        Ok(Msg::Line(line)) => Ok(Some(line)),
        Ok(Msg::Stop) => Err(super::Stopped.into()),
        Err(_) => Ok(None),
    }
}

/// The conversation of a session checked out, as the events it was shown
/// by: the lines typed and the model's replies, so a reopened session's tab
/// shows what was said before. `asked` are the typed lines by the index of
/// their message.
pub(super) fn replay(messages: &[Value], asked: &[(usize, String)]) {
    for event in transcript(messages, asked) {
        emit(event);
    }
}

fn transcript(messages: &[Value], asked: &[(usize, String)]) -> Vec<Value> {
    let mut out = Vec::new();
    for (i, message) in messages.iter().enumerate() {
        match message["role"].as_str() {
            Some("user") => {
                if let Some((_, line)) = asked.iter().find(|(at, _)| *at == i) {
                    out.push(json!({"type": "user", "text": line, "by": ""}));
                }
            }
            Some("assistant") => {
                let text = match &message["content"] {
                    Value::String(s) => s.clone(),
                    Value::Array(parts) => parts
                        .iter()
                        .filter_map(|p| p["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                    _ => String::new(),
                };
                if !text.trim().is_empty() {
                    out.push(json!({"type": "text", "text": text.trim()}));
                    out.push(json!({"type": "reply_end"}));
                }
            }
            _ => {}
        }
    }
    out
}

/// The prompt's words without their colors.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // CSI: ESC [ ... final byte in @..~
            if chars.next() == Some('[') {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            continue;
        }
        if c != '\r' {
            out.push(c);
        }
    }
    out
}

/// The `ready` event: the prompt, waiting for a line.
pub(super) fn ready(prompt: &str) -> Value {
    let cwd = std::env::current_dir().unwrap_or_default();
    json!({"type": "ready", "prompt": plain(prompt).trim(), "cwd": cwd.display().to_string()})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_drops_colors() {
        assert_eq!(plain("a \x1b[1;94mdir \x1b[0m₿\r"), "a dir ₿");
    }

    #[test]
    fn transcript_has_lines_and_replies() {
        let messages = vec![
            json!({"role": "system", "content": "be nice"}),
            json!({"role": "user", "content": "hi"}),
            json!({"role": "assistant", "content": null, "tool_calls": []}),
            json!({"role": "tool", "content": "ok"}),
            json!({"role": "user", "content": "[an image]"}),
            json!({"role": "assistant", "content": "hello"}),
        ];
        let got = transcript(&messages, &[(1, "hi".into())]);
        assert_eq!(
            got,
            vec![
                json!({"type": "user", "text": "hi", "by": ""}),
                json!({"type": "text", "text": "hello"}),
                json!({"type": "reply_end"}),
            ]
        );
    }
}
