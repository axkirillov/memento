# Memento

Memento is a macOS app for finding what your coding agents remember and which instructions they use. Pick an entry to read its original text and source path. Search matches every word you enter against titles, content and paths; the newest entries appear first. Use the Memories, Instructions and Skills filters to narrow the list.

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
- **Click an underlined file link** to read that file inside Memento, even if it is not indexed. Relative links start in the document’s directory. Absolute paths, `~/` paths, `file:` URLs and Markdown reference links also work. Choose **‹ Back** to return without losing your search. Local links open the file, not a particular heading or line. Relative paths in database rows have no document directory.
- Right-click a result in the left list, a source path above the text, or a file link in the document and choose **Copy file path**. This copies the absolute path without opening the file. If a result has several source paths, choose the one to copy. On a web link, choose **Copy link address** instead.
- To remove an indexed file, right-click its result or source path and choose **Move to Trash…**. If several paths are listed, choose one. Confirm the full path; Memento moves that item to the macOS Trash and refreshes the list. You can restore it from Finder. For a skill, only `SKILL.md` is moved, not its folder. Database rows and document links have no Trash action.
- Click a source path above the text to open the file in Memento. For a Codex database row, clicking the database path searches its memories instead of opening the binary file. HTTP and HTTPS links open in your default browser only when clicked. Other URL schemes are not launched.
- Drag across text and press **⌘C** to copy just that passage. Double-click selects a word; triple-click selects a line. With the document focused, **⌘A** selects its full text. Dragging across a link selects it instead of opening it. Markdown stays visible as source. Memento never executes a linked file or fetches embedded images.

The index stays in memory. Linked files must be regular UTF-8 text files of at most 4 MiB. Memento does not send documents anywhere, import chat transcripts, or write to the source files or database tables. Missing optional sources are normal. Unreadable sources and Markdown files over 4 MiB appear under **View source issues**; other entries remain available.
