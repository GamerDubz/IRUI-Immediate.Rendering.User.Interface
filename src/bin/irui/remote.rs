//! Loopback TCP client for the IRUI automation protocol (`IRUI_AUTOMATION=1`).
//!
//! Shared by both the `irui` CLI (`inspect --attach`, `tree --attach`,
//! `screenshot --attach`) and the `irui mcp` stdio server.

use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

/// A running IRUI app reached over its loopback automation endpoint.
pub(super) struct Remote {
    pub(super) addr: SocketAddr,
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

impl Remote {
    pub(super) fn connect(addr: &str) -> Result<Self, String> {
        let addrs: Vec<SocketAddr> = addr
            .to_socket_addrs()
            .map_err(|e| format!("cannot resolve {addr:?}: {e}"))?
            .filter(|a| a.ip().is_loopback())
            .collect();
        let stream = TcpStream::connect_timeout(
            addrs
                .first()
                .ok_or("attach only connects to loopback addresses, e.g. 127.0.0.1:PORT")?,
            Duration::from_secs(5),
        )
        .map_err(|e| format!("cannot connect to {addr}: {e}"))?;
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .map_err(|e| e.to_string())?;
        let addr = stream.peer_addr().map_err(|e| e.to_string())?;
        let writer = stream.try_clone().map_err(|e| e.to_string())?;
        Ok(Self {
            addr,
            reader: BufReader::new(stream),
            writer,
        })
    }

    pub(super) fn request(&mut self, req: &Value) -> Result<Value, String> {
        let mut line = serde_json::to_vec(req).map_err(|e| e.to_string())?;
        line.push(b'\n');
        self.writer
            .write_all(&line)
            .map_err(|e| format!("app connection lost: {e}"))?;
        let mut buf = String::new();
        match self.reader.read_line(&mut buf) {
            Ok(0) => Err("the app closed the automation connection".into()),
            Ok(_) => serde_json::from_str(&buf).map_err(|e| format!("bad reply from app: {e}")),
            Err(e) => Err(format!("app did not answer: {e}")),
        }
    }

    pub(super) fn command(&mut self, req: &Value) -> Result<Value, String> {
        let reply = self.request(req)?;
        if reply["ok"] == true {
            Ok(reply)
        } else {
            Err(reply["error"]
                .as_str()
                .unwrap_or("request failed")
                .to_owned())
        }
    }
}
