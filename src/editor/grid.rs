use nvim_rpc::RpcValue as Value;
use std::collections::HashMap;

#[derive(Clone, Default)]
pub struct Cell {
    pub text: String,
    pub highlight: u64,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Highlight {
    pub foreground: Option<u32>,
    pub background: Option<u32>,
    pub special: Option<u32>,
    pub reverse: bool,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub undercurl: bool,
    pub strikethrough: bool,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum CursorShape {
    #[default]
    Block,
    Vertical(u8),
    Horizontal(u8),
}

#[derive(Clone)]
pub struct Grid {
    pub columns: usize,
    pub rows: usize,
    cells: Vec<Cell>,
    pub highlights: HashMap<u64, Highlight>,
    pub foreground: u32,
    pub background: u32,
    pub special: u32,
    pub cursor: (usize, usize),
    shapes: Vec<CursorShape>,
    mode: usize,
}

impl Default for Grid {
    fn default() -> Self {
        Self {
            columns: 0,
            rows: 0,
            cells: vec![],
            highlights: HashMap::new(),
            foreground: 0x192943,
            background: 0xfafbfd,
            special: 0xd0312d,
            cursor: (0, 0),
            shapes: vec![],
            mode: 0,
        }
    }
}

impl Grid {
    pub fn row(&self, row: usize) -> &[Cell] {
        &self.cells[row * self.columns..(row + 1) * self.columns]
    }

    pub fn cursor_shape(&self) -> CursorShape {
        self.shapes.get(self.mode).copied().unwrap_or_default()
    }

    pub fn cell(&self, row: usize, column: usize) -> Option<&Cell> {
        (row < self.rows && column < self.columns).then(|| &self.cells[row * self.columns + column])
    }

    pub fn apply(&mut self, events: &[Value]) -> bool {
        let mut flushed = false;
        for event in events {
            let Value::Array(event) = event else { continue };
            let Some(name) = event.first().and_then(Value::as_str) else {
                continue;
            };
            for args in &event[1..] {
                let Value::Array(args) = args else { continue };
                match name {
                    "grid_resize" => self.resize(int(args, 1), int(args, 2)),
                    "grid_clear" => self.cells.fill(blank()),
                    "grid_line" => self.line(args),
                    "grid_scroll" => self.scroll(args),
                    "grid_cursor_goto" => self.cursor = (int(args, 1), int(args, 2)),
                    "default_colors_set" => self.default_colors(args),
                    "hl_attr_define" => self.define_highlight(args),
                    "mode_info_set" => self.mode_info(args),
                    "mode_change" => self.mode = int(args, 1),
                    "flush" => flushed = true,
                    _ => {}
                }
            }
        }
        flushed
    }

    fn resize(&mut self, columns: usize, rows: usize) {
        let mut cells = vec![blank(); columns * rows];
        for row in 0..rows.min(self.rows) {
            for column in 0..columns.min(self.columns) {
                cells[row * columns + column] = self.cells[row * self.columns + column].clone();
            }
        }
        self.cells = cells;
        self.columns = columns;
        self.rows = rows;
    }

    fn line(&mut self, args: &[Value]) {
        let row = int(args, 1);
        let mut column = int(args, 2);
        let Some(Value::Array(cells)) = args.get(3) else {
            return;
        };
        if row >= self.rows {
            return;
        }
        let mut highlight = 0;
        for cell in cells {
            let Value::Array(cell) = cell else { continue };
            let text = cell.first().and_then(Value::as_str).unwrap_or(" ");
            if let Some(id) = cell.get(1).and_then(Value::as_u64) {
                highlight = id;
            }
            let repeat = cell.get(2).and_then(Value::as_u64).unwrap_or(1) as usize;
            for _ in 0..repeat {
                if column >= self.columns {
                    break;
                }
                self.cells[row * self.columns + column] = Cell {
                    text: text.to_owned(),
                    highlight,
                };
                column += 1;
            }
        }
    }

    fn scroll(&mut self, args: &[Value]) {
        let top = int(args, 1);
        let bottom = int(args, 2).min(self.rows);
        let left = int(args, 3);
        let right = int(args, 4).min(self.columns);
        let rows = args.get(5).and_then(Value::as_i64).unwrap_or(0);
        let columns = self.columns;
        let copy_row = |cells: &mut Vec<Cell>, from: usize, to: usize| {
            for column in left..right {
                cells[to * columns + column] = cells[from * columns + column].clone();
            }
        };
        if rows > 0 {
            let rows = rows as usize;
            for row in top..bottom.saturating_sub(rows) {
                copy_row(&mut self.cells, row + rows, row);
            }
        } else if rows < 0 {
            let rows = rows.unsigned_abs() as usize;
            for row in (top + rows..bottom).rev() {
                copy_row(&mut self.cells, row - rows, row);
            }
        }
    }

    fn default_colors(&mut self, args: &[Value]) {
        let color = |index: usize| {
            args.get(index)
                .and_then(Value::as_i64)
                .filter(|color| *color >= 0)
                .map(|color| color as u32)
        };
        if let Some(foreground) = color(0) {
            self.foreground = foreground;
        }
        if let Some(background) = color(1) {
            self.background = background;
        }
        if let Some(special) = color(2) {
            self.special = special;
        }
    }

    fn define_highlight(&mut self, args: &[Value]) {
        let id = args.first().and_then(Value::as_u64).unwrap_or(0);
        let mut highlight = Highlight::default();
        if let Some(Value::Map(attributes)) = args.get(1) {
            for (key, value) in attributes {
                let color = value.as_u64().map(|color| color as u32);
                let flag = value.as_bool().unwrap_or(false);
                match key.as_str().unwrap_or_default() {
                    "foreground" => highlight.foreground = color,
                    "background" => highlight.background = color,
                    "special" => highlight.special = color,
                    "reverse" => highlight.reverse = flag,
                    "bold" => highlight.bold = flag,
                    "italic" => highlight.italic = flag,
                    "underline" | "underdouble" | "underdotted" | "underdashed" => {
                        highlight.underline = flag
                    }
                    "undercurl" => highlight.undercurl = flag,
                    "strikethrough" => highlight.strikethrough = flag,
                    _ => {}
                }
            }
        }
        self.highlights.insert(id, highlight);
    }

    fn mode_info(&mut self, args: &[Value]) {
        let Some(Value::Array(modes)) = args.get(1) else {
            return;
        };
        self.shapes = modes
            .iter()
            .map(|mode| {
                let Value::Map(mode) = mode else {
                    return CursorShape::Block;
                };
                let field = |name: &str| {
                    mode.iter()
                        .find(|(key, _)| key.as_str() == Some(name))
                        .map(|(_, value)| value)
                };
                let percentage = field("cell_percentage")
                    .and_then(Value::as_u64)
                    .unwrap_or(25)
                    .clamp(1, 100) as u8;
                match field("cursor_shape").and_then(Value::as_str) {
                    Some("vertical") => CursorShape::Vertical(percentage),
                    Some("horizontal") => CursorShape::Horizontal(percentage),
                    _ => CursorShape::Block,
                }
            })
            .collect();
    }
}

fn blank() -> Cell {
    Cell {
        text: " ".into(),
        highlight: 0,
    }
}

fn int(args: &[Value], index: usize) -> usize {
    args.get(index).and_then(Value::as_u64).unwrap_or(0) as usize
}
