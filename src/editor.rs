mod grid;
mod keys;

use futures::{StreamExt, channel::mpsc};
use gpui::{prelude::*, *};
use grid::{CursorShape, Grid, Highlight};
use nvim_rpc::{Client, RpcValue as Value};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    rc::Rc,
    sync::Arc,
};

const FONT_SIZE: f32 = 13.;
const LINE_HEIGHT: f32 = 19.;
const OPEN_FILE: &str = "vim.cmd.edit(vim.fn.fnameescape(...))";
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

actions!(editor, [Tab, BackTab]);

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", Tab, Some("Editor")),
        KeyBinding::new("shift-tab", BackTab, Some("Editor")),
    ]);
}

pub enum EditorEvent {
    Exited,
}

impl EventEmitter<EditorEvent> for Editor {}

struct Session {
    client: Client,
    process: Child,
    socket: PathBuf,
    _redraws: Task<()>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = std::fs::remove_file(&self.socket);
    }
}

pub struct Editor {
    session: Option<Session>,
    grid: Arc<Grid>,
    pending: Grid,
    pub focus: FocusHandle,
    size: Rc<Cell<(usize, usize)>>,
    origin: Rc<Cell<Point<Pixels>>>,
    cell_width: Pixels,
    scrolled: f32,
    pub error: Option<String>,
    path: Option<PathBuf>,
}

impl Editor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            session: None,
            grid: Arc::default(),
            pending: Grid::default(),
            focus: cx.focus_handle(),
            size: Rc::new(Cell::new((80, 24))),
            origin: Rc::default(),
            cell_width: px(8.),
            scrolled: 0.,
            error: None,
            path: None,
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

    pub fn open(&mut self, path: &Path, cx: &mut Context<Self>) {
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
        if let Some(session) = &self.session {
            session.client.notify(
                "nvim_exec_lua",
                vec![
                    OPEN_FILE.into(),
                    Value::Array(vec![path.to_string_lossy().as_ref().into()]),
                ],
            );
        }
        cx.notify();
    }

    pub fn save(&self) {
        if let (Some(session), Some(path)) = (&self.session, &self.path) {
            session.client.notify(
                "nvim_exec_lua",
                vec![
                    WRITE_FILE.into(),
                    Value::Array(vec![path.to_string_lossy().as_ref().into()]),
                ],
            );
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

    fn start(&mut self, cx: &mut Context<Self>) -> std::io::Result<()> {
        let socket = std::env::temp_dir().join(format!("memento-nvim-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&socket);
        let mut process = Command::new("nvim")
            .arg("--embed")
            .arg("--listen")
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
                if notification.method == "redraw" {
                    let _ = sender.unbounded_send(notification.params);
                }
            },
        );
        let (columns, rows) = self.size.get();
        let mut options = vec![
            (Value::from("rgb"), Value::from(true)),
            (Value::from("ext_linegrid"), Value::from(true)),
        ];
        options.shrink_to_fit();
        client.notify(
            "nvim_ui_attach",
            vec![
                (columns as i64).into(),
                (rows as i64).into(),
                Value::Map(options),
            ],
        );
        let redraws = cx.spawn(async move |this, cx| {
            while let Some(events) = receiver.next().await {
                let Ok(()) = this.update(cx, |this, cx| {
                    if this.pending.apply(&events) {
                        this.grid = Arc::new(this.pending.clone());
                        cx.notify();
                    }
                }) else {
                    return;
                };
            }
            let _ = this.update(cx, |this, cx| {
                this.session = None;
                this.path = None;
                this.pending = Grid::default();
                this.grid = Arc::default();
                cx.emit(EditorEvent::Exited);
                cx.notify();
            });
        });
        self.session = Some(Session {
            client,
            process,
            socket,
            _redraws: redraws,
        });
        Ok(())
    }

    fn input(&self, keys: String) {
        if let Some(session) = &self.session {
            session.client.notify("nvim_input", vec![keys.into()]);
        }
    }

    fn fit(&mut self, bounds: Bounds<Pixels>) {
        self.origin.set(bounds.origin);
        let columns = ((bounds.size.width / self.cell_width).floor() as usize).max(20);
        let rows = ((bounds.size.height / px(LINE_HEIGHT)).floor() as usize).max(5);
        if self.size.get() != (columns, rows) {
            self.size.set((columns, rows));
            if let Some(session) = &self.session {
                session.client.notify(
                    "nvim_ui_try_resize",
                    vec![(columns as i64).into(), (rows as i64).into()],
                );
            }
        }
    }

    fn mouse(&self, button: &str, action: &str, position: Point<Pixels>, modifiers: Modifiers) {
        let Some(session) = &self.session else { return };
        let origin = self.origin.get();
        let column = ((position.x - origin.x) / self.cell_width).floor().max(0.) as i64;
        let row = ((position.y - origin.y) / px(LINE_HEIGHT)).floor().max(0.) as i64;
        let mut flags = String::new();
        if modifiers.shift {
            flags.push('S');
        }
        if modifiers.control {
            flags.push('C');
        }
        if modifiers.alt {
            flags.push('A');
        }
        session.client.notify(
            "nvim_input_mouse",
            vec![
                button.into(),
                action.into(),
                flags.into(),
                0.into(),
                row.into(),
                column.into(),
            ],
        );
    }
}

fn cell_font(highlight: &Highlight) -> Font {
    Font {
        family: "Menlo".into(),
        weight: if highlight.bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        },
        style: if highlight.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
        ..gpui::font("Menlo")
    }
}

