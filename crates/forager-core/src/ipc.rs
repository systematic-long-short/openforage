use std::io::{self, Read, Write};
use std::path::Path;

#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};

#[cfg(windows)]
use std::net::{TcpListener, TcpStream};
#[cfg(windows)]
use std::time::Duration;

#[cfg(windows)]
use serde::{Deserialize, Serialize};

#[cfg(windows)]
#[derive(Serialize, Deserialize)]
struct WindowsEndpoint {
    transport: String,
    addr: String,
    token: String,
}

#[cfg(windows)]
#[derive(Deserialize)]
struct AuthHandshake {
    auth: String,
}

/// Cross-platform local IPC stream: Unix domain socket on Unix, authenticated loopback TCP on Windows.
pub struct IpcStream {
    #[cfg(unix)]
    inner: UnixStream,
    #[cfg(windows)]
    inner: TcpStream,
}

impl IpcStream {
    /// Connects to the local IPC endpoint at `path`.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if the endpoint does not exist or cannot be connected to.
    pub fn connect(path: &Path) -> io::Result<Self> {
        #[cfg(unix)]
        {
            Ok(Self {
                inner: UnixStream::connect(path)?,
            })
        }
        #[cfg(windows)]
        {
            let text = std::fs::read_to_string(path)?;
            let endpoint: WindowsEndpoint = serde_json::from_str(&text)
                .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))?;
            if endpoint.transport != "tcp" || endpoint.token.len() != 64 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid Windows supervisor endpoint descriptor",
                ));
            }
            let mut stream = TcpStream::connect(&endpoint.addr)?;
            stream.set_nodelay(true)?;
            let handshake = serde_json::json!({"auth": endpoint.token}).to_string();
            writeln!(stream, "{handshake}")?;
            stream.flush()?;
            Ok(Self { inner: stream })
        }
    }

    /// Checks whether a live listener answers at `path` without sending a call.
    #[must_use]
    pub fn probe(path: &Path) -> bool {
        Self::connect(path).is_ok()
    }

    /// Clones the underlying OS stream handle for full-duplex reader/writer splits.
    ///
    /// # Errors
    ///
    /// Returns any OS error cloning the handle.
    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            inner: self.inner.try_clone()?,
        })
    }
}

impl Read for IpcStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf)
    }
}

impl Write for IpcStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Cross-platform local IPC listener: `0600` Unix socket on Unix, token-authenticated `127.0.0.1` listener on Windows.
pub struct IpcListener {
    #[cfg(unix)]
    inner: UnixListener,
    #[cfg(windows)]
    inner: TcpListener,
    #[cfg(windows)]
    token: String,
}

impl IpcListener {
    /// Binds a new local IPC listener at `path`, creating an owner-only socket or descriptor file.
    ///
    /// # Errors
    ///
    /// Returns any I/O error creating parent directories, binding the socket, or writing the descriptor.
    pub fn bind(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            crate::fs_util::create_dir_owner_only(parent)?;
        }
        #[cfg(unix)]
        {
            let listener = UnixListener::bind(path)?;
            crate::fs_util::set_file_owner_only(path)?;
            Ok(Self { inner: listener })
        }
        #[cfg(windows)]
        {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let addr = listener.local_addr()?.to_string();
            let token = crate::fs_util::random_hex_32()?;
            let desc = WindowsEndpoint {
                transport: "tcp".to_owned(),
                addr,
                token: token.clone(),
            };
            let encoded = serde_json::to_vec(&desc)
                .map_err(|err| io::Error::other(err.to_string()))?;
            crate::fs_util::atomic_write(path, &encoded, true)?;
            Ok(Self {
                inner: listener,
                token,
            })
        }
    }

    /// Accepts the next authenticated client stream.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if the listener accept call fails or (on Windows) authentication fails.
    pub fn accept(&self) -> io::Result<IpcStream> {
        #[cfg(unix)]
        {
            let (stream, _) = self.inner.accept()?;
            Ok(IpcStream { inner: stream })
        }
        #[cfg(windows)]
        {
            loop {
                let (mut stream, _) = self.inner.accept()?;
                let _ = stream.set_nodelay(true);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let Ok(line) = read_handshake_line(&mut stream) else {
                    continue;
                };
                let ok = serde_json::from_str::<AuthHandshake>(&line)
                    .is_ok_and(|hs| constant_time_eq(hs.auth.as_bytes(), self.token.as_bytes()));
                if !ok {
                    continue;
                }
                let _ = stream.set_read_timeout(None);
                return Ok(IpcStream { inner: stream });
            }
        }
    }
}

#[cfg(windows)]
fn read_handshake_line(stream: &mut TcpStream) -> io::Result<String> {
    let mut buf = Vec::with_capacity(96);
    let mut byte = [0_u8; 1];
    while buf.len() < 256 {
        let n = stream.read(&mut byte)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "client closed before auth handshake",
            ));
        }
        buf.push(byte[0]);
        if byte[0] == b'\n' {
            return String::from_utf8(buf)
                .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()));
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "auth handshake exceeded maximum length",
    ))
}

#[cfg(windows)]
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};

    #[test]
    fn ipc_roundtrip_and_auth_boundary() -> Result<(), Box<dyn std::error::Error>> {
        let hex = crate::fs_util::random_hex_32().unwrap_or_else(|_| "00020002".to_owned());
        let short = &hex[..8.min(hex.len())];
        let dir = std::env::temp_dir().join(format!("fg-ipc-{}-{short}", std::process::id()));
        let endpoint = dir.join("s.sock");
        let listener = IpcListener::bind(&endpoint)?;

        let server = std::thread::spawn(move || -> io::Result<()> {
            let mut stream = listener.accept()?;
            let mut line = String::new();
            let mut reader = BufReader::new(stream.try_clone()?);
            reader.read_line(&mut line)?;
            writeln!(stream, "echo:{}", line.trim())?;
            stream.flush()
        });

        #[cfg(windows)]
        {
            let raw = std::fs::read_to_string(&endpoint)?;
            let desc: WindowsEndpoint = serde_json::from_str(&raw)?;
            let mut rogue = TcpStream::connect(&desc.addr)?;
            writeln!(rogue, "{{\"auth\":\"{}\"}}", "0".repeat(64))?;
            let _ = rogue.flush();
            drop(rogue);
        }

        let mut client = IpcStream::connect(&endpoint)?;
        writeln!(client, "ping")?;
        client.flush()?;
        let mut resp = String::new();
        BufReader::new(client).read_line(&mut resp)?;
        assert_eq!(resp.trim(), "echo:ping");
        match server.join() {
            Ok(res) => res?,
            Err(_) => return Err("IPC server thread panicked".into()),
        }
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
