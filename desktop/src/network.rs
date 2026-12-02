use anyhow::{Context, Result, ensure};
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::Value;
use std::{
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
pub struct Connection {
    pub endpoint: String,
    pub token: String,
}
impl Connection {
    pub fn read(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("Read connection settings at {}", path.display()))?;
        let connection: Self = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
        let url = reqwest::Url::parse(&connection.endpoint)?;
        ensure!(
            url.scheme() == "http"
                && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "::1")),
            "Use a local loopback connection through the managed device tunnel"
        );
        ensure!(!connection.token.is_empty(), "Missing client credential");
        Ok(connection)
    }
}
pub enum Command {
    Refresh,
    Run(String),
    Post {
        operation: String,
        path: String,
        bytes: String,
    },
}
pub enum Event {
    Snapshot(Value),
    Failure(String),
    Run {
        id: String,
        result: Result<Value, String>,
    },
    Mutation {
        operation: String,
        result: Result<Value, String>,
    },
}
pub struct Network {
    pub tx: mpsc::Sender<Command>,
    pub rx: mpsc::Receiver<Event>,
}
impl Network {
    pub fn start(path: std::path::PathBuf, context: eframe::egui::Context) -> Self {
        Self::start_with_interval(path, context, Duration::from_secs(3))
    }
    fn start_with_interval(
        path: std::path::PathBuf,
        context: eframe::egui::Context,
        poll_interval: Duration,
    ) -> Self {
        let (tx, commands) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        thread::spawn(move || {
            let client = Client::builder()
                .connect_timeout(Duration::from_secs(3))
                .timeout(Duration::from_secs(12))
                .build();
            let Ok(client) = client else {
                let _ = events.send(Event::Failure(
                    "Could not initialize the connection client".into(),
                ));
                return;
            };
            let mut next_snapshot = Instant::now() + poll_interval;
            loop {
                let wait = next_snapshot.saturating_duration_since(Instant::now());
                let command = if wait.is_zero() {
                    Command::Refresh
                } else {
                    match commands.recv_timeout(wait) {
                        Ok(c) => c,
                        Err(mpsc::RecvTimeoutError::Timeout) => Command::Refresh,
                        Err(_) => break,
                    }
                };
                let connection = Connection::read(&path);
                match command {
                    Command::Refresh => {
                        let result = connection.and_then(|c| {
                            client
                                .get(format!("{}/api/studio", c.endpoint.trim_end_matches('/')))
                                .bearer_auth(c.token)
                                .send()?
                                .error_for_status()?
                                .json::<Value>()
                                .map_err(Into::into)
                        });
                        next_snapshot = Instant::now() + poll_interval;
                        let event = match result {
                            Ok(v) if v["schema_version"]==2 => Event::Snapshot(v),
                            Ok(_)=>Event::Failure("Unsupported coordinator snapshot schema. Update the app before editing.".into()),
                            Err(e) => Event::Failure(format!(
                                "Coordinator unavailable: {e}. Your drafts remain here."
                            )),
                        };
                        if events.send(event).is_err() {
                            break;
                        }
                    }
                    Command::Run(id) => {
                        let result = connection
                            .and_then(|c| {
                                let mut url = reqwest::Url::parse(&format!(
                                    "{}/api/studio/runs/",
                                    c.endpoint.trim_end_matches('/')
                                ))?;
                                url.path_segments_mut()
                                    .map_err(|_| anyhow::anyhow!("Invalid run URL"))?
                                    .pop_if_empty()
                                    .push(&id);
                                client
                                    .get(url)
                                    .bearer_auth(c.token)
                                    .send()?
                                    .error_for_status()?
                                    .json::<Value>()
                                    .map_err(Into::into)
                            })
                            .map_err(|e| e.to_string());
                        if events.send(Event::Run { id, result }).is_err() {
                            break;
                        }
                    }
                    Command::Post {
                        operation,
                        path,
                        bytes,
                    } => {
                        let result=connection.and_then(|c|{
                            ensure!(path.starts_with("/api/studio/")&&!path.contains("..")&&!path.contains('?'),"Invalid studio request path");
                            let response=client.post(format!("{}{}",c.endpoint.trim_end_matches('/'),path)).bearer_auth(c.token).header("Content-Type","application/json").body(bytes).send()?;
                            let status=response.status();let result:Value=response.json()?;
                            ensure!(status.is_success(),"{}: {}",status.as_u16(),result.get("error").and_then(Value::as_str).unwrap_or("Request rejected"));
                            Ok(result)
                        }).map_err(|e|format!("{e}. The request was not automatically retried. Inspect shared state before resubmitting an uncertain outcome."));
                        if events.send(Event::Mutation { operation, result }).is_err() {
                            break;
                        }
                    }
                }
                context.request_repaint();
            }
        });
        Self { tx, rx }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    #[test]
    fn failing_run_requests_cannot_starve_snapshot_polling() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("client.json");
        std::fs::write(
            &path,
            serde_json::json!({"endpoint":format!("http://{address}"),"token":"test"}).to_string(),
        )
        .unwrap();
        let server = thread::spawn(move || {
            let mut runs = 0;
            loop {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut request = [0; 2048];
                let count = socket.read(&mut request).unwrap();
                let request = String::from_utf8_lossy(&request[..count]);
                let snapshot = request.starts_with("GET /api/studio HTTP");
                assert!(
                    snapshot || request.starts_with("GET /api/studio/runs/missing HTTP"),
                    "run detail URL must not contain a double slash"
                );
                let body = if snapshot {
                    r#"{"schema_version":2}"#
                } else {
                    r#"{"error":"not found"}"#
                };
                let status = if snapshot { "200 OK" } else { "404 Not Found" };
                thread::sleep(Duration::from_millis(15));
                socket.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).unwrap();
                if snapshot {
                    return runs;
                }
                runs += 1;
                assert!(runs < 12, "snapshot was starved by queued run requests");
            }
        });
        let network = Network::start_with_interval(
            path,
            eframe::egui::Context::default(),
            Duration::from_millis(50),
        );
        for _ in 0..20 {
            network.tx.send(Command::Run("missing".into())).unwrap();
        }
        loop {
            match network.rx.recv_timeout(Duration::from_secs(3)).unwrap() {
                Event::Snapshot(_) => break,
                Event::Run { result: Err(_), .. } => {}
                _ => panic!("unexpected event"),
            }
        }
        drop(network);
        assert!(server.join().unwrap() <= 6);
    }
    #[test]
    fn connection_rejects_remote_or_missing_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("client.json");
        for body in [
            r#"{"endpoint":"https://example.com","token":"test"}"#,
            r#"{"endpoint":"http://127.0.0.1:1","token":""}"#,
        ] {
            std::fs::write(&path, body).unwrap();
            assert!(Connection::read(&path).is_err());
        }
        std::fs::write(&path, r#"{"endpoint":"http://127.0.0.1:1","token":"test"}"#).unwrap();
        assert!(Connection::read(&path).is_ok());
    }
    #[test]
    fn mutation_sends_exact_reviewed_bytes_once_even_after_error() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("client.json");
        std::fs::write(
            &path,
            serde_json::to_vec(
                &serde_json::json!({"endpoint":format!("http://{address}"),"token":"test-only"}),
            )
            .unwrap(),
        )
        .unwrap();
        let bytes=r#"{"key":"immutable-test","from_agent_id":"writer","to_agent_id":"reviewer","text":"first\nsecond"}"#.to_owned();
        let expected = bytes.clone();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut received = Vec::new();
            let mut chunk = [0; 2048];
            loop {
                let count = socket.read(&mut chunk).unwrap();
                assert!(count > 0);
                received.extend_from_slice(&chunk[..count]);
                if let Some(offset) = received.windows(4).position(|b| b == b"\r\n\r\n")
                    && received.len() >= offset + 4 + expected.len()
                {
                    assert_eq!(&received[offset + 4..], expected.as_bytes());
                    break;
                }
            }
            let headers = String::from_utf8_lossy(&received);
            assert!(headers.starts_with("POST /api/studio/messages HTTP/1.1"));
            assert!(headers.contains("Bearer test-only"));
            let response = r#"{"error":"intentional fixture failure"}"#;
            socket.write_all(format!("HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",response.len(),response).as_bytes()).unwrap();
            listener.set_nonblocking(true).unwrap();
            listener
        });
        let network = Network::start(path, eframe::egui::Context::default());
        network
            .tx
            .send(Command::Post {
                operation: "message".into(),
                path: "/api/studio/messages".into(),
                bytes,
            })
            .unwrap();
        match network.rx.recv_timeout(Duration::from_secs(5)).unwrap() {
            Event::Mutation {
                result: Err(error), ..
            } => assert!(error.contains("not automatically retried")),
            _ => panic!("expected explicit failure"),
        }
        drop(network);
        let listener = server.join().unwrap();
        assert!(listener.accept().is_err());
    }
}
