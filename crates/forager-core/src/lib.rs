pub mod daemon;
pub mod fs_util;
pub mod ipc;
pub mod pypi_upgrade;
pub mod python;
pub mod registry;
pub mod sandbox;
pub mod supervisor;

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use forager_types::{Call, Failure, Reply};
use serde_json::Value;

const KERNEL_MODULE: &str = "forager_runtime.kernel";

#[derive(Debug, thiserror::Error)]
pub enum KernelError {
    #[error(
        "the Forager Agent's Python runtime could not start ({0}); run `forager update` or set FORAGER_PYTHON"
    )]
    Start(std::io::Error),
    #[error("the Python runtime stopped answering: {0}")]
    Io(std::io::Error),
    #[error("the Python runtime sent an answer that could not be read: {0}")]
    Decode(serde_json::Error),
    #[error("the Python runtime closed before it answered")]
    Closed,
    #[error("the Python runtime answered call {expected} with call {received}")]
    Mismatch { expected: u64, received: u64 },
}

pub struct Kernel {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    next: u64,
}

impl Kernel {
    /// Starts the Python runtime's kernel, resolving `FORAGER_PYTHON`, `~/.forager/venv`, or default Python.
    ///
    /// # Errors
    ///
    /// [`KernelError::Start`] when the interpreter cannot start, and [`KernelError::Closed`] when its pipes are missing.
    pub fn start() -> Result<Self, KernelError> {
        let python = python::resolve_python();
        let mut command = Command::new(python);
        python::apply_runtime_env(&mut command);
        let mut child = command
            .args(["-m", KERNEL_MODULE])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(KernelError::Start)?;
        let input = child.stdin.take().ok_or(KernelError::Closed)?;
        let output = child.stdout.take().ok_or(KernelError::Closed)?;
        Ok(Self {
            child,
            input: Some(input),
            output: BufReader::new(output),
            next: 0,
        })
    }

    /// Calls one tool and waits for its answer. A tool's own refusal is the inner `Err`.
    ///
    /// # Errors
    ///
    /// A [`KernelError`] when the kernel cannot be written to, or its answer cannot be read or belongs to another call.
    pub fn call(&mut self, name: &str, args: Value) -> Result<Result<Value, Failure>, KernelError> {
        self.next = self.next.saturating_add(1);
        self.send(&Call {
            id: self.next,
            call: name,
            args,
        })?;
        let reply = self.receive()?;
        if reply.id != self.next {
            return Err(KernelError::Mismatch {
                expected: self.next,
                received: reply.id,
            });
        }
        Ok(outcome(reply))
    }

    fn send(&mut self, call: &Call<'_>) -> Result<(), KernelError> {
        let line = serde_json::to_string(call).map_err(KernelError::Decode)?;
        let input = self.input.as_mut().ok_or(KernelError::Closed)?;
        writeln!(input, "{line}").map_err(KernelError::Io)?;
        input.flush().map_err(KernelError::Io)
    }

    fn receive(&mut self) -> Result<Reply, KernelError> {
        let mut line = String::new();
        let read = self.output.read_line(&mut line).map_err(KernelError::Io)?;
        if read == 0 {
            return Err(KernelError::Closed);
        }
        serde_json::from_str(&line).map_err(KernelError::Decode)
    }
}

fn outcome(reply: Reply) -> Result<Value, Failure> {
    if reply.ok {
        return Ok(reply.value);
    }
    Err(reply
        .error
        .unwrap_or_else(|| Failure::new("failed", "the runtime reported a failure with no detail")))
}

impl Drop for Kernel {
    fn drop(&mut self) {
        drop(self.input.take());
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.wait();
        }
    }
}
