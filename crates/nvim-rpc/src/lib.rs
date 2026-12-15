use rmpv::Value;
use std::collections::HashMap;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

pub use rmpv::Value as RpcValue;

const REPLY_TIMEOUT: Duration = Duration::from_secs(10);

type Pending = Arc<Mutex<HashMap<u32, Sender<Result<Value, String>>>>>;

#[derive(Clone)]
pub struct Client {
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    pending: Pending,
    next_id: Arc<AtomicU32>,
}

pub struct Notification {
    pub method: String,
    pub params: Vec<Value>,
}

impl Client {
    pub fn new(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        on_notification: impl FnMut(Notification) + Send + 'static,
    ) -> Self {
        let client = Self {
            writer: Arc::new(Mutex::new(Box::new(BufWriter::new(writer)))),
            pending: Pending::default(),
            next_id: Arc::new(AtomicU32::new(1)),
        };
        let pending = client.pending.clone();
        let writer = client.writer.clone();
        thread::spawn(move || read_messages(reader, pending, writer, on_notification));
        client
    }

    pub fn connect(socket: &Path) -> io::Result<Self> {
        let stream = UnixStream::connect(socket)?;
        Ok(Self::new(stream.try_clone()?, stream, |_| {}))
    }

    pub fn request(&self, method: &str, params: Vec<Value>) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::channel();
        self.pending.lock().unwrap().insert(id, sender);
        let message = Value::Array(vec![
            0.into(),
            id.into(),
            method.into(),
            Value::Array(params),
        ]);
        if let Err(error) = self.send(&message) {
            self.pending.lock().unwrap().remove(&id);
            return Err(error.to_string());
        }
        match receiver.recv_timeout(REPLY_TIMEOUT) {
            Ok(reply) => reply,
            Err(RecvTimeoutError::Timeout) => {
                self.pending.lock().unwrap().remove(&id);
                Err("Neovim did not answer in time".into())
            }
            Err(RecvTimeoutError::Disconnected) => Err("Neovim closed the connection".into()),
        }
    }

    pub fn notify(&self, method: &str, params: Vec<Value>) {
        let message = Value::Array(vec![2.into(), method.into(), Value::Array(params)]);
        let _ = self.send(&message);
    }

    pub fn exec_lua(&self, code: &str, args: Vec<Value>) -> Result<Value, String> {
        self.request("nvim_exec_lua", vec![code.into(), Value::Array(args)])
    }

    fn send(&self, message: &Value) -> io::Result<()> {
        let mut writer = self.writer.lock().unwrap();
        rmpv::encode::write_value(&mut *writer, message).map_err(io::Error::other)?;
        writer.flush()
    }
}

fn read_messages(
    reader: impl Read,
    pending: Pending,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    mut on_notification: impl FnMut(Notification),
) {
    let mut reader = BufReader::new(reader);
    while let Ok(Value::Array(message)) = rmpv::decode::read_value(&mut reader) {
        match message.first().and_then(Value::as_u64) {
            Some(0) => {
                let id = message.get(1).cloned().unwrap_or(Value::Nil);
                let reply = Value::Array(vec![
                    1.into(),
                    id,
                    "Memento does not answer requests".into(),
                    Value::Nil,
                ]);
                let mut writer = writer.lock().unwrap();
                let _ = rmpv::encode::write_value(&mut *writer, &reply);
                let _ = writer.flush();
            }
            Some(1) => {
                let Some(id) = message.get(1).and_then(Value::as_u64) else {
                    continue;
                };
                let Some(sender) = pending.lock().unwrap().remove(&(id as u32)) else {
                    continue;
                };
                let error = message.get(2).cloned().unwrap_or(Value::Nil);
                let result = message.get(3).cloned().unwrap_or(Value::Nil);
                let _ = sender.send(if error.is_nil() {
                    Ok(result)
                } else {
                    Err(error_text(&error))
                });
            }
            Some(2) => {
                let method = message
                    .get(1)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let params = match message.get(2) {
                    Some(Value::Array(params)) => params.clone(),
                    _ => vec![],
                };
                on_notification(Notification { method, params });
            }
            _ => {}
        }
    }
    for (_, sender) in pending.lock().unwrap().drain() {
        let _ = sender.send(Err("Neovim closed the connection".into()));
    }
}

fn error_text(error: &Value) -> String {
    match error {
        Value::Array(parts) => parts
            .get(1)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| error.to_string()),
        Value::String(text) => text.as_str().unwrap_or_default().to_owned(),
        other => other.to_string(),
    }
}

mod buffer;
pub use buffer::Buffer;
