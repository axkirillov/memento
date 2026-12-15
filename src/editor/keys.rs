use gpui::{Keystroke, Modifiers};

pub fn translate(keystroke: &Keystroke) -> Option<String> {
    let modifiers = keystroke.modifiers;
    let named = named_key(&keystroke.key);
    if named.is_none()
        && !modifiers.control
        && !modifiers.platform
        && let Some(typed) = keystroke.key_char.as_deref()
    {
        return Some(if typed == "<" {
            "<lt>".into()
        } else {
            typed.into()
        });
    }
    let key = match named {
        Some(name) => name.to_owned(),
        None => {
            let mut chars = keystroke.key.chars();
            let first = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            match first {
                '<' => "lt".into(),
                '\\' => "Bslash".into(),
                '|' => "Bar".into(),
                other => other.to_string(),
            }
        }
    };
    let prefix = prefix(modifiers, named.is_some());
    if prefix.is_empty() && named.is_none() {
        return Some(key);
    }
    Some(format!("<{prefix}{key}>"))
}

fn prefix(modifiers: Modifiers, named: bool) -> String {
    let mut prefix = String::new();
    if modifiers.control {
        prefix.push_str("C-");
    }
    if modifiers.alt {
        prefix.push_str("M-");
    }
    if modifiers.shift && named {
        prefix.push_str("S-");
    }
    if modifiers.platform {
        prefix.push_str("D-");
    }
    prefix
}

fn named_key(key: &str) -> Option<&'static str> {
    Some(match key {
        "enter" => "CR",
        "escape" => "Esc",
        "backspace" => "BS",
        "tab" => "Tab",
        "delete" => "Del",
        "space" => "Space",
        "up" => "Up",
        "down" => "Down",
        "left" => "Left",
        "right" => "Right",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "insert" => "Insert",
        "f1" => "F1",
        "f2" => "F2",
        "f3" => "F3",
        "f4" => "F4",
        "f5" => "F5",
        "f6" => "F6",
        "f7" => "F7",
        "f8" => "F8",
        "f9" => "F9",
        "f10" => "F10",
        "f11" => "F11",
        "f12" => "F12",
        _ => return None,
    })
}