struct Colors {
    foreground: Hsla,
    background: Hsla,
    special: Hsla,
}

fn colors(grid: &Grid, highlight: &Highlight) -> Colors {
    let mut foreground = highlight.foreground.unwrap_or(grid.foreground);
    let mut background = highlight.background.unwrap_or(grid.background);
    if highlight.reverse {
        std::mem::swap(&mut foreground, &mut background);
    }
    Colors {
        foreground: rgb(foreground).into(),
        background: rgb(background).into(),
        special: rgb(highlight.special.unwrap_or(foreground)).into(),
    }
}

fn paint_grid(
    grid: &Grid,
    origin: Point<Pixels>,
    cell_width: Pixels,
    focused: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let line_height = px(LINE_HEIGHT);
    let font_size = px(FONT_SIZE);
    let plain = Highlight::default();
    for row in 0..grid.rows {
        let y = origin.y + line_height * row as f32;
        let cells = grid.row(row);
        let mut column = 0;
        while column < cells.len() {
            let id = cells[column].highlight;
            let start = column;
            let mut text = String::new();
            while column < cells.len() && cells[column].highlight == id {
                text.push_str(&cells[column].text);
                column += 1;
            }
            let highlight = grid.highlights.get(&id).unwrap_or(&plain);
            let colors = colors(grid, highlight);
            let x = origin.x + cell_width * start as f32;
            let width = cell_width * (column - start) as f32;
            window.paint_quad(fill(
                Bounds::new(point(x, y), size(width, line_height)),
                colors.background,
            ));
            if text.trim().is_empty() && !highlight.underline && !highlight.undercurl {
                continue;
            }
            let run = TextRun {
                len: text.len(),
                font: cell_font(highlight),
                color: colors.foreground,
                background_color: None,
                underline: (highlight.underline || highlight.undercurl).then(|| UnderlineStyle {
                    thickness: px(1.),
                    color: Some(colors.special),
                    wavy: highlight.undercurl,
                }),
                strikethrough: highlight.strikethrough.then(|| StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(colors.foreground),
                }),
            };
            let line = window
                .text_system()
                .shape_line(text.into(), font_size, &[run], None);
            let _ = line.paint(point(x, y), line_height, window, cx);
        }
    }
    paint_cursor(grid, origin, cell_width, focused, window, cx);
}

