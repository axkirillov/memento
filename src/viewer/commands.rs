use super::*;

pub(super) enum Command {
    Save,
    Commit,
    CommitWith(String),
    Find,
    Refresh,
    Plugin(usize, String),
}

fn repository(path: &Path) -> Option<String> {
    let file = path.canonicalize().ok()?;
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(file.parent()?)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()?;
    let root = String::from_utf8(output.stdout).ok()?;
    (output.status.success() && !root.trim().is_empty()).then(|| root.trim().to_owned())
}

impl Viewer {
    fn file(&self) -> Option<PathBuf> {
        if self.show_issues {
            return None;
        }
        let entry = self.current().filter(|entry| !entry.database_row)?;
        entry.sources.first().map(PathBuf::from)
    }

    pub(super) fn sync_editor(&mut self, cx: &mut Context<Self>) {
        let path = self.file().filter(|_| self.neovim);
        if path == self.editing {
            return;
        }
        self.close_chat(cx);
        self.editing = None;
        self.repository = None;
        let body = self.current().map(|entry| entry.body.clone());
        if let Some((path, body)) = path.zip(body) {
            let failure = self.editor.update(cx, |editor, cx| {
                editor.open(&path, &body, cx);
                editor.error.clone()
            });
            if let Some(failure) = failure {
                self.neovim = false;
                self.link_status = Some(failure);
            } else {
                self.repository = repository(&path);
                self.editing = Some(path);
            }
        }
        cx.notify();
    }

    pub(super) fn editor_exited(&mut self, early: bool, cx: &mut Context<Self>) {
        self.editing = None;
        if early {
            self.neovim = false;
            self.link_status = Some("Neovim keeps exiting, so files are read-only.".into());
        }
        self.sync_editor(cx);
    }

    pub(super) fn editor_status(&self, cx: &Context<Self>) -> Option<Div> {
        let status = self
            .editing
            .as_ref()
            .and_then(|_| self.editor.read(cx).status())?;
        let bar = div()
            .flex()
            .px_4()
            .py_2()
            .bg(rgb(INDEX))
            .text_sm()
            .font_family("Menlo");
        Some(match status {
            Status::CommandLine { before, after } => bar
                .child(before)
                .child(div().w(px(2.)).flex_none().bg(rgb(FOCUS)))
                .child(after),
            Status::Message(text) => bar.child(text),
        })
    }

