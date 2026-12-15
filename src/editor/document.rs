use crate::links::{self, Link};
use std::{ops::Range, sync::Arc};

pub type Position = (usize, usize);

pub struct Document {
    lines: Vec<String>,
    line_starts: Vec<usize>,
    pub text: Arc<str>,
    pub links: Arc<[Link]>,
}

impl Document {
    pub fn new(body: &str) -> Self {
        let mut document = Self {
            lines: vec![],
            line_starts: vec![],
            text: Arc::from(""),
            links: Arc::from([]),
        };
        document.replace(
            body.strip_suffix('\n')
                .unwrap_or(body)
                .split('\n')
                .map(str::to_owned)
                .collect(),
        );
        document.join();
        document
    }

    pub fn replace(&mut self, lines: Vec<String>) {
        self.lines = lines;
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
    }

    pub fn splice(&mut self, first: usize, last: usize, lines: Vec<String>) {
        let first = first.min(self.lines.len());
        let last = last.clamp(first, self.lines.len());
        self.lines.splice(first..last, lines);
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
    }

    pub fn join(&mut self) {
        let text = self.lines.join("\n");
        self.line_starts.clear();
        let mut start = 0;
        for line in &self.lines {
            self.line_starts.push(start);
            start += line.len() + 1;
        }
        self.links = links::in_text(&text).into();
        self.text = text.into();
    }

    fn line_range(&self, line: usize) -> Range<usize> {
        let line = line.min(self.lines.len() - 1);
        let start = self.line_starts[line];
        start..start + self.lines[line].len()
    }

    pub fn offset(&self, (line, column): Position) -> usize {
        let range = self.line_range(line);
        self.text
            .floor_char_boundary((range.start + column).min(range.end))
    }

    pub fn position(&self, offset: usize) -> Position {
        let offset = self.text.floor_char_boundary(offset.min(self.text.len()));
        let line = self
            .line_starts
            .partition_point(|start| *start <= offset)
            .saturating_sub(1);
        (line, offset - self.line_starts[line])
    }

    pub fn after(&self, offset: usize) -> usize {
        match self.text[offset..].chars().next() {
            Some(character) if character != '\n' => offset + character.len_utf8(),
            _ => offset,
        }
    }

    pub fn before(&self, offset: usize) -> usize {
        match self.text[..offset].chars().next_back() {
            Some(character) if character != '\n' => offset - character.len_utf8(),
            _ => offset,
        }
    }

    pub fn selection(&self, mode: &str, cursor: Position, anchor: Position) -> Vec<Range<usize>> {
        let (start, end) = (cursor.min(anchor), cursor.max(anchor));
        let mut ranges = Vec::new();
        match mode.chars().next() {
            Some('v' | 's') => ranges.push(self.offset(start)..self.after(self.offset(end))),
            Some('V' | 'S') => {
                let last = self.line_range(end.0).end;
                ranges.push(self.line_range(start.0).start..(last + 1).min(self.text.len()));
            }
            Some('\u{16}' | '\u{13}') => {
                let left = cursor.1.min(anchor.1);
                let right = cursor.1.max(anchor.1);
                ranges.extend(
                    (start.0..=end.0).map(|line| {
                        self.offset((line, left))..self.after(self.offset((line, right)))
                    }),
                );
            }
            _ => {}
        }
        ranges.retain(|range| !range.is_empty());
        ranges
    }

    pub fn excerpt(&self, ranges: &[Range<usize>]) -> Option<String> {
        let parts: Vec<&str> = ranges
            .iter()
            .map(|range| &self.text[range.clone()])
            .collect();
        (!parts.is_empty()).then(|| parts.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::Document;

    #[test]
    fn follows_line_changes_and_maps_positions_both_ways() {
        let mut document = Document::new("one\ntwö\n\nfour\n");
        assert_eq!(&*document.text, "one\ntwö\n\nfour");
        document.splice(1, 3, vec!["2".into()]);
        document.join();
        assert_eq!(&*document.text, "one\n2\nfour");
        assert_eq!(document.offset((2, 1)), 7);
        assert_eq!(document.offset((2, 99)), 10);
        assert_eq!(document.offset((99, 0)), 6);
        assert_eq!(document.position(7), (2, 1));
        assert_eq!(document.position(4), (1, 0));
        document.splice(0, 9, vec![]);
        document.join();
        assert_eq!(&*document.text, "");
        assert_eq!(document.offset((0, 3)), 0);
    }

    #[test]
    fn selects_characters_lines_and_blocks() {
        let document = Document::new("abc\n\ndëf");
        let text = |mode, cursor, anchor| {
            let ranges = document.selection(mode, cursor, anchor);
            document.excerpt(&ranges)
        };
        assert_eq!(text("v", (2, 1), (0, 1)).as_deref(), Some("bc\n\ndë"));
        assert_eq!(text("v", (0, 1), (2, 1)).as_deref(), Some("bc\n\ndë"));
        assert_eq!(text("V", (0, 2), (1, 0)).as_deref(), Some("abc\n\n"));
        assert_eq!(text("\u{16}", (2, 1), (0, 0)).as_deref(), Some("ab\ndë"));
        assert_eq!(text("n", (2, 1), (0, 0)), None);
    }
}
