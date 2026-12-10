# Memento

Memento is a read-only macOS app for finding what your coding agents remember and which instructions they use. Pick an entry to read its original text and source path. Search matches every word you enter against titles, content and paths; the newest entries appear first. Use the Memories, Instructions and Skills filters to narrow the list.

## Run

With Rust stable and the Xcode Command Line Tools installed:

```sh
make app
open dist/Memento.app
```

The app bundle can be moved to `~/Applications`. For a project outside the default locations, pass its directory to the executable:

```sh
cargo run --release -- /path/to/project
```

## What appears

- **Claude memories:** Markdown inside `~/.claude/projects/*/memory/`, including `MEMORY.md` and linked topic files in that directory.
- **Codex memories:** Markdown under `~/.codex/memories/`, plus raw memories and rollout summaries from the `stage1_outputs` table in `~/.codex/memories_<number>.sqlite`. Each database entry identifies its thread. A schema the app cannot read appears under **View source issues**.
- **Instructions:** global `CLAUDE.md` for Claude, `AGENTS.md` and `AGENTS.override.md` for Codex, and `AGENTS.md` or `CLAUDE.md` for Pi. At project roots, Memento checks those names plus `CLAUDE.local.md`, `.claude/CLAUDE.md` and `.pi/AGENTS.md`.
- **Skills:** `SKILL.md` in the Claude, Codex, Pi and `~/.agents/skills` directories, including Codex system skills. Also includes the corresponding project skill directories and the shared and project collections in `~/development/repos/axkirillov/agent-instructions`.

Memento checks the current directory, any project directories passed on the command line and Git repositories at `~/development/repos/<owner>/<repo>`. It does not recursively crawl your home directory or every file in a repository. `CLAUDE_CONFIG_DIR`, `CODEX_HOME` and `PI_CODING_AGENT_DIR` override the default provider paths. Symlinked files and skill directories are supported; paths that resolve to the same file share one entry.

## Reading

- **⌘F** focuses search. **⌘]** and **⌘[** move through results, including while searching. After clicking a row, **↓** and **↑** also move the selection.
- **⌘R** or **Refresh** rereads the sources. The list is virtualized and indexing and search run off the UI thread.
- **Copy text** copies the selected entry. Markdown is displayed as source, not executed or rendered as remote content.

The index stays in memory. Memento does not send documents anywhere, import chat transcripts, or write to the source files or database tables. Missing optional sources are normal. Unreadable sources and Markdown files over 4 MiB appear under **View source issues**; other entries remain available.
