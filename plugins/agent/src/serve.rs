use crate::agent::{Agent, Process, Update, last_lines};
use crate::commit;
use crate::context::{self, FileContext};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::BufRead;
use std::sync::mpsc::{self, Sender};
use std::thread;

const FINISH: &str = "Finish the edits I started in this buffer.";

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum Request {
    Command {
        id: String,
        file: Option<FileContext>,
    },
    Chat {
        text: String,
    },
    Agent {
        id: String,
    },
    Stop,
    FileClosed,
}

enum Event {
    Host(Request),
    HostGone,
    Agent(u64, Update),
}

#[derive(Default)]
struct Session {
    id: Option<String>,
    process: Option<Process>,
    complaint: String,
}

struct Chat {
    file: FileContext,
    sessions: [Session; 2],
    busy: bool,
}

struct Server {
    agent: Agent,
    chat: Option<Chat>,
    started: u64,
    updates: Sender<(u64, Update)>,
}

fn tell(event: Value) {
    println!("{event}");
}

fn say(role: &str, text: &str) {
    tell(json!({ "type": "chat-message", "role": role, "text": text }));
}

fn notice(text: &str) {
    tell(json!({ "type": "notice", "text": text }));
}

impl Server {
    fn open_chat(&mut self, file: FileContext) {
        let agents: Vec<Agent> = Agent::ALL
            .into_iter()
            .filter(|agent| agent.installed())
            .collect();
        if agents.is_empty() {
            return notice("Install Claude Code or Codex to chat about this file.");
        }
        if !agents.contains(&self.agent) {
            self.agent = agents[0];
        }
        if let Err(problem) = file.buffer() {
            return notice(&problem);
        }
        let choices: Vec<Value> = agents
            .iter()
            .map(|agent| json!({ "id": agent.id(), "title": agent.title() }))
            .collect();
        tell(json!({
            "type": "chat-open",
            "title": file.name(),
            "agents": choices,
            "agent": self.agent.id(),
        }));
        say("tool", &file.path);
        self.chat = Some(Chat {
            file,
            sessions: Default::default(),
            busy: false,
        });
        self.send(None);
    }

    fn set_busy(&mut self, busy: bool) {
        if let Some(chat) = &mut self.chat {
            chat.busy = busy;
            tell(json!({ "type": "chat-busy", "busy": busy }));
        }
    }

    fn chat(&mut self, text: &str) {
        let note = if text.trim().is_empty() {
            FINISH
        } else {
            text.trim()
        };
        self.send(Some(note));
    }

    fn send(&mut self, note: Option<&str>) {
        let agent = self.agent;
        let Some(chat) = &mut self.chat else { return };
        if chat.busy {
            return;
        }
        if let Some(note) = note {
            say("user", note);
        }
        let session = &mut chat.sessions[agent as usize];
        let message = if session.id.is_some() {
            note.unwrap_or(FINISH).to_owned()
        } else {
            let buffer = match chat.file.buffer() {
                Ok(buffer) => buffer,
                Err(problem) => return say("error", &problem),
            };
            let opening = context::opening(&chat.file, &buffer);
            let message = match note {
                Some(note) => format!("{opening}\n\n{note}"),
                None => opening,
            };
            agent.first_message(&chat.file, &message)
        };
        if session.process.is_none() {
            self.started += 1;
            session.complaint.clear();
            match agent.start(
                self.started,
                &chat.file,
                session.id.as_deref(),
                self.updates.clone(),
            ) {
                Ok(process) => session.process = Some(process),
                Err(problem) => return say("error", &problem),
            }
        }
        let process = session
            .process
            .as_mut()
            .expect("the agent was just started");
        match agent.say(process, &message) {
            Ok(()) => self.set_busy(true),
            Err(problem) => {
                session.process = None;
                say("error", &problem);
            }
        }
    }

    fn stop(&mut self) {
        let Some(chat) = &mut self.chat else { return };
        if !chat.busy {
            return;
        }
        for session in &mut chat.sessions {
            session.process = None;
        }
        say("tool", "Stopped.");
        self.set_busy(false);
    }

    fn update(&mut self, process: u64, update: Update) {
        let Some(chat) = &mut self.chat else { return };
        let Some(agent) = Agent::ALL.into_iter().find(|agent| {
            chat.sessions[*agent as usize]
                .process
                .as_ref()
                .is_some_and(|running| running.id == process)
        }) else {
            return;
        };
        let session = &mut chat.sessions[agent as usize];
        match update {
            Update::Text(text) => say("assistant", &text),
            Update::Tool(text) => say("tool", &text),
            Update::Problem(text) => say("error", &text),
            Update::Complaint(text) => session.complaint = text,
            Update::Session(id) => session.id = Some(id),
            Update::Done => {
                if !agent.keeps_running() {
                    session.process = None;
                }
                self.set_busy(false);
            }
            Update::Exited => {
                session.process = None;
                if chat.busy {
                    let complaint = last_lines(&session.complaint);
                    say(
                        "error",
                        format!("{} stopped before it finished. {complaint}", agent.title()).trim(),
                    );
                    self.set_busy(false);
                }
            }
        }
    }

    fn commit(&self, file: FileContext) {
        let agent = self.agent;
        if !agent.installed() {
            return notice(&format!("{} is not installed.", agent.title()));
        }
        thread::spawn(move || match commit::commit(&file, agent, notice) {
            Ok(done) => notice(&done),
            Err(problem) => notice(&problem),
        });
    }

    fn handle(&mut self, request: Request) {
        match request {
            Request::Command { id, file } => match (id.as_str(), file) {
                ("open-chat", Some(file)) => self.open_chat(file),
                ("commit", Some(file)) => self.commit(file),
                _ => notice("Open a file first."),
            },
            Request::Chat { text } => self.chat(&text),
            Request::Agent { id } => {
                if let Some(agent) = Agent::from_id(&id)
                    && self.chat.as_ref().is_none_or(|chat| !chat.busy)
                {
                    self.agent = agent;
                }
            }
            Request::Stop => self.stop(),
            Request::FileClosed => self.chat = None,
        }
    }
}

pub fn run() {
    let (events, received) = mpsc::channel();
    let (updates, agent_updates) = mpsc::channel();
    let from_host = events.clone();
    thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Ok(request) = serde_json::from_str(&line)
                && from_host.send(Event::Host(request)).is_err()
            {
                return;
            }
        }
        let _ = from_host.send(Event::HostGone);
    });
    thread::spawn(move || {
        for (process, update) in agent_updates {
            if events.send(Event::Agent(process, update)).is_err() {
                return;
            }
        }
    });
    let mut server = Server {
        agent: Agent::Claude,
        chat: None,
        started: 0,
        updates,
    };
    for event in received {
        match event {
            Event::Host(request) => server.handle(request),
            Event::Agent(process, update) => server.update(process, update),
            Event::HostGone => return,
        }
    }
}
