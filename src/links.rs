use markdown::{ParseOptions, mdast::Node};
use percent_encoding::percent_decode_str;
use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
};
use url::Url;

pub struct Link {
    pub span: Range<usize>,
    pub target: String,
}

pub fn at(links: &[Link], index: usize, inside: bool) -> Option<&str> {
    if !inside {
        return None;
    }
    links
        .iter()
        .find(|link| link.span.contains(&index))
        .map(|link| link.target.as_str())
}

pub fn in_text(text: &str) -> Vec<Link> {
    let Ok(root) = markdown::to_mdast(text, &ParseOptions::gfm()) else {
        return vec![];
    };
    let mut definitions = HashMap::new();
    let mut nodes = vec![&root];
    let mut candidates = Vec::new();
    while let Some(node) = nodes.pop() {
        match node {
            Node::Definition(def) => {
                definitions.entry(&def.identifier).or_insert(&def.url);
            }
            Node::Link(_) | Node::LinkReference(_) | Node::InlineCode(_) | Node::Text(_) => {
                candidates.push(node)
            }
            _ => {
                if let Some(children) = node.children() {
                    nodes.extend(children.iter().rev());
                }
            }
        }
    }
    let mut links = Vec::new();
    for node in candidates {
        let Some(pos) = node.position() else { continue };
        let span = pos.start.offset..pos.end.offset;
        let Some(raw) = text.get(span.clone()) else {
            continue;
        };
        let target = match node {
            Node::Link(link) => &link.url,
            Node::LinkReference(link) => match definitions.get(&link.identifier) {
                Some(url) => *url,
                None => continue,
            },
            Node::InlineCode(code) if looks_like_path(&code.value) => &code.value,
            Node::Text(_) => {
                let mut start = span.start;
                for token in raw.split_inclusive(char::is_whitespace) {
                    let word = token.trim_end().trim_start_matches(['(', '[', '\'', '"']);
                    let path = word.trim_end_matches(['.', ',', ';', ':', ')', ']', '\'', '"']);
                    if looks_like_path(path) {
                        let from = start + token.trim_end().len() - word.len();
                        links.push(Link {
                            span: from..from + path.len(),
                            target: path.to_owned(),
                        });
                    }
                    start += token.len();
                }
                continue;
            }
            _ => continue,
        };
        links.push(Link {
            span,
            target: target.clone(),
        });
    }
    links
}

fn looks_like_path(value: &str) -> bool {
    !value.contains(['\n', '\r'])
        && !value.is_empty()
        && (value.starts_with("~/")
            || (value.starts_with('/') && value.len() > 1)
            || value.starts_with("./")
            || value.starts_with("../")
            || (!value.contains(char::is_whitespace)
                && Path::new(value)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))))
}

#[derive(Debug, PartialEq)]
pub enum Target {
    File(PathBuf),
    Web(Url),
}

pub fn resolve(target: &str, source: Option<&Path>, home: &Path) -> Result<Target, &'static str> {
    if target.starts_with("//") || target.contains(char::is_control) {
        return Err("This link is not a local file or web address.");
    }
    if let Ok(url) = Url::parse(target) {
        return match url.scheme() {
            "https" | "http" if url.host().is_some() => Ok(Target::Web(url)),
            "file" => url
                .to_file_path()
                .map(Target::File)
                .map_err(|_| "Only local file URLs can open in Memento."),
            _ => Err("Memento opens only local files and HTTP or HTTPS links."),
        };
    }
    let path = target.split(['#', '?']).next().unwrap_or_default();
    if path.is_empty() {
        return Err("This link does not name another file.");
    }
    let decoded = percent_decode_str(path)
        .decode_utf8()
        .map_err(|_| "The file name is not valid UTF-8.")?;
    let path = Path::new(decoded.as_ref());
    if let Ok(relative) = path.strip_prefix("~") {
        return Ok(Target::File(home.join(relative)));
    }
    if path.is_absolute() {
        return Ok(Target::File(path.into()));
    }
    let directory = source.and_then(Path::parent).ok_or(
        "This memory has no document directory for a relative link. Use an absolute path.",
    )?;
    Ok(Target::File(directory.join(path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_link_under_the_pointer() {
        let text = "[one](./a.md) [two](https://example.org)";
        let links = in_text(text);
        let two = text.find("two").unwrap();
        assert_eq!(at(&links, 0, true), Some("./a.md"));
        assert_eq!(at(&links, two, true), Some("https://example.org"));
        assert_eq!(at(&links, two, false), None);
        assert_eq!(at(&links, text.find(' ').unwrap(), true), None);
    }

    #[test]
    fn ranges_address_visible_source_bytes() {
        let text = "Été 🌱 [notes](<two words.md>) and [other][ref], `../SKILL.md`, https://example.com/x.\n\n[ref]: other.md\n\n```\n[ignore](ignored.md)\n```";
        let links = in_text(text);
        assert_eq!(
            links
                .iter()
                .map(|l| (&text[l.span.clone()], l.target.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("[notes](<two words.md>)", "two words.md"),
                ("[other][ref]", "other.md"),
                ("`../SKILL.md`", "../SKILL.md"),
                ("https://example.com/x", "https://example.com/x")
            ]
        );
    }

    #[test]
    fn bare_paths_exclude_surrounding_punctuation() {
        let text = "Read CLAUDE.md, then (~/notes/AGENTS.md).";
        assert_eq!(
            in_text(text)
                .iter()
                .map(|link| &text[link.span.clone()])
                .collect::<Vec<_>>(),
            ["CLAUDE.md", "~/notes/AGENTS.md"]
        );
    }

    #[test]
    fn follows_relative_absolute_home_and_file_urls_but_not_commands() {
        let home = Path::new("/home/reader");
        let source = Some(Path::new("/docs/index.md"));
        for (link, path) in [
            ("notes%20here.md#intro", "/docs/notes here.md"),
            ("/etc/hosts", "/etc/hosts"),
            ("~/project/SKILL.md", "/home/reader/project/SKILL.md"),
            ("file:///docs/a%23b.md", "/docs/a#b.md"),
        ] {
            assert_eq!(resolve(link, source, home), Ok(Target::File(path.into())));
        }
        assert!(matches!(
            resolve("https://example.org", source, home),
            Ok(Target::Web(_))
        ));
        for invalid in [
            "javascript:alert(1)",
            "data:text/plain,abc",
            "//elsewhere/test",
            "file://elsewhere/test",
            "#section",
        ] {
            assert!(resolve(invalid, source, home).is_err());
        }
        assert!(resolve("relative.md", None, home).is_err());
    }
}
