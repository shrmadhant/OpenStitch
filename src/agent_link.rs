//! Live link between the AI agent's server (`openstitch --mcp`) and an open
//! editor window: the window listens on a local socket only this user can
//! open (off until the person allows it), and the server sends each tool call
//! there, so the agent's work appears on screen and goes into undo.
//!
//! Protocol: one JSON message per line. Request `{"nome": tool, "argumentos":
//! {...}}`, reply: the tool result (`{"content": [...], "isError": bool}`).

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

/// Longest a tool call may take in the window (a big preview or export).
const CALL_TIMEOUT: Duration = Duration::from_secs(300);

/// Where the open window listens: the user's private runtime folder.
pub fn socket_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(std::env::temp_dir);
    let user = std::env::var("USER").unwrap_or_else(|_| "usuario".into());
    dir.join(format!("openstitch-agente-{user}.sock"))
}

/// One tool call waiting for the window to run it.
pub struct Request {
    pub name: String,
    pub args: Value,
    pub reply: Sender<Value>,
}

/// The window's side: listening while it lives.
pub struct Link {
    path: PathBuf,
    stop: Arc<AtomicBool>,
    clients: Arc<AtomicUsize>,
    pub requests: Receiver<Request>,
}

impl Link {
    /// Start listening at `path`. `wake` is called when a request arrives (to
    /// repaint the window). Fails if another window already listens there.
    pub fn start(path: PathBuf, wake: impl Fn() + Send + Sync + 'static) -> Result<Link, String> {
        if path.exists() {
            if UnixStream::connect(&path).is_ok() {
                return Err("outra janela do OpenStitch já está ligada ao agente".into());
            }
            // left behind by a window that closed without cleaning up
            let _ = std::fs::remove_file(&path);
        }
        let listener = UnixListener::bind(&path).map_err(|e| format!("não foi possível abrir o canal do agente: {e}"))?;
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let clients = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = channel::<Request>();
        let wake = Arc::new(wake);
        {
            let stop = stop.clone();
            let clients = clients.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let (tx, stop, clients, wake) = (tx.clone(), stop.clone(), clients.clone(), wake.clone());
                            std::thread::spawn(move || serve(stream, tx, stop, clients, wake));
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(50)),
                    }
                }
            });
        }
        Ok(Link { path, stop, clients, requests: rx })
    }

    /// How many agent servers are connected now.
    pub fn clients(&self) -> usize {
        self.clients.load(Ordering::Relaxed)
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = std::fs::remove_file(&self.path);
    }
}

fn serve(stream: UnixStream, tx: Sender<Request>, stop: Arc<AtomicBool>, clients: Arc<AtomicUsize>, wake: Arc<dyn Fn() + Send + Sync>) {
    clients.fetch_add(1, Ordering::Relaxed);
    wake();
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let mut out = match stream.try_clone() {
        Ok(s) => s,
        Err(_) => {
            clients.fetch_sub(1, Ordering::Relaxed);
            return;
        }
    };
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    while !stop.load(Ordering::Relaxed) {
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let reply = match serde_json::from_str::<Value>(line.trim()) {
                    Ok(msg) => {
                        let name = msg.get("nome").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let args = msg.get("argumentos").cloned().unwrap_or(json!({}));
                        let (rtx, rrx) = channel();
                        if tx.send(Request { name, args, reply: rtx }).is_err() {
                            break;
                        }
                        wake();
                        rrx.recv_timeout(CALL_TIMEOUT).unwrap_or_else(|_| error("a janela do OpenStitch não respondeu"))
                    }
                    Err(e) => error(&format!("mensagem inválida: {e}")),
                };
                line.clear();
                if writeln!(out, "{reply}").and_then(|_| out.flush()).is_err() {
                    break;
                }
            }
            // read timeout: check whether the window is closing, keep what was read
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
            Err(_) => break,
        }
    }
    clients.fetch_sub(1, Ordering::Relaxed);
    wake();
}

