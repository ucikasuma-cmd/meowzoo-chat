//! Server kecil untuk overlay OBS: http://localhost:PORT/
//! Pesan dikirim ke browser source lewat Server-Sent Events (/events).
use crate::config::app_dir;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

const OVERLAY_HTML: &str = include_str!("../assets/overlay.html");

pub fn start(port: u16, clients: Arc<Mutex<Vec<TcpStream>>>) -> Result<(), String> {
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("Port {port} dipakai: {e}"))?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let clients = clients.clone();
            std::thread::spawn(move || handle(stream, clients));
        }
    });
    Ok(())
}

fn handle(mut stream: TcpStream, clients: Arc<Mutex<Vec<TcpStream>>>) {
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    // buang header lainnya
    let mut line = String::new();
    while reader.read_line(&mut line).map(|n| n > 2).unwrap_or(false) {
        line.clear();
    }
    let path = first.split_whitespace().nth(1).unwrap_or("/").split('?').next().unwrap_or("/").to_string();

    match path.as_str() {
        "/events" => {
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\nAccess-Control-Allow-Origin: *\r\n\r\n: ok\n\n";
            if stream.write_all(head.as_bytes()).is_ok() {
                clients.lock().unwrap().push(stream);
            }
        }
        "/logos/youtube.png" | "/logos/tiktok.png" => {
            match std::fs::read(app_dir().join(path.trim_start_matches('/'))) {
                Ok(bytes) => respond(&mut stream, "200 OK", "image/png", &bytes),
                Err(_) => respond(&mut stream, "404 Not Found", "text/plain", b"logo belum ada"),
            }
        }
        "/" | "/overlay" | "/overlay.html" => {
            respond(&mut stream, "200 OK", "text/html; charset=utf-8", OVERLAY_HTML.as_bytes())
        }
        _ => respond(&mut stream, "404 Not Found", "text/plain", b"not found"),
    }
}

fn respond(stream: &mut TcpStream, status: &str, ctype: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
}
