use crate::agent::{Agent, last_lines};
use crate::context::FileContext;
use std::path::Path;
use std::process::Command;

const LONGEST_DIFF: usize = 60_000;

pub fn git(repository: &Path, arguments: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(arguments)
        .output()
        .map_err(|error| format!("Could not run git: {error}"))?;
    if !output.status.success() {
        let complaint = String::from_utf8_lossy(&output.stderr);
        let said = String::from_utf8_lossy(&output.stdout);
        return Err(last_lines(&format!("{said}\n{complaint}")));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn tidy(message: &str) -> String {
    let lines: Vec<&str> = message
        .trim()
        .lines()
        .filter(|line| !line.trim_start().starts_with("```"))
        .collect();
    lines.join("\n").trim().to_owned()
}

pub fn commit(file: &FileContext, agent: Agent, notice: impl Fn(&str)) -> Result<String, String> {
    if file.buffer().is_ok_and(|buffer| buffer.modified) {
        return Err("Save the file before you commit it.".into());
    }
    let path = Path::new(&file.path)
        .canonicalize()
        .map_err(|error| format!("Could not find {}: {error}", file.path))?;
    let directory = path.parent().ok_or("The file has no directory")?;
    let repository = git(directory, &["rev-parse", "--show-toplevel"])
        .map_err(|_| format!("{} is not in a Git repository.", file.name()))?;
    let repository = Path::new(repository.trim());
    let path = path.to_string_lossy();
    if git(repository, &["status", "--porcelain", "--", &path])?
        .trim()
        .is_empty()
    {
        return Err(format!("{} has no changes to commit.", file.name()));
    }
    let mut diff = git(repository, &["diff", "HEAD", "--", &path]).unwrap_or_default();
    if diff.trim().is_empty() {
        let text = std::fs::read_to_string(&*path).unwrap_or_default();
        diff = format!("New file {path}:\n{text}");
    }
    if let Some((end, _)) = diff.char_indices().nth(LONGEST_DIFF) {
        diff.truncate(end);
        diff.push_str("\n(diff shortened)");
    }
    let earlier = git(repository, &["log", "-n", "10", "--format=%s"]).unwrap_or_default();
    notice(&format!("{} is writing the commit message…", agent.title()));
    let question = format!(
        "Write the Git commit message for the change below. Answer with the message only: no \
         code fence, no quotes, no explanation. Use one subject line. Add a body only when the \
         reason for the change is not obvious from the subject. Match the style of the earlier \
         subjects.\n\nEarlier subjects:\n{earlier}\nChange:\n{diff}"
    );
    let message = tidy(&agent.ask_once(repository, &question)?);
    record(repository, &path, &message)
}

fn record(repository: &Path, path: &str, message: &str) -> Result<String, String> {
    git(repository, &["add", "--", path])?;
    git(repository, &["commit", "-m", message, "--", path])?;
    let commit = git(repository, &["log", "-1", "--format=%h %s"])?;
    Ok(format!("Committed {}", commit.trim()))
}

pub fn commit_with_message(path: &str, message: &str) -> Result<String, String> {
    let message = message.trim();
    if message.is_empty() {
        return Err("The commit message is empty.".into());
    }
    let path = Path::new(path)
        .canonicalize()
        .map_err(|error| format!("Could not find {path}: {error}"))?;
    let directory = path.parent().ok_or("The file has no directory")?;
    let repository = git(directory, &["rev-parse", "--show-toplevel"])
        .map_err(|_| "The file is not in a Git repository.".to_owned())?;
    let repository = Path::new(repository.trim());
    let path = path.to_string_lossy();
    if git(repository, &["status", "--porcelain", "--", &path])?
        .trim()
        .is_empty()
    {
        return Err("The file has no changes to commit.".into());
    }
    record(repository, &path, message)
}
