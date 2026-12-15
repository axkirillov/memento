use std::{
    env,
    process::{Command, Stdio},
};

const TOOLS: [&str; 4] = ["nvim", "git", "claude", "codex"];
const MARKER: &str = "__MEMENTO_PATH__";

fn found(tool: &str) -> bool {
    env::var_os("PATH")
        .is_some_and(|path| env::split_paths(&path).any(|dir| dir.join(tool).is_file()))
}

pub fn adopt() {
    if TOOLS.into_iter().all(found) {
        return;
    }
    let shell = env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let Ok(output) = Command::new(shell)
        .args([
            "-l",
            "-i",
            "-c",
            &format!("printf '{MARKER}%s{MARKER}' \"$PATH\""),
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return;
    };
    let printed = String::from_utf8_lossy(&output.stdout);
    if let Some(path) = printed.split(MARKER).nth(1)
        && !path.is_empty()
    {
        unsafe { env::set_var("PATH", path) };
    }
}