pub fn error(msg: &str) -> Value {
    json!({"content": [{"type": "text", "text": format!("Erro: {msg}")}], "isError": true})
}

/// The agent server's side: a connection to the open window, if there is one.
#[derive(Default)]
pub struct Client {
    conn: Option<(UnixStream, BufReader<UnixStream>)>,
}

pub enum Sent {
    /// the window ran it
    Done(Value),
    /// no window to talk to: run it here
    NoWindow,
}

impl Client {
    /// Is a window listening (connecting if needed)?
    pub fn connected(&mut self) -> bool {
        if self.conn.is_none() {
            if let Ok(s) = UnixStream::connect(socket_path()) {
                let _ = s.set_read_timeout(Some(CALL_TIMEOUT + Duration::from_secs(5)));
                if let Ok(r) = s.try_clone() {
                    self.conn = Some((s, BufReader::new(r)));
                }
            }
        }
        self.conn.is_some()
    }

    pub fn send(&mut self, name: &str, args: &Value) -> Sent {
        let msg = json!({"nome": name, "argumentos": args});
        // a link that broke since the last call (window reopened) is retried
        // once, only when the request surely didn't get through
        for _ in 0..2 {
            if !self.connected() {
                return Sent::NoWindow;
            }
            let (s, r) = self.conn.as_mut().unwrap();
            if writeln!(s, "{msg}").and_then(|_| s.flush()).is_err() {
                self.conn = None;
                continue;
            }
            let mut line = String::new();
            return match r.read_line(&mut line) {
                Ok(n) if n > 0 => Sent::Done(serde_json::from_str(line.trim()).unwrap_or_else(|_| error("resposta inválida da janela"))),
                _ => {
                    self.conn = None;
                    // it may have been done: don't repeat it
                    Sent::Done(error("a ligação com a janela do OpenStitch caiu durante o pedido; confira o desenho (listar_objetos) antes de repetir"))
                }
            };
        }
        Sent::NoWindow
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window side answering with a real tool server, and a client sending to it.
    #[test]
    fn calls_reach_the_window_and_come_back() {
        let path = std::env::temp_dir().join(format!("openstitch-link-test-{}.sock", std::process::id()));
        let link = Link::start(path.clone(), || {}).expect("listen");
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "only this user may connect");
        }
        // a second window can't take the same channel
        assert!(Link::start(path.clone(), || {}).is_err());
        let window = std::thread::spawn(move || {
            let mut srv = crate::mcp::Server::default();
            for _ in 0..2 {
                let req = link.requests.recv_timeout(Duration::from_secs(10)).expect("request");
                let _ = req.reply.send(srv.call_result(&req.name, &req.args));
            }
            srv.items.len()
        });
        let s = UnixStream::connect(&path).unwrap();
        let mut c = Client { conn: Some((s.try_clone().unwrap(), BufReader::new(s))) };
        let Sent::Done(r) = c.send("adicionar_forma", &json!({"tipo": "circulo", "largura": 20})) else { panic!("no window") };
        assert_eq!(r["isError"], false, "{r}");
        let Sent::Done(r) = c.send("adicionar_forma", &json!({"tipo": "nada"})) else { panic!("no window") };
        assert_eq!(r["isError"], true);
        assert_eq!(window.join().unwrap(), 1);
        // the link is gone with the window; the socket file too
        std::thread::sleep(Duration::from_millis(100));
        assert!(!path.exists());
    }

    #[test]
    fn stale_channel_is_replaced() {
        let path = std::env::temp_dir().join(format!("openstitch-link-stale-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        // a socket file nobody listens on (a window that crashed)
        drop(UnixListener::bind(&path).unwrap());
        assert!(path.exists());
        // another test starting a program forks this process, and the child may
        // hold the dropped listener for a moment: try again briefly
        let mut link = Link::start(path.clone(), || {});
        for _ in 0..20 {
            if link.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
            link = Link::start(path.clone(), || {});
        }
        assert!(link.is_ok(), "{:?}", link.err());
    }
}
