//! Warm client for `~/.forager/sock/app.sock` with a single-kernel lazy fallback.
//!
//! Used by `forager-tui` and `forager-cli` so interactive screens and CLI commands
//! reuse the daemon's warm kernel pool when running, and keep one persistent in-process
//! kernel when onboarding before the daemon starts — never spawning cold Python per click.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use forager_core::ipc::IpcStream;
use forager_core::{Kernel, KernelError};
use forager_types::Failure;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{PERSON_LOCAL_CHANNEL, app_socket_path};

#[derive(Serialize)]
struct RpcRequest<'a> {
    id: u64,
    method: &'a str,
    params: Value,
    channel: &'a str,
}

#[derive(Deserialize)]
struct RpcReply {
    id: u64,
    ok: bool,
    #[serde(default)]
    value: Value,
    #[serde(default)]
    error: Option<Failure>,
}

struct ConnectedSocket {
    writer: IpcStream,
    reader: BufReader<IpcStream>,
}

struct ClientState {
    next_id: u64,
    socket: Option<ConnectedSocket>,
    fallback_kernel: Option<Kernel>,
}

/// Persistent warm IPC client shared across threads inside a CLI/TUI process.
pub struct AppClient {
    socket_path: PathBuf,
    channel: String,
    state: Mutex<ClientState>,
}

impl AppClient {
    /// Creates a person-local client targeting the default `~/.forager/sock/app.sock`.
    #[must_use]
    pub fn person_local() -> Self {
        Self::new(app_socket_path(), PERSON_LOCAL_CHANNEL)
    }

    /// Creates a client targeting an explicit socket path and channel tag.
    #[must_use]
    pub fn new(socket_path: PathBuf, channel: &str) -> Self {
        Self {
            socket_path,
            channel: channel.to_owned(),
            state: Mutex::new(ClientState {
                next_id: 0,
                socket: None,
                fallback_kernel: None,
            }),
        }
    }

    /// Invokes a direct `app.*` RPC method on `app.sock` (no Python fallback).
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] when the daemon socket is unavailable or the method refuses.
    pub fn rpc(&self, method: &str, params: Value) -> Result<Value, Failure> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        self.call_socket(&mut guard, method, params)
            .map_err(|err| Failure::new("needs_action", &err))?
    }

    /// Invokes any Forager tool via warm `app.sock` if available, else a single persistent
    /// lazy in-process [`Kernel`] (zero per-click cold Python spawns!).
    ///
    /// # Errors
    ///
    /// Returns [`KernelError`] on transport/process failure; tool refusals return `Ok(Err(Failure))`.
    pub fn call_tool(&self, name: &str, args: Value) -> Result<Result<Value, Failure>, KernelError> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Ok(outcome) = self.call_socket(&mut guard, name, args.clone()) {
            return Ok(outcome);
        }
        guard.socket = None;
        call_fallback_kernel(&mut guard, name, args)
    }

    /// Convenience one-shot tool call for short-lived CLI commands: uses warm `app.sock`
    /// if the daemon is running, otherwise falls back to one direct `Kernel::start()`.
    ///
    /// # Errors
    ///
    /// Returns [`KernelError`] if neither `app.sock` nor a direct kernel can execute the call.
    pub fn call_one_shot(name: &str, args: Value) -> Result<Result<Value, Failure>, KernelError> {
        let client = Self::person_local();
        client.call_tool(name, args)
    }

    fn call_socket(
        &self,
        guard: &mut ClientState,
        method: &str,
        params: Value,
    ) -> Result<Result<Value, Failure>, String> {
        if guard.socket.is_none() {
            let stream = IpcStream::connect(&self.socket_path).map_err(|err| err.to_string())?;
            let writer = stream.try_clone().map_err(|err| err.to_string())?;
            guard.socket = Some(ConnectedSocket {
                writer,
                reader: BufReader::new(stream),
            });
        }
        guard.next_id = guard.next_id.saturating_add(1);
        let req_id = guard.next_id;
        let req = RpcRequest {
            id: req_id,
            method,
            params,
            channel: &self.channel,
        };
        let encoded = serde_json::to_string(&req).map_err(|err| err.to_string())?;
        let Some(conn) = guard.socket.as_mut() else {
            return Err("IPC socket unavailable".to_owned());
        };
        if writeln!(conn.writer, "{encoded}").is_err() || conn.writer.flush().is_err() {
            guard.socket = None;
            return Err("IPC socket write failed".to_owned());
        }
        let mut line = String::new();
        let read = conn.reader.read_line(&mut line).map_err(|err| {
            guard.socket = None;
            err.to_string()
        })?;
        if read == 0 {
            guard.socket = None;
            return Err("IPC socket closed".to_owned());
        }
        let reply: RpcReply = serde_json::from_str(&line).map_err(|err| {
            guard.socket = None;
            err.to_string()
        })?;
        if reply.id != req_id {
            guard.socket = None;
            return Err(format!("IPC id mismatch: expected {req_id}, got {}", reply.id));
        }
        if reply.ok {
            Ok(Ok(reply.value))
        } else {
            Ok(Err(reply.error.unwrap_or_else(|| {
                Failure::new("failed", "IPC call failed without details")
            })))
        }
    }
}

fn call_fallback_kernel(
    guard: &mut ClientState,
    name: &str,
    args: Value,
) -> Result<Result<Value, Failure>, KernelError> {
    if guard.fallback_kernel.is_none() {
        guard.fallback_kernel = Some(Kernel::start()?);
    }
    let attempt = match guard.fallback_kernel.as_mut() {
        Some(kernel) => kernel.call(name, args.clone()),
        None => Err(KernelError::Closed),
    };
    match attempt {
        Ok(outcome) => Ok(outcome),
        Err(KernelError::Closed | KernelError::Io(_)) => {
            guard.fallback_kernel = None;
            let mut fresh = Kernel::start()?;
            let retry = fresh.call(name, args);
            if retry.is_ok() {
                guard.fallback_kernel = Some(fresh);
            }
            retry
        }
        Err(err) => Err(err),
    }
}

/// Checks whether a live `app.sock` daemon listener is answering right now.
#[must_use]
pub fn daemon_ipc_ready() -> bool {
    IpcStream::probe(&app_socket_path())
}

/// Convenience helper returning `app.handshake` payload when daemon IPC is running.
///
/// # Errors
///
/// Returns [`Failure`] if `app.sock` is unavailable or returns an error.
pub fn handshake() -> Result<Value, Failure> {
    AppClient::person_local().rpc("app.handshake", json!({}))
}