    pub(super) fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(window, cx);
        }
        let mut commands = vec![];
        let mut items = vec![];
        let mut add = |command: Command, title: &str, hint: &str| {
            commands.push(command);
            items.push(palette::Item {
                title: title.to_owned(),
                hint: hint.to_owned(),
            });
        };
        if self.editing.is_some() {
            add(Command::Save, "Save", "⌘S");
        }
        if self.repository.is_some() {
            add(Command::Commit, "Commit", "");
        }
        for (index, plugin) in self.plugins.iter().enumerate() {
            for command in &plugin.commands {
                let fits = match command.when {
                    When::Always => true,
                    When::File => self.editing.is_some(),
                    When::Git => self.repository.is_some(),
                };
                if fits {
                    add(
                        Command::Plugin(index, command.id.clone()),
                        &command.title,
                        &plugin.name,
                    );
                }
            }
        }
        add(Command::Find, "Find", "⌘F");
        add(Command::Refresh, "Refresh", "⌘R");
        let palette = cx.new(|cx| Palette::new(items, window, cx));
        self.show_palette(palette, commands, window, cx);
    }

    fn ask_for_commit_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.read(cx).modified() {
            self.link_status = Some("Save the file before you commit it.".into());
            return cx.notify();
        }
        let palette = cx.new(|cx| Palette::asking("Commit message", window, cx));
        self.show_palette(palette, vec![], window, cx);
    }

    fn show_palette(
        &mut self,
        palette: Entity<Palette>,
        commands: Vec<Command>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = window.focused(cx);
        let subscription = cx.subscribe_in(
            &palette,
            window,
            |this, _, event: &PaletteEvent, window, cx| {
                let command = match event {
                    PaletteEvent::Chosen(index) => this
                        .palette
                        .as_mut()
                        .map(|opened| opened.commands.swap_remove(*index)),
                    PaletteEvent::Entered(message) => Some(Command::CommitWith(message.clone())),
                    PaletteEvent::Dismissed => None,
                };
                this.close_palette(window, cx);
                if let Some(command) = command {
                    this.run(command, window, cx);
                }
            },
        );
        self.palette = Some(OpenedPalette {
            palette,
            commands,
            focused_before: focused,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(opened) = self.palette.take() {
            opened
                .focused_before
                .unwrap_or_else(|| self.focus.clone())
                .focus(window);
        }
        cx.notify();
    }

    fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Save => self.editor.read(cx).save(),
            Command::Commit => self.ask_for_commit_message(window, cx),
            Command::CommitWith(message) => self.commit(message, cx),
            Command::Find => self.query.update(cx, |query, cx| query.focus(window, cx)),
            Command::Refresh => self.reload(cx),
            Command::Plugin(index, id) => {
                let file = self.editing.as_ref().map(|path| FileContext {
                    path: path.to_string_lossy().into_owned(),
                    repo: self.repository.clone(),
                    nvim: self
                        .editor
                        .read(cx)
                        .socket()
                        .map(|socket| socket.to_string_lossy().into_owned()),
                });
                let request = Request::Command {
                    id: &id,
                    file: file.as_ref(),
                };
                self.send(index, &request, cx);
            }
        }
    }

    fn commit(&mut self, message: String, cx: &mut Context<Self>) {
        let Some((file, repository)) = self.editing.clone().zip(self.repository.clone()) else {
            return;
        };
        let committing = cx
            .background_executor()
            .spawn(async move { commit::commit(&file, Path::new(&repository), &message) });
        cx.spawn(async move |this, cx| {
            let (Ok(outcome) | Err(outcome)) = committing.await;
            let _ = this.update(cx, |this, cx| {
                this.link_status = Some(outcome);
                cx.notify();
            });
        })
        .detach();
    }

    fn send(&mut self, index: usize, request: &Request, cx: &mut Context<Self>) {
        if let Err(problem) = self.plugins[index].send(index, request, &self.plugin_events) {
            self.link_status = Some(problem);
            cx.notify();
        }
    }

    fn close_chat(&mut self, cx: &mut Context<Self>) {
        if let Some((index, ..)) = self.chat.take() {
            self.send(index, &Request::FileClosed, cx);
            cx.notify();
        }
    }

    pub(super) fn plugin_event(
        &mut self,
        index: usize,
        event: Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat = self
            .chat
            .as_ref()
            .filter(|(owner, ..)| *owner == index)
            .map(|(_, chat, _)| chat.clone());
        match event {
            Event::ChatOpen {
                title,
                agents,
                agent,
            } => {
                let chat = cx.new(|cx| Chat::new(title, agents, agent, window, cx));
                let subscription =
                    cx.subscribe(&chat, move |this, _, event: &ChatEvent, cx| match event {
                        ChatEvent::Send(text) => this.send(index, &Request::Chat { text }, cx),
                        ChatEvent::Agent(id) => this.send(index, &Request::Agent { id }, cx),
                        ChatEvent::Stop => this.send(index, &Request::Stop, cx),
                        ChatEvent::Close => this.close_chat(cx),
                    });
                chat.update(cx, |chat, cx| chat.focus(window, cx));
                self.chat = Some((index, chat, subscription));
            }
            Event::ChatMessage { role, text } => {
                if let Some(chat) = chat {
                    chat.update(cx, |chat, cx| chat.push(role, text, cx));
                }
            }
            Event::ChatBusy { busy } => {
                if let Some(chat) = chat {
                    chat.update(cx, |chat, cx| chat.set_busy(busy, cx));
                }
            }
            Event::ChatClosed => {
                if chat.is_some() {
                    self.chat = None;
                }
            }
            Event::Notice { text } => self.link_status = Some(text),
            Event::Exited => {
                self.plugins[index].stop();
                if chat.is_some() {
                    self.chat = None;
                }
            }
        }
        cx.notify();
    }

    pub(super) fn confirm_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let unsaved = self.editor.read(cx).unsaved_files(cx);
        cx.spawn_in(window, async move |_, cx| {
            let files = unsaved.await;
            if !files.is_empty() {
                let Ok(answer) = cx.update(|window, cx| {
                    window.prompt(
                        PromptLevel::Warning,
                        "Quit and lose the unsaved edits?",
                        Some(&files.join("\n")),
                        &["Cancel", "Quit"],
                        cx,
                    )
                }) else {
                    return;
                };
                if answer.await != Ok(1) {
                    return;
                }
            }
            let _ = cx.update(|_, cx| cx.quit());
        })
        .detach();
    }
}
