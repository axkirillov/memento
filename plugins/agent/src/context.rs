use crate::commit::git;
use nvim_rpc::{Buffer, Client};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Deserialize, Clone)]
pub struct FileContext {
    pub path: String,
    pub repo: Option<String>,
    pub nvim: Option<String>,
}

impl FileContext {
    pub fn name(&self) -> String {
        Path::new(&self.path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.clone())
    }

    pub fn directory(&self) -> PathBuf {
        match &self.repo {
            Some(repo) => PathBuf::from(repo),
            None => Path::new(&self.path)
                .parent()
                .map(Path::to_owned)
                .unwrap_or_else(|| PathBuf::from("/")),
        }
    }

    pub fn buffer(&self) -> Result<Buffer, String> {
        let socket = self
            .nvim
            .as_deref()
            .ok_or("The file is not open in Neovim")?;
        let client = Client::connect(Path::new(socket))
            .map_err(|error| format!("Could not reach Neovim: {error}"))?;
        Buffer::find(&client, &self.path)
    }

    pub fn unsaved_edits(&self, buffer: &Buffer) -> Option<String> {
        let copy = std::env::temp_dir().join(format!("memento-buffer-{}", std::process::id()));
        std::fs::write(&copy, buffer.text()).ok()?;
        let output = Command::new("diff")
            .args(["-u", "--label", "saved", "--label", "buffer"])
            .arg(&self.path)
            .arg(&copy)
            .output();
        let _ = std::fs::remove_file(&copy);
        let diff = String::from_utf8_lossy(&output.ok()?.stdout).into_owned();
        (!diff.trim().is_empty()).then_some(diff)
    }

    pub fn uncommitted_changes(&self) -> Option<String> {
        let file = Path::new(&self.path).canonicalize().ok()?;
        let diff = git(
            file.parent()?,
            &["diff", "HEAD", "--", &file.to_string_lossy()],
        )
        .ok()?;
        (!diff.trim().is_empty()).then_some(diff)
    }
}

pub fn instructions(file: &FileContext) -> String {
    format!(
        "You are working inside Memento, an app for reading and editing agent memories, \
         instructions and skills. The user has {} open in a Neovim buffer and talks to you from a \
         side panel. Your replies appear in that panel as plain text, so answer there directly and \
         keep it short. The buffer is the source of truth and can hold edits that are not saved. \
         Change the file only with the buffer tools read_buffer, edit_buffer and write_buffer of \
         the memento MCP server. Never write the file on disk yourself. When the user asks you to \
         commit, call the commit tool of the memento MCP server with a commit message: it saves the \
         buffer and commits this file. Do not commit unless the user asks. The user can edit the buffer between your turns, so call read_buffer \
         before you edit. You may read other files for context.",
        file.path
    )
}

pub fn opening(file: &FileContext, buffer: &Buffer) -> String {
    let edits = match (file.unsaved_edits(buffer), file.uncommitted_changes()) {
        (Some(diff), _) => format!(
            "Unsaved edits (diff of the saved file against the buffer):\n<diff>\n{diff}</diff>"
        ),
        (None, Some(diff)) => format!(
            "The buffer has no unsaved edits. Saved changes that are not committed yet (git diff \
             HEAD):\n<diff>\n{diff}</diff>"
        ),
        (None, None) => "The buffer has no unsaved edits and the file has no uncommitted \
                         changes."
            .into(),
    };
    format!(
        "File: {}\n\nBuffer text:\n<buffer>\n{}</buffer>\n\n{edits}",
        file.path,
        buffer.text()
    )
}
