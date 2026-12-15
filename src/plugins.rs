use futures::channel::mpsc::UnboundedSender;
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    thread,
};

#[derive(Deserialize, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum When {
    #[default]
    Always,
    File,
    Git,
}

#[derive(Deserialize, Clone)]
pub struct CommandSpec {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub when: When,
}

#[derive(Deserialize)]
struct Manifest {
    name: String,
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    commands: Vec<CommandSpec>,
}

#[derive(Serialize, Clone)]
pub struct FileContext {
    pub path: String,
    pub repo: Option<String>,
    pub nvim: Option<String>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Request<'a> {
    Command {
        id: &'a str,
        file: Option<&'a FileContext>,
    },
    Chat {
        text: &'a str,
    },
    Agent {
        id: &'a str,
    },
    Stop,
    FileClosed,
}

#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    Tool,
    Error,
}

#[derive(Deserialize, Clone)]
pub struct AgentChoice {
    pub id: String,
    pub title: String,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Event {
    ChatOpen {
        title: String,
        agents: Vec<AgentChoice>,
        agent: String,
    },
    ChatMessage {
        role: Role,
        text: String,
    },
    ChatBusy {
        busy: bool,
    },
    ChatClosed,
    Notice {
        text: String,
    },
    #[serde(skip)]
    Exited,
}

pub type Events = UnboundedSender<(usize, Event)>;

struct Running {
    process: Child,
    stdin: ChildStdin,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

pub struct Plugin {
    pub name: String,
    pub commands: Vec<CommandSpec>,
    program: PathBuf,
    args: Vec<String>,
    directory: PathBuf,
    running: Option<Running>,
}

impl Plugin {
    fn read(directory: &Path) -> Option<Self> {
        let manifest = std::fs::read_to_string(directory.join("plugin.json")).ok()?;
        let manifest: Manifest = serde_json::from_str(&manifest).ok()?;
        let program = if manifest.command.contains('/') {
            directory.join(&manifest.command)
        } else {
            PathBuf::from(&manifest.command)
        };
        Some(Self {
            name: manifest.name,
            commands: manifest.commands,
            program,
            args: manifest.args,
            directory: directory.to_owned(),
            running: None,
        })
    }

    pub fn stop(&mut self) {
        self.running = None;
    }

    pub fn send(&mut self, index: usize, request: &Request, events: &Events) -> Result<(), String> {
        if self.running.is_none() {
            self.running = Some(self.start(index, events.clone())?);
        }
        let running = self.running.as_mut().expect("plugin was just started");
        let mut line = serde_json::to_string(request).map_err(|error| error.to_string())?;
        line.push('\n');
        let written = running
            .stdin
            .write_all(line.as_bytes())
            .and_then(|()| running.stdin.flush());
        written.map_err(|error| {
            self.running = None;
            format!("The {} plugin stopped: {error}", self.name)
        })
    }

    fn start(&self, index: usize, events: Events) -> Result<Running, String> {
        let mut process = Command::new(&self.program)
            .args(&self.args)
            .current_dir(&self.directory)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("Could not start the {} plugin: {error}", self.name))?;
        let stdin = process.stdin.take().expect("piped stdin");
        let stdout = process.stdout.take().expect("piped stdout");
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(event) = serde_json::from_str(&line)
                    && events.unbounded_send((index, event)).is_err()
                {
                    return;
                }
            }
            let _ = events.unbounded_send((index, Event::Exited));
        });
        Ok(Running { process, stdin })
    }
}

pub fn load(home: &Path) -> Vec<Plugin> {
    let mut roots = vec![home.join(".config/memento/plugins")];
    if let Ok(executable) = std::env::current_exe()
        && let Some(contents) = executable.parent().and_then(Path::parent)
    {
        roots.push(contents.join("Resources/plugins"));
    }
    let mut plugins: Vec<Plugin> = vec![];
    for root in roots {
        let Ok(directories) = std::fs::read_dir(root) else {
            continue;
        };
        let mut directories: Vec<PathBuf> =
            directories.flatten().map(|entry| entry.path()).collect();
        directories.sort();
        for directory in directories {
            if let Some(plugin) = Plugin::read(&directory)
                && !plugins.iter().any(|known| known.name == plugin.name)
            {
                plugins.push(plugin);
            }
        }
    }
    plugins
}
