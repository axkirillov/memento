use crate::links::{self, Link};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::UNIX_EPOCH;

mod codex;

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

#[derive(Clone)]
pub struct Locations {
    pub home: PathBuf,
    pub claude: PathBuf,
    pub codex: PathBuf,
    pub pi: PathBuf,
    pub projects: Vec<PathBuf>,
}

impl Locations {
    pub fn local() -> Self {
        let home = std::env::home_dir().expect("Memento needs a home directory");
        let configured = |key, default| {
            std::env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(default))
        };
        let mut projects: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
        if let Ok(cwd) = std::env::current_dir() {
            projects.push(cwd);
        }
        Self {
            claude: configured("CLAUDE_CONFIG_DIR", ".claude"),
            codex: configured("CODEX_HOME", ".codex"),
            pi: configured("PI_CODING_AGENT_DIR", ".pi/agent"),
            projects,
            home,
        }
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

    fn skills(&mut self, root: &Path, context: &str) {
        for path in self.children(root).into_iter().filter(|p| p.is_dir()) {
            if path.file_name() == Some(OsStr::new(".system")) {
                for system in self.children(&path) {
                    self.file(&system.join("SKILL.md"), Kind::Skill, context);
                }
            } else {
                self.file(&path.join("SKILL.md"), Kind::Skill, context);
            }
        }
    }

    fn configured_skills(&mut self, home: &Path) {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Source {
            label: String,
            path: String,
            requires: Option<String>,
        }

        let config = home.join(".config/memento/skills.json");
        let text = match read_text(&config) {
            Ok((text, _)) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return,
            Err(e) => return self.issue(&config, e),
        };
        let sources = match serde_json::from_str::<Vec<Source>>(&text) {
            Ok(sources) => sources,
            Err(e) => return self.issue(&config, e),
        };
        for source in sources {
            let path = source.path.as_str();
            let root = |s: &str| match s.strip_prefix("~/") {
                Some(rest) => home.join(rest),
                None => PathBuf::from(s),
            };
            if !path.starts_with("~/") && !Path::new(path).is_absolute() {
                self.issue(&config, "skill paths must begin with ~/ or /");
                continue;
            }
            if !path.contains('*') && source.requires.is_none() {
                self.skills(&root(path), &source.label);
                continue;
            }
            let Some((parent, suffix)) = path.split_once("/*/") else {
                self.issue(&config, "expected a single /*/ in the skill path");
                continue;
            };
            if parent.contains('*') || suffix.contains('*') || suffix.starts_with('/') {
                self.issue(&config, "invalid skill path pattern");
                continue;
            }
            for dir in self.children(&root(&format!("{parent}/"))) {
                let name = dir.file_name().unwrap_or_default().to_string_lossy();
                if name.starts_with('.') || !dir.is_dir() {
                    continue;
                }
                if let Some(marker) = &source.requires
                    && !dir.join(marker).is_file()
                {
                    continue;
                }
                self.skills(&dir.join(suffix), &format!("{} {name}", source.label));
            }
        }
    }

    fn project(&mut self, root: &Path) {
        let context = root.file_name().unwrap_or_default().to_string_lossy();
        for relative in [
            "CLAUDE.md",
            "CLAUDE.local.md",
            "AGENTS.md",
            "AGENTS.override.md",
            ".claude/CLAUDE.md",
            ".pi/AGENTS.md",
        ] {
            self.file(&root.join(relative), Kind::Instruction, &context);
        }
        for relative in [
            ".claude/skills",
            ".agents/skills",
            ".codex/skills",
            ".pi/skills",
        ] {
            self.skills(&root.join(relative), &context);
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
    for project in scan
        .children(&paths.claude.join("projects"))
        .into_iter()
        .filter(|p| p.is_dir())
    {
        scan.markdown_tree(
            &project.join("memory"),
            &format!(
                "Claude / {}",
                project.file_name().unwrap_or_default().to_string_lossy()
            ),
        );
    }
    scan.markdown_tree(&paths.codex.join("memories"), "Codex");
    for db in scan.children(&paths.codex) {
        let name = db.file_name().unwrap_or_default().to_string_lossy();
        if name
            .strip_prefix("memories_")
            .and_then(|n| n.strip_suffix(".sqlite"))
            .is_some_and(|n| n.parse::<u32>().is_ok())
        {
            match codex::read(&db) {
                Ok(entries) => scan.catalog.entries.extend(entries),
                Err(error) => scan.issue(&db, error),
            }
        }
    }
    for (root, files, context) in [
        (&paths.claude, &["CLAUDE.md"][..], "Claude"),
        (
            &paths.codex,
            &["AGENTS.override.md", "AGENTS.md"][..],
            "Codex",
        ),
        (&paths.pi, &["AGENTS.md", "CLAUDE.md"][..], "Pi"),
    ] {
        for name in files {
            scan.file(&root.join(name), Kind::Instruction, context);
        }
        scan.skills(&root.join("skills"), context);
    }
    scan.skills(&paths.home.join(".agents/skills"), "Agent skills");
    let repos = paths.home.join("development/repos");
    let mut projects = paths.projects.clone();
    for owner in scan.children(&repos).into_iter().filter(|p| p.is_dir()) {
        projects.extend(
            scan.children(&owner)
                .into_iter()
                .filter(|p| p.join(".git").exists()),
        );
    }
    let mut seen = HashSet::new();
    for root in projects {
        if !root.is_dir() {
            scan.issue(&root, "project directory not found");
            continue;
        }
        if seen.insert(root.clone()) {
            scan.project(&root);
        }
    }
    scan.configured_skills(&paths.home);
    let instructions = repos.join("axkirillov/agent-instructions");
    scan.skills(&instructions.join("shared"), "Shared skills");
    for project in scan
        .children(&instructions)
        .into_iter()
        .filter(|p| p.is_dir())
    {
        scan.skills(
            &project.join("skills"),
            &project.file_name().unwrap_or_default().to_string_lossy(),
        );
    }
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
