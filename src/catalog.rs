use crate::links::{self, Link};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::UNIX_EPOCH;

mod codex;
mod config;

pub use config::Locations;

const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Memory,
    Instruction,
    Skill,
    LinkedFile,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Memory => "Memory",
            Self::Instruction => "Instruction",
            Self::Skill => "Skill",
            Self::LinkedFile => "Linked file",
        }
    }
}

pub struct Entry {
    pub kind: Kind,
    pub title: String,
    pub sources: Vec<String>,
    pub context: String,
    pub body: Arc<str>,
    pub database_row: bool,
    links: OnceLock<Arc<[Link]>>,
    updated: u64,
    search: String,
}

impl Entry {
    pub fn links(&self) -> Arc<[Link]> {
        self.links
            .get_or_init(|| links::in_text(&self.body).into())
            .clone()
    }

    pub fn linked(path: &Path) -> io::Result<Self> {
        let (body, updated) = read_text(path)?;
        let title = document_title(&body)
            .or_else(|| path.file_name().and_then(OsStr::to_str))
            .unwrap_or("Linked file")
            .chars()
            .take(200)
            .collect();
        Ok(Self::new(
            Kind::LinkedFile,
            title,
            String::new(),
            path.display().to_string(),
            body,
            updated,
        ))
    }

    fn new(
        kind: Kind,
        title: String,
        context: String,
        source: String,
        body: String,
        updated: u64,
    ) -> Self {
        let search =
            format!("{}\n{title}\n{context}\n{source}\n{body}", kind.label()).to_lowercase();
        Self {
            kind,
            title,
            sources: vec![source],
            context,
            body: body.into(),
            database_row: false,
            links: OnceLock::new(),
            updated,
            search,
        }
    }
}

#[derive(Default)]
pub struct Catalog {
    pub entries: Vec<Entry>,
    pub issues: Vec<String>,
}

impl Catalog {
    pub fn matches(&self, query: &str, kind: Option<Kind>) -> Vec<usize> {
        let query = query.to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                kind.is_none_or(|k| entry.kind == k)
                    && terms.iter().all(|word| entry.search.contains(word))
            })
            .map(|(index, _)| index)
            .collect()
    }
}

fn read_text(path: &Path) -> io::Result<(String, u64)> {
    let meta = fs::metadata(path)?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return Err(io::Error::other("not a regular text file under 4 MiB"));
    }
    let mut body = String::new();
    fs::File::open(path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_string(&mut body)?;
    if body.len() as u64 > MAX_FILE_BYTES || body.contains('\0') {
        return Err(io::Error::other(
            "expected a UTF-8 text file of at most 4 MiB",
        ));
    }
    let updated = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    Ok((body, updated))
}

#[derive(Default)]
struct Scanner {
    catalog: Catalog,
    known_files: HashMap<PathBuf, usize>,
}

impl Scanner {
    fn children(&mut self, root: &Path) -> Vec<PathBuf> {
        match fs::read_dir(root) {
            Ok(items) => {
                let mut entries = Vec::new();
                for item in items {
                    match item {
                        Ok(item) => entries.push(item.path()),
                        Err(e) => self.issue(root, e),
                    }
                }
                entries.sort_unstable();
                entries
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                self.issue(root, e);
                Vec::new()
            }
        }
    }

    fn issue(&mut self, path: &Path, error: impl std::fmt::Display) {
        self.catalog
            .issues
            .push(format!("{}: {error}", path.display()));
    }

    fn file(&mut self, path: &Path, kind: Kind, context: &str) {
        let canonical = match path.canonicalize() {
            Ok(path) => path,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return,
            Err(e) => {
                self.issue(path, e);
                return;
            }
        };
        let Some(source) = path.to_str().map(str::to_owned) else {
            self.issue(path, "source path is not UTF-8");
            return;
        };
        if let Some(index) = self.known_files.get(&canonical) {
            let entry = &mut self.catalog.entries[*index];
            if !entry.sources.contains(&source) {
                entry.search.push('\n');
                entry.search.push_str(&source.to_lowercase());
                entry.sources.push(source);
            }
            return;
        }
        match read_text(path) {
            Ok((body, updated)) => {
                let fallback = if kind == Kind::Skill {
                    path.parent().and_then(Path::file_name)
                } else {
                    path.file_name()
                };
                let title = document_title(&body)
                    .unwrap_or_else(|| fallback.and_then(OsStr::to_str).unwrap_or("Untitled"));
                self.known_files
                    .insert(canonical, self.catalog.entries.len());
                self.catalog.entries.push(Entry::new(
                    kind,
                    title.chars().take(200).collect(),
                    context.to_owned(),
                    source,
                    body,
                    updated,
                ));
            }
            Err(e) => self.issue(path, e),
        }
    }

