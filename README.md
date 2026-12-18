# Memento

Memento is a macOS app for finding what your coding agents remember and which instructions they use. Pick an entry to read it, edit it in place with Vim keys, and hand your edits to an agent in a side panel. Search matches every word you enter against titles, content and paths; the newest entries appear first. Use the Memories, Instructions and Skills filters to narrow the list.

## Run

With Rust stable and the Xcode Command Line Tools installed (editing also needs `nvim` on your `PATH`, and the chat needs `claude` or `codex`):

```sh
make app
open dist/Memento.app
```

The app bundle can be moved to `~/Applications`. For a project outside the default locations, pass its directory to the executable:

```sh
cargo run --release -- /path/to/project
```

## Folder configuration

Memento reads `~/.config/memento/config.json`. If it is absent, Memento uses the bundled [config.json](config.json). Copy that file to keep the standard folders and edit them. A custom file replaces the whole list. Omitted sections are empty, and `{}` disables discovery. Invalid JSON appears under **View source issues**. Refresh to reload catalog folders. Reopen Memento after changing app plugin folders.

Each source has a `path` beginning with `~/` or `/`. The optional `env` names an environment variable that overrides that path when nonempty. Use `*` for one visible directory level in a source path, memory path or repository pattern. A source with `requires` only matches folders containing that file. For example, this configuration lists only installed Passe skills and the bundled Memento plugins.

```json
{
  "sources": [
    {"label": "Passe plugin", "path": "~/.task/plugins/*", "requires": "index.ts", "skills": ["skills"]}
  ],
  "plugins": ["@bundle/Resources/plugins"]
}
```

- `memories` lists folders of Markdown files relative to the source. Memento searches their subdirectories. Set `codex_databases` to true to also read `stage1_outputs` from `memories_<number>.sqlite` in the source root.
- `instructions` lists file paths and `skills` lists folders containing `<name>/SKILL.md`, both relative to the source. Use `"."` for the source directory itself. List hidden collections such as `skills/.system` explicitly. Symlinks to the same file share one entry.
- `projects.repositories` lists Git repository patterns. Memento applies `projects.instructions` and `projects.skills` to each match, to directories passed on the command line and, when `current_directory` is true, to the working directory.
- `plugins` lists trusted Memento plugin directories in order of precedence. `@bundle/` refers to the app’s `Contents` directory.

## Editing

The document you read is also the editor. Memento keeps the text in a hidden Neovim (`nvim --embed --clean`, so without your configuration) and draws it as it draws every document. Vim's modes, motions, operators, registers, undo and `:` commands all work. Codex database rows and the issues page stay read-only, and so does everything when `nvim` is not installed.

- After you click a row in the list, keys go to the document at once; **↑** and **↓** still move through the list. Click the text or press **Enter** to give the document every key.
- The line above the title shows the mode when it is not Normal, and **Unsaved** when the buffer has edits. `:` commands, searches and Neovim's messages appear in a bar under the document.
- **⌘S** or `:w` saves. **⌘Z** and **⇧⌘Z** undo and redo, **⌘V** pastes, **⌘A** selects everything and **⌘C** copies the visual selection. Yanks and deletes also go to the system clipboard.
- Click to place the cursor and drag to select. Double-click selects a word; triple-click selects a line. Clicking a link still follows it.
- **⌘K** opens the command palette: Save, Commit, Open in chat, Commit with a generated message, Find and Refresh. Type to filter, **↑** and **↓** to move, **Enter** to run.
- **Commit** appears for a file inside a Git repository and needs no plugin. Save the file first, then type the message and press **Enter**. Memento commits that file alone on the current branch and does not push.
- Quitting or closing the window asks before it drops unsaved edits. `:q` restarts the hidden Neovim.

Two limits: search does not highlight its matches (the cursor jumps to them), and commands that depend on the window's size or wrapping (`H`, `L`, `zz`, `Ctrl-E`, `gj`) act on Neovim's hidden window, not on the text as drawn.

## Agent chat

**Open in chat** opens a panel on the right for the file you are editing. Pick Claude Code or Codex at the top. The panel shows only the file's path. The agent starts at once: it receives the buffer text and the diff between the buffer and the saved file, and it finishes the edits you started: your unsaved edits, or your saved changes that are not committed yet. Then type a note to steer it, or press **Enter** on an empty input to ask it to finish your edits again. **Stop** interrupts a turn; the conversation continues with the next message.

