mod document;
mod keys;

use crate::links;
use document::{Document, Position};
use futures::{StreamExt, channel::mpsc};
use gpui::{prelude::*, *};
use nvim_rpc::{Client, Notification, RpcValue as Value};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    rc::Rc,
    time::{Duration, Instant},
};

const BACKEND: &str = include_str!("editor/backend.lua");
const HIDDEN_COLUMNS: i64 = 120;
const HIDDEN_ROWS: i64 = 40;
const EARLY_EXIT: Duration = Duration::from_secs(2);
const LINK: u32 = 0x285592;
const CURSOR: u32 = 0x285592;
const SELECTED: u32 = 0xb9d6ff;
const WRITE_FILE: &str = r#"
local wanted = vim.fn.fnamemodify(..., ':p')
for _, buffer in ipairs(vim.api.nvim_list_bufs()) do
  if vim.fn.fnamemodify(vim.api.nvim_buf_get_name(buffer), ':p') == wanted then
    vim.api.nvim_buf_call(buffer, function() vim.cmd.write() end)
  end
end
"#;

const UNSAVED_FILES: &str = r#"
local names = {}
for _, buffer in ipairs(vim.api.nvim_list_bufs()) do
  if vim.bo[buffer].modified and vim.bo[buffer].buftype == '' then
    table.insert(names, vim.api.nvim_buf_get_name(buffer))
  end
end
return names
"#;

actions!(editor, [Tab, BackTab, Copy, Paste, SelectAll, Undo, Redo]);

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", Tab, Some("Editor")),
        KeyBinding::new("shift-tab", BackTab, Some("Editor")),
        KeyBinding::new("cmd-c", Copy, Some("Editor")),
        KeyBinding::new("cmd-v", Paste, Some("Editor")),
        KeyBinding::new("cmd-a", SelectAll, Some("Editor")),
        KeyBinding::new("cmd-z", Undo, Some("Editor")),
        KeyBinding::new("cmd-shift-z", Redo, Some("Editor")),
    ]);
}

pub enum EditorEvent {
    Exited { early: bool },
    Follow(String),
    LinkMenu(String, Point<Pixels>),
}

impl EventEmitter<EditorEvent> for Editor {}

pub enum Status {
    CommandLine { before: String, after: String },
    Message(String),
}

struct CommandLine {
    prefix: String,
    text: String,
    cursor: usize,
}

struct Session {
    client: Client,
    process: Child,
    socket: PathBuf,
    started: Instant,
    _notifications: Task<()>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = std::fs::remove_file(&self.socket);
    }
}

pub struct Editor {
    session: Option<Session>,
    pub focus: FocusHandle,
    page: ScrollHandle,
    pub error: Option<String>,
    path: Option<PathBuf>,
    document: Document,
    opening: Option<i64>,
    opened: i64,
    buffer: Option<i64>,
    cursor: Position,
    anchor: Position,
    mode: String,
    modified: bool,
    command_line: Option<CommandLine>,
    message: Option<String>,
    reveal_cursor: Rc<Cell<bool>>,
    pressed: Option<usize>,
    dragged: bool,
    over_link: bool,
}

fn chunks_text(chunks: Option<&Value>) -> String {
    let Some(Value::Array(chunks)) = chunks else {
        return String::new();
    };
    chunks
        .iter()
        .filter_map(|chunk| chunk.as_array()?.get(1)?.as_str())
        .collect()
}

fn lines(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(lines)) => lines
            .iter()
            .map(|line| match line {
                Value::String(text) => String::from_utf8_lossy(text.as_bytes()).into_owned(),
                _ => String::new(),
            })
            .collect(),
        _ => vec![],
    }
}

fn number(value: Option<&Value>) -> usize {
    value.and_then(Value::as_u64).unwrap_or(0) as usize
}

impl Editor {
    pub fn new(page: ScrollHandle, cx: &mut Context<Self>) -> Self {
        Self {
            session: None,
            focus: cx.focus_handle(),
            page,
            error: None,
            path: None,
            document: Document::new(""),
            opening: None,
            opened: 0,
            buffer: None,
            cursor: (0, 0),
            anchor: (0, 0),
            mode: "n".into(),
            modified: false,
            command_line: None,
            message: None,
            reveal_cursor: Rc::default(),
            pressed: None,
            dragged: false,
            over_link: false,
        }
    }

    pub fn available() -> bool {
        Command::new("nvim")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    pub fn socket(&self) -> Option<&Path> {
        self.session
            .as_ref()
            .map(|session| session.socket.as_path())
    }

    pub fn modified(&self) -> bool {
        self.modified
    }

    pub fn mode_label(&self) -> Option<&'static str> {
        Some(match self.mode.chars().next()? {
            'i' => "Insert",
            'R' => "Replace",
            'v' | 's' => "Visual",
            'V' | 'S' => "Visual line",
            '\u{16}' | '\u{13}' => "Visual block",
            _ => return None,
        })
    }

