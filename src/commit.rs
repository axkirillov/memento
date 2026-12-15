use std::path::Path;
use std::process::Command;

fn git(repository: &Path, arguments: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(arguments)
        .output()
        .map_err(|error| format!("Could not run git: {error}"))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stdout);
        let complaint = String::from_utf8_lossy(&output.stderr);
        let reason = format!("{said}\n{complaint}");
        let reason = reason.lines().rfind(|line| !line.trim().is_empty());
        return Err(format!(
            "Git refused: {}",
            reason.unwrap_or("no reason given").trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn commit(file: &Path, repository: &Path, message: &str) -> Result<String, String> {
    let file = file
        .canonicalize()
        .map_err(|error| format!("Could not find {}: {error}", file.display()))?;
    let file = file.to_string_lossy();
    if git(repository, &["status", "--porcelain", "--", &file])?
        .trim()
        .is_empty()
    {
        return Err("The file has no changes to commit.".into());
    }
    git(repository, &["add", "--", &file])?;
    git(repository, &["commit", "-m", message, "--", &file])?;
    let commit = git(repository, &["log", "-1", "--format=%h %s"])?;
    Ok(format!("Committed {}", commit.trim()))
}