fn paint_cursor(
    grid: &Grid,
    origin: Point<Pixels>,
    cell_width: Pixels,
    focused: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let (row, column) = grid.cursor;
    let Some(cell) = grid.cell(row, column) else {
        return;
    };
    let line_height = px(LINE_HEIGHT);
    let corner = point(
        origin.x + cell_width * column as f32,
        origin.y + line_height * row as f32,
    );
    let highlight = grid
        .highlights
        .get(&cell.highlight)
        .copied()
        .unwrap_or_default();
    let colors = colors(grid, &highlight);
    let cell_bounds = Bounds::new(corner, size(cell_width, line_height));
    if !focused {
        window.paint_quad(outline(cell_bounds, colors.foreground, BorderStyle::Solid));
        return;
    }
    match grid.cursor_shape() {
        CursorShape::Block => {
            window.paint_quad(fill(cell_bounds, colors.foreground));
            let run = TextRun {
                len: cell.text.len(),
                font: cell_font(&highlight),
                color: colors.background,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window.text_system().shape_line(
                cell.text.clone().into(),
                px(FONT_SIZE),
                &[run],
                None,
            );
            let _ = line.paint(corner, line_height, window, cx);
        }
        CursorShape::Vertical(percentage) => window.paint_quad(fill(
            Bounds::new(
                corner,
                size(cell_width * (percentage as f32 / 100.), line_height),
            ),
            colors.foreground,
        )),
        CursorShape::Horizontal(percentage) => {
            let height = line_height * (percentage as f32 / 100.);
            window.paint_quad(fill(
                Bounds::new(
                    point(corner.x, corner.y + line_height - height),
                    size(cell_width, height),
                ),
                colors.foreground,
            ))
        }
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let font_id = window.text_system().resolve_font(&gpui::font("Menlo"));
        if let Ok(advance) = window.text_system().advance(font_id, px(FONT_SIZE), 'm') {
            self.cell_width = advance.width;
        }
        let grid = self.grid.clone();
        let cell_width = self.cell_width;
        let focused = self.focus.is_focused(window);
        let editor = cx.entity();
        let background = rgb(grid.background);
        div()
            .id("editor")
            .key_context("Editor")
            .track_focus(&self.focus)
            .size_full()
            .bg(background)
            .overflow_hidden()
            .on_action(cx.listener(|this, _: &Tab, _, _| this.input("<Tab>".into())))
            .on_action(cx.listener(|this, _: &BackTab, _, _| this.input("<S-Tab>".into())))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if let Some(keys) = keys::translate(&event.keystroke) {
                    this.input(keys);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.focus.focus(window);
                    this.mouse("left", "press", event.position, event.modifiers);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, _| {
                if event.pressed_button == Some(MouseButton::Left) {
                    this.mouse("left", "drag", event.position, event.modifiers);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, _| {
                    this.mouse("left", "release", event.position, event.modifiers);
                }),
            )
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, _| {
                this.scrolled += match event.delta {
                    ScrollDelta::Lines(lines) => lines.y,
                    ScrollDelta::Pixels(pixels) => pixels.y / px(LINE_HEIGHT),
                };
                let lines = this.scrolled.trunc();
                this.scrolled -= lines;
                let direction = if lines > 0. { "up" } else { "down" };
                for _ in 0..(lines.abs() as usize).min(10) {
                    this.mouse("wheel", direction, event.position, event.modifiers);
                }
            }))
            .child(
                canvas(
                    move |bounds, _, cx| {
                        editor.update(cx, |editor, _| editor.fit(bounds));
                        bounds
                    },
                    move |_, bounds, window, cx| {
                        paint_grid(&grid, bounds.origin, cell_width, focused, window, cx)
                    },
                )
                .size_full(),
            )
    }
}