    pub fn status(&self) -> Option<Status> {
        if let Some(line) = &self.command_line {
            let shown = format!("{}{}", line.prefix, line.text);
            let at = shown.floor_char_boundary((line.prefix.len() + line.cursor).min(shown.len()));
            return Some(Status::CommandLine {
                before: shown[..at].to_owned(),
                after: shown[at..].to_owned(),
            });
        }
        self.message.clone().map(Status::Message)
    }

    pub fn open(&mut self, path: &Path, body: &str, cx: &mut Context<Self>) {
        if self.path.as_deref() == Some(path) && self.session.is_some() {
            return;
        }
        if self.session.is_none()
            && let Err(error) = self.start(cx)
        {
            self.error = Some(format!("Could not start Neovim: {error}"));
            cx.notify();
            return;
        }
        self.error = None;
        self.path = Some(path.to_owned());
        self.document = Document::new(body);
        self.opened += 1;
        self.opening = Some(self.opened);
        self.buffer = None;
        self.cursor = (0, 0);
        self.anchor = (0, 0);
        self.mode = "n".into();
        self.modified = false;
        self.command_line = None;
        self.message = None;
        self.pressed = None;
        self.over_link = false;
        self.lua(
            "memento.open(...)",
            vec![self.opened.into(), path.to_string_lossy().as_ref().into()],
        );
        cx.notify();
    }

    pub fn save(&self) {
        if let Some(path) = &self.path {
            self.lua(WRITE_FILE, vec![path.to_string_lossy().as_ref().into()]);
        }
    }

    pub fn unsaved_files(&self, cx: &App) -> Task<Vec<String>> {
        let client = self.session.as_ref().map(|session| session.client.clone());
        cx.background_executor().spawn(async move {
            let Some(Ok(Value::Array(names))) =
                client.map(|client| client.exec_lua(UNSAVED_FILES, vec![]))
            else {
                return vec![];
            };
            names
                .iter()
                .filter_map(|name| name.as_str().map(str::to_owned))
                .collect()
        })
    }

