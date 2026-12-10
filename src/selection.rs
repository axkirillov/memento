use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub struct Selection {
    anchor: usize,
    head: usize,
    pressed: Option<usize>,
    may_follow: bool,
}

impl Selection {
    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.head.max(self.anchor)
    }

    pub fn begin(&mut self, text: &str, at: usize, clicks: usize, extend: bool) {
        let at = text.floor_char_boundary(at.min(text.len()));
        let range = match clicks {
            2 => text
                .split_word_bound_indices()
                .map(|(i, s)| i..i + s.len())
                .find(|r| r.contains(&at))
                .unwrap_or(at..at),
            3.. => {
                text[..at].rfind('\n').map_or(0, |i| i + 1)
                    ..text[at..].find('\n').map_or(text.len(), |i| at + i + 1)
            }
            _ => at..at,
        };
        if !extend {
            self.anchor = range.start;
        }
        self.head = range.end;
        self.pressed = Some(at);
        self.may_follow = clicks == 1 && !extend;
    }

    pub fn drag(&mut self, at: usize) -> bool {
        let Some(previous) = self.pressed else {
            return false;
        };
        if previous == at {
            return false;
        }
        self.pressed = Some(at);
        self.may_follow = false;
        self.head = at;
        true
    }

    pub fn release(&mut self, at: usize) -> bool {
        self.drag(at);
        let follow = self.pressed.take() == Some(at) && self.may_follow;
        self.may_follow = false;
        follow
    }

    pub fn is_dragging(&self) -> bool {
        self.pressed.is_some()
    }

    pub fn all(&mut self, len: usize) {
        *self = Self {
            head: len,
            ..Self::default()
        };
    }

    pub fn excerpt<'a>(&self, text: &'a str) -> Option<&'a str> {
        text.get(self.range()).filter(|s| !s.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_forward_and_backward_across_unicode_and_newlines() {
        let text = "aë🌱\n文z";
        for (start, end) in [(1, 11), (11, 1)] {
            let mut s = Selection::default();
            s.begin(text, start, 1, false);
            assert!(!s.release(end));
            assert_eq!(s.excerpt(text), Some("ë🌱\n文"));
        }
    }

    #[test]
    fn distinguishes_click_drag_and_extended_selection() {
        let mut s = Selection::default();
        s.begin("linked", 1, 1, false);
        assert!(s.release(1));
        s.begin("linked", 1, 1, false);
        s.drag(4);
        assert!(!s.release(1));
        s.begin("linked", 4, 1, true);
        assert!(!s.release(4));
        assert_eq!(s.excerpt("linked"), Some("ink"));
        s.all(6);
        assert_eq!(s.excerpt("linked"), Some("linked"));
    }

    #[test]
    fn multi_clicks_select_word_and_line_without_following() {
        let text = "first\nTwo words\n";
        let mut s = Selection::default();
        for (clicks, expected) in [(2, "Two"), (3, "Two words\n")] {
            s.begin(text, 7, clicks, false);
            assert!(!s.release(7));
            assert_eq!(s.excerpt(text), Some(expected));
        }
    }
}