    fn markdown_tree(&mut self, root: &Path, context: &str) {
        let mut pending = vec![root.to_owned()];
        while let Some(dir) = pending.pop() {
            for path in self.children(&dir) {
                if path
                    .file_name()
                    .is_some_and(|s| s.to_string_lossy().starts_with('.'))
                {
                    continue;
                }
                if path.is_dir() {
                    if !path.is_symlink() {
                        pending.push(path);
                    }
                } else if path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("md"))
                {
                    self.file(&path, Kind::Memory, context);
                }
            }
        }
    }

    fn expand(&mut self, pattern: &Path) -> Vec<(PathBuf, String)> {
        let mut paths = vec![(PathBuf::new(), String::new())];
        for part in pattern {
            if part == "*" {
                let mut matches = Vec::new();
                for (root, _) in paths {
                    for child in self.children(&root) {
                        let name = child.file_name().unwrap_or_default().to_string_lossy();
                        if !name.starts_with('.') && child.is_dir() {
                            let name = name.into_owned();
                            matches.push((child, name));
                        }
                    }
                }
                paths = matches;
            } else if part.to_string_lossy().contains('*') {
                self.issue(pattern, "a wildcard must occupy a whole path component");
                return Vec::new();
            } else {
                for (path, _) in &mut paths {
                    path.push(part);
                }
            }
        }
        paths
    }

    fn roots(&mut self, paths: &Locations, pattern: &str) -> Vec<(PathBuf, String)> {
        match paths.resolve(pattern) {
            Some(path) => self.expand(&path),
            None => {
                self.issue(&paths.config_path(), format!("invalid root {pattern:?}"));
                Vec::new()
            }
        }
    }

    fn documents(&mut self, root: &Path, label: &str, instructions: &[String], skills: &[String]) {
        for name in instructions {
            self.file(&root.join(name), Kind::Instruction, label);
        }
        for folder in skills {
            for path in self.children(&root.join(folder)) {
                if path.is_dir() {
                    self.file(&path.join("SKILL.md"), Kind::Skill, label);
                }
            }
        }
    }

    fn databases(&mut self, root: &Path) {
        for db in self.children(root) {
            let name = db.file_name().unwrap_or_default().to_string_lossy();
            if name
                .strip_prefix("memories_")
                .and_then(|n| n.strip_suffix(".sqlite"))
                .is_some_and(|n| n.parse::<u32>().is_ok())
            {
                match codex::read(&db) {
                    Ok(entries) => self.catalog.entries.extend(entries),
                    Err(error) => self.issue(&db, error),
                }
            }
        }
    }

    fn source(&mut self, paths: &Locations, source: &config::Source) {
        let override_path = source
            .env
            .as_ref()
            .and_then(std::env::var_os)
            .filter(|value| !value.is_empty());
        let roots = match override_path {
            Some(path) => vec![(PathBuf::from(path), String::new())],
            None => self.roots(paths, &source.path),
        };
        for (root, name) in roots {
            if let Some(marker) = &source.requires
                && !root.join(marker).is_file()
            {
                continue;
            }
            let label = match &source.label {
                Some(label) if !name.is_empty() => format!("{label} {name}"),
                Some(label) => label.clone(),
                None => root
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into(),
            };
            for folder in &source.memories {
                for (dir, project) in self.expand(&root.join(folder)) {
                    if project.is_empty() {
                        self.markdown_tree(&dir, &label);
                    } else {
                        self.markdown_tree(&dir, &format!("{label} / {project}"));
                    }
                }
            }
            if source.codex_databases {
                self.databases(&root);
            }
            self.documents(&root, &label, &source.instructions, &source.skills);
        }
    }

    fn projects(&mut self, paths: &Locations, config: &config::Projects) {
        let mut projects = paths.projects.clone();
        if config.current_directory {
            projects.extend(paths.cwd.clone());
        }
        for pattern in &config.repositories {
            for (root, _) in self.roots(paths, pattern) {
                if root.join(".git").exists() {
                    projects.push(root);
                }
            }
        }
        let mut seen = HashSet::new();
        for root in projects {
            if !root.is_dir() {
                self.issue(&root, "project directory not found");
            } else if seen.insert(root.clone()) {
                let label = root.file_name().unwrap_or_default().to_string_lossy();
                self.documents(&root, &label, &config.instructions, &config.skills);
            }
        }
    }
}

fn document_title(body: &str) -> Option<&str> {
    let mut lines = body.lines();
    if lines.next() == Some("---") {
        for line in lines.take_while(|line| line.trim_end() != "---") {
            if let Some(name) = line.strip_prefix("name:") {
                let name = name.trim().trim_matches(['\'', '"']);
                if !name.is_empty() {
                    return Some(name);
                }
            }
        }
    }
    body.lines().find_map(|line| {
        line.strip_prefix("# ")
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
}

pub fn load(paths: &Locations) -> Catalog {
    let mut scan = Scanner::default();
    let config = match paths.config() {
        Ok(config) => config,
        Err(error) => {
            scan.issue(&paths.config_path(), error);
            return scan.catalog;
        }
    };
    for source in &config.sources {
        scan.source(paths, source);
    }
    scan.projects(paths, &config.projects);
    scan.catalog.entries.sort_by(|a, b| {
        b.updated
            .cmp(&a.updated)
            .then_with(|| a.title.cmp(&b.title))
            .then_with(|| a.sources.cmp(&b.sources))
    });
    scan.catalog
}

#[cfg(test)]
mod tests;