    pub fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if event.keystroke.modifiers.platform {
            return false;
        }
        let Some(keys) = keys::translate(&event.keystroke) else {
            return false;
        };
        if self.message.take().is_some() {
            cx.notify();
        }
        self.input(&keys);
        true
    }

    fn start(&mut self, cx: &mut Context<Self>) -> std::io::Result<()> {
        let socket = std::env::temp_dir().join(format!("memento-nvim-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&socket);
        let mut process = Command::new("nvim")
            .args(["--embed", "--clean", "--listen"])
            .arg(&socket)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let (sender, mut receiver) = mpsc::unbounded();
        let client = Client::new(
            process.stdout.take().expect("piped stdout"),
            process.stdin.take().expect("piped stdin"),
            move |notification| {
                let _ = sender.unbounded_send(notification);
            },
        );
        client.notify(
            "nvim_ui_attach",
            vec![
                HIDDEN_COLUMNS.into(),
                HIDDEN_ROWS.into(),
                Value::Map(vec![
                    ("rgb".into(), true.into()),
                    ("ext_linegrid".into(), true.into()),
                    ("ext_messages".into(), true.into()),
                ]),
            ],
        );
        client.notify("nvim_exec_lua", vec![BACKEND.into(), Value::Array(vec![])]);
        let notifications = cx.spawn(async move |this, cx| {
            while let Some(first) = receiver.next().await {
                let mut batch = vec![first];
                while let Ok(next) = receiver.try_recv() {
                    batch.push(next);
                }
                let Ok(()) = this.update(cx, |this, cx| {
                    let mut text_changed = false;
                    for notification in &batch {
                        text_changed |= this.apply(notification);
                    }
                    if text_changed {
                        this.document.join();
                    }
                    cx.notify();
                }) else {
                    return;
                };
            }
            let _ = this.update(cx, |this, cx| {
                let early = this
                    .session
                    .take()
                    .is_some_and(|session| session.started.elapsed() < EARLY_EXIT);
                this.path = None;
                this.buffer = None;
                cx.emit(EditorEvent::Exited { early });
                cx.notify();
            });
        });
        self.session = Some(Session {
            client,
            process,
            socket,
            started: Instant::now(),
            _notifications: notifications,
        });
        Ok(())
    }

    fn apply(&mut self, notification: &Notification) -> bool {
        let params = &notification.params;
        let shown = self.opening.is_none() && params.first().and_then(Value::as_i64) == self.buffer;
        match notification.method.as_str() {
            "redraw" => self.redraw(params),
            "memento_opened" => {
                if params.first().and_then(Value::as_i64) == self.opening {
                    self.opening = None;
                }
            }
            "memento_buffer" if self.opening.is_none() => {
                self.buffer = params.first().and_then(Value::as_i64);
                self.document.replace(lines(params.get(1)));
                return true;
            }
            "memento_lines" if shown => {
                self.document.splice(
                    number(params.get(1)),
                    number(params.get(2)),
                    lines(params.get(3)),
                );
                return true;
            }
            "memento_cursor" if shown => {
                self.cursor = (number(params.get(1)), number(params.get(2)));
                self.mode = params
                    .get(3)
                    .and_then(Value::as_str)
                    .unwrap_or("n")
                    .to_owned();
                self.anchor = (number(params.get(4)), number(params.get(5)));
                self.modified = params.get(6).and_then(Value::as_bool).unwrap_or(false);
                self.reveal_cursor.set(true);
            }
            _ => {}
        }
        false
    }

    fn redraw(&mut self, updates: &[Value]) {
        for update in updates {
            let Value::Array(update) = update else {
                continue;
            };
            let Some(name) = update.first().and_then(Value::as_str) else {
                continue;
            };
            for arguments in update[1..].iter().filter_map(Value::as_array) {
                match name {
                    "cmdline_show" => {
                        self.command_line = Some(CommandLine {
                            prefix: [arguments.get(2), arguments.get(3)]
                                .into_iter()
                                .filter_map(|part| part?.as_str())
                                .collect(),
                            text: chunks_text(arguments.first()),
                            cursor: number(arguments.get(1)),
                        });
                    }
                    "cmdline_pos" => {
                        if let Some(line) = &mut self.command_line {
                            line.cursor = number(arguments.first());
                        }
                    }
                    "cmdline_hide" => self.command_line = None,
                    "msg_show" => self.show_message(arguments),
                    "msg_clear" => self.message = None,
                    _ => {}
                }
            }
        }
    }

    fn show_message(&mut self, arguments: &[Value]) {
        if arguments.first().and_then(Value::as_str) == Some("return_prompt") {
            return self.input("<CR>");
        }
        let text = chunks_text(arguments.get(1));
        if text.trim().is_empty() {
            return;
        }
        let replaces = arguments.get(2).and_then(Value::as_bool).unwrap_or(false);
        self.message = Some(match self.message.take() {
            Some(earlier) if !replaces => format!("{earlier}\n{text}"),
            _ => text,
        });
    }

    fn input(&self, keys: &str) {
        if let Some(session) = &self.session {
            session.client.notify("nvim_input", vec![keys.into()]);
        }
    }

    fn lua(&self, code: &str, arguments: Vec<Value>) {
        if let Some(session) = &self.session {
            session
                .client
                .notify("nvim_exec_lua", vec![code.into(), Value::Array(arguments)]);
        }
    }

    fn selection(&self) -> Vec<std::ops::Range<usize>> {
        self.document
            .selection(&self.mode, self.cursor, self.anchor)
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.document.excerpt(&self.selection()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let pasted = cx.read_from_clipboard().and_then(|item| item.text());
        if let (Some(text), Some(session)) = (pasted, &self.session) {
            session.client.notify(
                "nvim_paste",
                vec![text.as_str().into(), true.into(), (-1).into()],
            );
        }
    }

    fn hit(&self, layout: &TextLayout, position: Point<Pixels>) -> (usize, bool) {
        let (at, inside) = match layout.index_for_position(position) {
            Ok(index) => (index, true),
            Err(index) => (index, false),
        };
        let text = &self.document.text;
        (text.floor_char_boundary(at.min(text.len())), inside)
    }

    fn link_at(&self, layout: &TextLayout, position: Point<Pixels>) -> Option<String> {
        let (at, inside) = self.hit(layout, position);
        links::at(&self.document.links, at, inside).map(str::to_owned)
    }

    fn press(&mut self, at: usize, clicks: usize) {
        self.pressed = Some(at);
        self.dragged = false;
        let (line, column) = self.document.position(at);
        self.lua(
            "memento.click(...)",
            vec![line.into(), column.into(), clicks.into()],
        );
    }

    fn drag(&mut self, at: usize) {
        let Some(pressed) = self.pressed else { return };
        if at == pressed && !self.dragged {
            return;
        }
        self.dragged = true;
        let (anchor, head) = if at > pressed {
            (pressed, self.document.before(at))
        } else {
            (self.document.before(pressed), at)
        };
        let (anchor_line, anchor_column) = self.document.position(anchor);
        let (line, column) = self.document.position(head);
        self.lua(
            "memento.drag(...)",
            vec![
                anchor_line.into(),
                anchor_column.into(),
                line.into(),
                column.into(),
            ],
        );
    }

    fn cursor_quad(&self, layout: &TextLayout, focused: bool) -> PaintQuad {
        let offset = self.document.offset(self.cursor);
        let origin = layout
            .position_for_index(offset)
            .unwrap_or(layout.bounds().origin);
        let height = layout.line_height();
        let width = layout
            .position_for_index(self.document.after(offset))
            .filter(|next| next.y == origin.y && next.x > origin.x)
            .map_or(px(8.), |next| next.x - origin.x);
        let color: Hsla = rgb(CURSOR).into();
        if !focused {
            return outline(
                Bounds::new(origin, size(width, height)),
                color,
                BorderStyle::Solid,
            );
        }
        if self.mode.starts_with('i') {
            return fill(Bounds::new(origin, size(px(2.), height)), color);
        }
        fill(
            Bounds::new(origin, size(width, height)),
            color.opacity(0.35),
        )
    }

    fn scroll_to(&self, cursor: Bounds<Pixels>) -> bool {
        let view = self.page.bounds();
        let margin = cursor.size.height;
        let mut offset = self.page.offset();
        if self.cursor.0 == 0 {
            offset.y = px(0.);
        } else if cursor.top() < view.top() + margin {
            offset.y += view.top() + margin - cursor.top();
        } else if cursor.bottom() > view.bottom() - margin {
            offset.y -= cursor.bottom() - (view.bottom() - margin);
        }
        offset.y = offset.y.min(px(0.));
        if offset == self.page.offset() {
            return false;
        }
        self.page.set_offset(offset);
        true
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let link_style = HighlightStyle {
            color: Some(rgb(LINK).into()),
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                ..Default::default()
            }),
            ..Default::default()
        };
        let selection_style = HighlightStyle {
            background_color: Some(rgb(SELECTED).into()),
            ..Default::default()
        };
        let text = StyledText::new(SharedString::new(self.document.text.clone())).with_highlights(
            combine_highlights(
                self.document
                    .links
                    .iter()
                    .map(|link| (link.span.clone(), link_style)),
                self.selection()
                    .into_iter()
                    .map(|range| (range, selection_style)),
            ),
        );
        let layout = text.layout().clone();
        let down = layout.clone();
        let menu = layout.clone();
        let moving = layout.clone();
        let up = layout.clone();
        let focused = self.focus.is_focused(window);
        let reveal_cursor = self.reveal_cursor.clone();
        let editor = cx.entity();
        div()
            .id("editor")
            .key_context("Editor")
            .track_focus(&self.focus)
            .relative()
            .min_h(px(24.))
            .cursor(if self.over_link {
                CursorStyle::PointingHand
            } else {
                CursorStyle::IBeam
            })
            .on_action(cx.listener(|this, _: &Tab, _, _| this.input("<Tab>")))
            .on_action(cx.listener(|this, _: &BackTab, _, _| this.input("<S-Tab>")))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &Paste, _, cx| this.paste(cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, _| this.input("<Esc>ggVG")))
            .on_action(cx.listener(|this, _: &Undo, _, _| this.input("<Cmd>undo<CR>")))
            .on_action(cx.listener(|this, _: &Redo, _, _| this.input("<Cmd>redo<CR>")))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.key_down(event, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.focus.focus(window);
                    let (at, _) = this.hit(&down, event.position);
                    this.press(at, event.click_count);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if let Some(target) = this.link_at(&menu, event.position) {
                        cx.emit(EditorEvent::LinkMenu(target, event.position));
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if event.dragging() {
                    let (at, _) = this.hit(&moving, event.position);
                    this.drag(at);
                }
                let over_link =
                    !event.dragging() && this.link_at(&moving, event.position).is_some();
                if this.over_link != over_link {
                    this.over_link = over_link;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseUpEvent, _, cx| {
                    let clicked = this.pressed.take().is_some() && !this.dragged;
                    if clicked
                        && event.click_count == 1
                        && let Some(target) = this.link_at(&up, event.position)
                    {
                        cx.emit(EditorEvent::Follow(target));
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.pressed = None),
            )
            .child(text)
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| {
                        let editor = editor.read(cx);
                        let cursor = editor.cursor_quad(&layout, focused);
                        if reveal_cursor.take() && editor.scroll_to(cursor.bounds) {
                            window.refresh();
                        }
                        window.paint_quad(cursor);
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}
