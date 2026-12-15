use super::*;

pub(super) enum Command {
    Save,
    Read,
    Edit,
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
        let path = self.file().filter(|_| self.neovim && !self.reading);
        if path == self.editing {
            return;
        }
        self.close_chat(cx);
        self.editing = None;
        self.repository = None;
        if let Some(path) = path {
            let failure = self.editor.update(cx, |editor, cx| {
                editor.open(&path, cx);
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

    pub(super) fn editing_area(&self, cx: &Context<Self>) -> Div {
        let entry = self.current();
        div()
            .min_w_0()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(0xd8dfe8))
                    .when(!self.linked_pages.is_empty(), |d| {
                        d.child(
                            div()
                                .id("back")
                                .flex_none()
                                .cursor_pointer()
                                .text_color(rgb(FOCUS))
                                .hover(|d| d.underline())
                                .on_click(cx.listener(|this, _, _, cx| this.back(cx)))
                                .child("‹ Back"),
                        )
                    })
                    .when_some(entry, |d, entry| {
                        d.child(
                            div()
                                .flex_none()
                                .font_weight(FontWeight::MEDIUM)
                                .child(entry.title.clone()),
                        )
                        .child(
                            div().min_w_0().flex().flex_col().children(
                                entry
                                    .sources
                                    .iter()
                                    .enumerate()
                                    .map(|(i, source)| self.source_row(i, source, cx)),
                            ),
                        )
                    }),
            )
            .child(div().min_h_0().flex_1().child(self.editor.clone()))
            .when_some(self.link_status.clone(), |d, message| {
                d.child(div().px_4().py_2().bg(rgb(INDEX)).text_sm().child(message))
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
        if self.editing.is_some() {
            add(Command::Read, "Read without editing", "");
        } else if self.reading && self.file().is_some() {
            add(Command::Edit, "Edit in Neovim", "");
        }
        add(Command::Find, "Find", "⌘F");
        add(Command::Refresh, "Refresh", "⌘R");
        let focused = window.focused(cx);
        let palette = cx.new(|cx| Palette::new(items, window, cx));
        let subscription = cx.subscribe_in(
            &palette,
            window,
            |this, _, event: &PaletteEvent, window, cx| {
                let chosen = match event {
                    PaletteEvent::Chosen(index) => Some(*index),
                    PaletteEvent::Dismissed => None,
                };
                let command = this
                    .palette
                    .as_mut()
                    .zip(chosen)
                    .map(|(opened, index)| opened.commands.swap_remove(index));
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
            Command::Read => {
                self.reading = true;
                self.sync_editor(cx);
            }
            Command::Edit => {
                self.reading = false;
                self.neovim = Editor::available();
                self.sync_editor(cx);
                if self.editing.is_some() {
                    self.editor.read(cx).focus.focus(window);
                }
            }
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
