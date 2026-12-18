use super::read_text;
use serde::Deserialize;
use std::io;
use std::path::{Path, PathBuf};

const DEFAULT_CONFIG: &str = include_str!("../../config.json");

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Config {
    pub sources: Vec<Source>,
    pub projects: Projects,
    pub plugins: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Source {
    pub path: String,
    pub env: Option<String>,
    pub label: Option<String>,
    pub requires: Option<String>,
    #[serde(default)]
    pub memories: Vec<String>,
    #[serde(default)]
    pub codex_databases: bool,
    #[serde(default)]
    pub instructions: Vec<String>,
    #[serde(default)]
    pub skills: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Projects {
    pub current_directory: bool,
    pub repositories: Vec<String>,
    pub instructions: Vec<String>,
    pub skills: Vec<String>,
}

#[derive(Clone)]
pub struct Locations {
    pub home: PathBuf,
    pub projects: Vec<PathBuf>,
    pub cwd: Option<PathBuf>,
    pub bundle: Option<PathBuf>,
}

impl Locations {
    pub fn local() -> Self {
        Self {
            home: std::env::home_dir().expect("Memento needs a home directory"),
            projects: std::env::args_os().skip(1).map(PathBuf::from).collect(),
            cwd: std::env::current_dir().ok(),
            bundle: std::env::current_exe()
                .ok()
                .and_then(|path| path.ancestors().nth(2).map(Path::to_owned)),
        }
    }

    pub(super) fn config_path(&self) -> PathBuf {
        self.home.join(".config/memento/config.json")
    }

    pub(super) fn config(&self) -> io::Result<Config> {
        let text = match read_text(&self.config_path()) {
            Ok((text, _)) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => DEFAULT_CONFIG.to_owned(),
            Err(e) => return Err(e),
        };
        serde_json::from_str(&text).map_err(io::Error::other)
    }

    pub(super) fn resolve(&self, path: &str) -> Option<PathBuf> {
        let path = Path::new(path);
        if let Ok(relative) = path.strip_prefix("~") {
            Some(self.home.join(relative))
        } else if let Ok(relative) = path.strip_prefix("@bundle") {
            Some(self.bundle.as_ref()?.join(relative))
        } else {
            path.is_absolute().then(|| path.to_owned())
        }
    }

    pub fn plugin_roots(&self) -> Vec<PathBuf> {
        self.config()
            .unwrap_or_default()
            .plugins
            .iter()
            .filter_map(|path| self.resolve(path))
            .collect()
    }
}