The agent changes the Neovim buffer only, through buffer tools. It cannot write files: Claude Code runs with `Read`, `Grep` and `Glob` only, and Codex runs in its read-only sandbox. You see the edits in the document, undo them with `u`, and save when you are satisfied. When you ask the agent to commit, its commit tool saves the buffer and commits that file alone with the agent's message on the current branch. It does not push. There is one chat per file, and it ends when you open another file.

**Commit with a generated message** appears for a file inside a Git repository. Save the file first. The agent picked in the panel writes the message from the file's diff, and Memento commits that file alone on the current branch. It does not push.

## Plugins

The chat and **Commit with a generated message** come from the bundled `agent` plugin (`plugins/agent`). By default Memento loads plugins from `~/.config/memento/plugins/<name>/` and from `Contents/Resources/plugins/<name>/` inside the app; the first one with a given name wins. A plugin is a directory with a `plugin.json`:

```json
{
  "name": "Agent",
  "command": "./memento-agent",
  "args": ["serve"],
  "commands": [
    { "id": "open-chat", "title": "Open in chat", "when": "file" },
    { "id": "commit", "title": "Commit with a generated message", "when": "git" }
  ]
}
```

`when` is `file` (a file is open for editing), `git` (that file is in a Git repository) or absent (always). The commands appear in the palette. Memento starts the program when a command first runs and exchanges one JSON object per line over its standard input and output.

Memento sends:

- `{"type":"command","id":…,"file":{"path":…,"repo":…,"nvim":…}}`: a palette command ran. `nvim` is the socket of the running Neovim, and `repo` is the repository root or `null`.
- `{"type":"chat","text":…}`, `{"type":"agent","id":…}`, `{"type":"stop"}`: the user sent a message, picked an agent or pressed Stop in the panel.
- `{"type":"file-closed"}`: the chat's file is no longer open.

The plugin sends:

- `{"type":"chat-open","title":…,"agents":[{"id":…,"title":…}],"agent":…}` to open the panel, and `{"type":"chat-closed"}` to close it.
- `{"type":"chat-message","role":"user|assistant|tool|error","text":…}` and `{"type":"chat-busy","busy":true|false}`.
- `{"type":"notice","text":…}` for a status line under the document.

## Reading

- **⌘F** focuses search. **⌘]** and **⌘[** move through results, including while searching. After clicking a row, **↓** and **↑** also move the selection.
- **⌘R** or **Refresh** rereads the sources. The list is virtualized and indexing and search run off the UI thread.
- **Click an underlined file link** to read that file inside Memento, even if it is not indexed. Relative links start in the document’s directory. Absolute paths, `~/` paths, `file:` URLs and Markdown reference links also work. Choose **‹ Back** to return without losing your search. Local links open the file, not a particular heading or line. Relative paths in database rows have no document directory.
- Right-click a result in the left list, a source path above the text, or a file link in the document and choose **Copy file path**. This copies the absolute path without opening the file. If a result has several source paths, choose the one to copy. On a web link, choose **Copy link address** instead.
- To remove an indexed file, right-click its result or source path and choose **Move to Trash…**. If several paths are listed, choose one. Confirm the full path; Memento moves that item to the macOS Trash and refreshes the list. You can restore it from Finder. For a skill, only `SKILL.md` is moved, not its folder. Database rows and document links have no Trash action.
- Click a source path above the text to open the file in Memento. For a Codex database row, clicking the database path searches its memories instead of opening the binary file. HTTP and HTTPS links open in your default browser only when clicked. Other URL schemes are not launched.
- In a read-only document, drag across text and press **⌘C** to copy just that passage. Double-click selects a word; triple-click selects a line. With the document focused, **⌘A** selects its full text. Dragging across a link selects it instead of opening it. Markdown stays visible as source. Memento never executes a linked file or fetches embedded images.

The index stays in memory. Linked files must be regular UTF-8 text files of at most 4 MiB. Memento does not import chat transcripts or write to the database tables. It writes a source file only when you save it, and a document leaves the app only when you open it in the chat. Missing optional sources are normal. Unreadable sources and Markdown files over 4 MiB appear under **View source issues**; other entries remain available.
