use crate::config::ipc_socket_path;
use std::io::{BufRead, BufReader, Write};
use std::thread;

#[derive(Debug, Clone)]
pub enum IpcCommand {
    Toggle,
    Start,
    Stop,
    Cancel,
    Show,
    SetLang(String),
    Quit,
}

impl IpcCommand {
    pub fn parse(line: &str) -> Option<Self> {
        let trimmed = line.trim();
        if let Some(lang) = trimmed.strip_prefix("lang:") {
            return Some(Self::SetLang(lang.trim().to_string()));
        }
        match trimmed {
            "toggle" => Some(Self::Toggle),
            "start" => Some(Self::Start),
            "stop" => Some(Self::Stop),
            "cancel" => Some(Self::Cancel),
            "show" => Some(Self::Show),
            "quit" => Some(Self::Quit),
            _ => None,
        }
    }

    pub fn serialize(&self) -> String {
        match self {
            Self::Toggle => "toggle".to_string(),
            Self::Start => "start".to_string(),
            Self::Stop => "stop".to_string(),
            Self::Cancel => "cancel".to_string(),
            Self::Show => "show".to_string(),
            Self::SetLang(l) => format!("lang:{l}"),
            Self::Quit => "quit".to_string(),
        }
    }
}

#[cfg(unix)]
pub fn try_send(cmd: &IpcCommand) -> bool {
    use std::os::unix::net::UnixStream;
    let path = ipc_socket_path();
    if let Ok(mut stream) = UnixStream::connect(&path) {
        let _ = writeln!(stream, "{}", cmd.serialize());
        let _ = stream.flush();
        return true;
    }
    false
}

#[cfg(unix)]
pub fn start_server<F>(on_cmd: F)
where
    F: Fn(IpcCommand) + Send + 'static,
{
    use std::os::unix::net::UnixListener;
    let path = ipc_socket_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("IPC bind failed ({}): {e}", path.display());
            return;
        }
    };
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            if reader.read_line(&mut line).is_ok()
                && let Some(cmd) = IpcCommand::parse(&line)
            {
                on_cmd(cmd);
            }
        }
    });
}

#[cfg(not(unix))]
pub fn try_send(cmd: &IpcCommand) -> bool {
    use std::net::TcpStream;
    let port_file = ipc_socket_path();
    let Ok(port_str) = std::fs::read_to_string(port_file) else {
        return false;
    };
    let Ok(port) = port_str.trim().parse::<u16>() else {
        return false;
    };
    if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
        let _ = writeln!(stream, "{}", cmd.serialize());
        let _ = stream.flush();
        return true;
    }
    false
}

#[cfg(not(unix))]
pub fn start_server<F>(on_cmd: F)
where
    F: Fn(IpcCommand) + Send + 'static,
{
    use std::net::TcpListener;
    let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)) else {
        return;
    };
    if let Ok(addr) = listener.local_addr() {
        let port_file = ipc_socket_path();
        if let Some(parent) = port_file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(port_file, addr.port().to_string());
    }
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            if reader.read_line(&mut line).is_ok()
                && let Some(cmd) = IpcCommand::parse(&line)
            {
                on_cmd(cmd);
            }
        }
    });
}
