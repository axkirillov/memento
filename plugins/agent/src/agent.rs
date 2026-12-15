use crate::context::{self, FileContext};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread;

#[derive(Clone, Copy, PartialEq)]
pub enum Agent {
    Claude,
    Codex,
}

pub enum Update {
    Text(String),
    Tool(String),
    Problem(String),
    Complaint(String),
    Session(String),
    Done,
    Exited,
}

pub struct Process {
    pub id: u64,
    child: Child,
    stdin: Option<ChildStdin>,
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Agent {
    pub const ALL: [Agent; 2] = [Agent::Claude, Agent::Codex];

    pub fn id(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|agent| agent.id() == id)
    }

    pub fn installed(self) -> bool {
        std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|directory| directory.join(self.id()).is_file())
        })
    }

    pub fn keeps_running(self) -> bool {
        self == Agent::Claude
    }

    fn command(self, file: &FileContext, session: Option<&str>) -> Command {
        let program = std::env::current_exe().unwrap_or_else(|_| "memento-agent".into());
        let program = program.to_string_lossy();
        let socket = file.nvim.as_deref().unwrap_or_default();
        let mut command = Command::new(self.id());
        match self {
            Agent::Claude => {
                let servers = json!({ "mcpServers": { "memento": {
                    "command": program,
                    "args": ["mcp", socket, file.path],
                } } });
                command
                    .args(["-p", "--verbose"])
                    .args(["--input-format", "stream-json"])
                    .args(["--output-format", "stream-json"])
                    .args(["--tools", "Read,Grep,Glob"])
                    .args(["--mcp-config", &servers.to_string(), "--strict-mcp-config"])
                    .args([
                        "--allowedTools",
                        "Read,Grep,Glob,mcp__memento__read_buffer,mcp__memento__edit_buffer,mcp__memento__write_buffer,mcp__memento__commit",
                    ])
                    .args(["--permission-mode", "dontAsk"])
                    .args(["--append-system-prompt", &context::instructions(file)]);
                if let Some(session) = session {
                    command.args(["--resume", session]);
                }
            }
            Agent::Codex => {
                command.arg("exec");
                if session.is_some() {
                    command.arg("resume");
                }
                command
                    .args(["--json", "--skip-git-repo-check"])
                    .args(["-c", "sandbox_mode=\"read-only\""])
                    .args(["-c", "approval_policy=\"never\""])
                    .args([
                        "-c",
                        &format!("mcp_servers.memento.command={}", json!(program)),
                    ])
                    .args([
                        "-c",
                        "mcp_servers.memento.default_tools_approval_mode=\"approve\"",
                    ])
                    .args([
                        "-c",
                        &format!(
                            "mcp_servers.memento.args={}",
                            json!(["mcp", socket, file.path])
                        ),
                    ]);
                if let Some(session) = session {
                    command.arg(session);
                }
                command.arg("-");
            }
        }
        command.current_dir(file.directory());
        command
    }

    pub fn start(
        self,
        id: u64,
        file: &FileContext,
        session: Option<&str>,
        updates: Sender<(u64, Update)>,
    ) -> Result<Process, String> {
        let mut child = self
            .command(file, session)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("Could not start {}: {error}", self.title()))?;
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let complaint = thread::spawn(move || {
            let mut text = String::new();
            let _ = BufReader::new(stderr).read_to_string(&mut text);
            text
        });
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Ok(event) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                for update in self.read(&event) {
                    if updates.send((id, update)).is_err() {
                        return;
                    }
                }
            }
            let complaint = complaint.join().unwrap_or_default();
            let _ = updates.send((id, Update::Complaint(complaint)));
            let _ = updates.send((id, Update::Exited));
        });
        Ok(Process {
            id,
            stdin: child.stdin.take(),
            child,
        })
    }

    pub fn first_message(self, file: &FileContext, message: &str) -> String {
        match self {
            Agent::Claude => message.to_owned(),
            Agent::Codex => format!("{}\n\n{message}", context::instructions(file)),
        }
    }

    pub fn say(self, process: &mut Process, message: &str) -> Result<(), String> {
        let payload = match self {
            Agent::Claude => {
                let line = json!({ "type": "user", "message": {
                    "role": "user",
                    "content": [{ "type": "text", "text": message }],
                } });
                format!("{line}\n")
            }
            Agent::Codex => message.to_owned(),
        };
        let stdin = process.stdin.as_mut().ok_or("The agent is not listening")?;
        stdin
            .write_all(payload.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|error| format!("Could not reach {}: {error}", self.title()))?;
        if !self.keeps_running() {
            process.stdin = None;
        }
        Ok(())
    }

    fn read(self, event: &Value) -> Vec<Update> {
        let kind = event["type"].as_str().unwrap_or_default();
        match self {
            Agent::Claude => match kind {
                "system" if event["subtype"] == "init" => session(&event["session_id"]),
                "assistant" => event["message"]["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|block| match block["type"].as_str()? {
                        "text" => visible(block["text"].as_str()?).map(Update::Text),
                        "tool_use" => {
                            Some(Update::Tool(tool(block["name"].as_str()?, &block["input"])))
                        }
                        _ => None,
                    })
                    .collect(),
                "result" => {
                    let mut updates = vec![];
                    if event["is_error"] == true {
                        let reason = event["result"].as_str().unwrap_or("The turn failed");
                        updates.push(Update::Problem(reason.to_owned()));
                    }
                    updates.push(Update::Done);
                    updates
                }
                _ => vec![],
            },
            Agent::Codex => match kind {
                "thread.started" => session(&event["thread_id"]),
                "item.started" if event["item"]["type"] == "mcp_tool_call" => {
                    vec![Update::Tool(tool(
                        event["item"]["tool"].as_str().unwrap_or("tool"),
                        &event["item"]["arguments"],
                    ))]
                }
                "item.completed" => match event["item"]["type"].as_str() {
                    Some("agent_message") => event["item"]["text"]
                        .as_str()
                        .and_then(visible)
                        .map(Update::Text)
                        .into_iter()
                        .collect(),
                    Some("mcp_tool_call") => event["item"]["error"]["message"]
                        .as_str()
                        .map(|problem| Update::Problem(problem.to_owned()))
                        .into_iter()
                        .collect(),
                    Some("error") => problem(&event["item"]["message"]),
                    _ => vec![],
                },
                "turn.completed" => vec![Update::Done],
                "turn.failed" => {
                    let mut updates = problem(&event["error"]["message"]);
                    updates.push(Update::Done);
                    updates
                }
                "error" => problem(&event["message"]),
                _ => vec![],
            },
        }
    }

    pub fn ask_once(self, directory: &Path, question: &str) -> Result<String, String> {
        let answer_file =
            std::env::temp_dir().join(format!("memento-answer-{}", std::process::id()));
        let mut command = Command::new(self.id());
        match self {
            Agent::Claude => command.args(["-p", "--tools", "", "--output-format", "text"]),
            Agent::Codex => command
                .args(["exec", "--skip-git-repo-check", "--ephemeral"])
                .args(["-c", "sandbox_mode=\"read-only\""])
                .args(["-c", "approval_policy=\"never\""])
                .arg("-o")
                .arg(&answer_file)
                .arg("-"),
        };
        let mut child = command
            .current_dir(directory)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("Could not start {}: {error}", self.title()))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(question.as_bytes());
        }
        let output = child
            .wait_with_output()
            .map_err(|error| error.to_string())?;
        let answer = match self {
            Agent::Claude => String::from_utf8_lossy(&output.stdout).into_owned(),
            Agent::Codex => std::fs::read_to_string(&answer_file).unwrap_or_default(),
        };
        let _ = std::fs::remove_file(&answer_file);
        if !output.status.success() || answer.trim().is_empty() {
            return Err(format!(
                "{} did not answer. {}",
                self.title(),
                last_lines(&String::from_utf8_lossy(&output.stderr))
            ));
        }
        Ok(answer)
    }
}

pub fn last_lines(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    lines[lines.len().saturating_sub(3)..].join("\n")
}

fn session(id: &Value) -> Vec<Update> {
    id.as_str()
        .map(|id| Update::Session(id.to_owned()))
        .into_iter()
        .collect()
}

fn problem(message: &Value) -> Vec<Update> {
    vec![Update::Problem(
        message.as_str().unwrap_or("The agent failed").to_owned(),
    )]
}

fn visible(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn tool(name: &str, input: &Value) -> String {
    let name = name.strip_prefix("mcp__memento__").unwrap_or(name);
    let brief = |text: &str| {
        let line = text.trim().lines().next().unwrap_or_default();
        match line.char_indices().nth(60) {
            Some((end, _)) => format!("{}…", &line[..end]),
            None => line.to_owned(),
        }
    };
    let subject = match name {
        "edit_buffer" => input["old_text"].as_str().map(brief),
        "Read" => input["file_path"].as_str().map(str::to_owned),
        "Grep" | "Glob" => input["pattern"].as_str().map(str::to_owned),
        _ => None,
    };
    match subject {
        Some(subject) => format!("{name}: {subject}"),
        None => name.to_owned(),
    }
}
