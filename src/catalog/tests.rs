use super::*;
use rusqlite::Connection;
use std::os::unix::fs::symlink;
use tempfile::{TempDir, tempdir};

fn fixture() -> (TempDir, Locations) {
    let dir = tempdir().unwrap();
    let home = dir.path().to_owned();
    let paths = Locations {
        cwd: None,
        bundle: Some(home.join("App/Contents")),
        projects: vec![],
        home,
    };
    (dir, paths)
}

fn file(path: PathBuf, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn scans_only_recognized_sources_and_searches_linked_paths_once() {
    let (_dir, p) = fixture();
    file(
        p.home.join(".claude/projects/demo/memory/topic.md"),
        "---\nname: Branch policy\n---\nRebase locally.",
    );
    file(
        p.home.join(".claude/projects/demo/session.jsonl"),
        "not memory",
    );
    file(p.home.join(".codex/memories/MEMORY.md"), "# Compiled notes");
    file(p.home.join(".claude/CLAUDE.md"), "# Global instruction");
    let project = p.home.join("development/repos/owner/repo");
    fs::create_dir_all(project.join(".git")).unwrap();
    file(project.join("AGENTS.md"), "# Repo instruction");
    file(
        p.home.join(".agents/skills/navigate/SKILL.md"),
        "# Navigate",
    );
    fs::create_dir_all(p.home.join(".pi/agent/skills")).unwrap();
    symlink(
        p.home.join(".agents/skills/navigate"),
        p.home.join(".pi/agent/skills/alias"),
    )
    .unwrap();
    symlink(
        p.home.join(".claude/projects/demo/memory"),
        p.home.join(".claude/projects/demo/memory/loop"),
    )
    .unwrap();
    let catalog = load(&p);
    assert!(catalog.issues.is_empty());
    assert_eq!(catalog.entries.len(), 5);
    let found = catalog.matches("claude REBASE", Some(Kind::Memory));
    assert_eq!(catalog.entries[found[0]].title, "Branch policy");
    assert!(catalog.matches("rebase", Some(Kind::Skill)).is_empty());
    assert_eq!(catalog.matches("", Some(Kind::Instruction)).len(), 2);
    let linked = &catalog.entries[catalog.matches("alias navigate", Some(Kind::Skill))[0]];
    assert_eq!(linked.sources.len(), 2);
}

#[test]
fn reads_live_and_checkpointed_codex_with_a_quoted_path() {
    let (_dir, p) = fixture();
    file(
        p.config_path(),
        r##"{"sources":[{"path":"~/Codex #1?","codex_databases":true}]}"##,
    );
    let root = p.home.join("Codex #1?");
    fs::create_dir_all(&root).unwrap();
    let db = root.join("memories_1.sqlite");
    let writer = Connection::open(&db).unwrap();
    writer.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE stage1_outputs(thread_id TEXT, rollout_slug TEXT, raw_memory TEXT, rollout_summary TEXT, source_updated_at INTEGER); INSERT INTO stage1_outputs VALUES ('thread-1',NULL,'raw note','summary note',100), ('thread-2','Empty','','',101);").unwrap();
    for catalog in [load(&p), {
        drop(writer);
        load(&p)
    }] {
        assert!(catalog.issues.is_empty(), "{:?}", catalog.issues);
        assert_eq!(catalog.entries.len(), 1);
        assert_eq!(
            catalog.matches("raw summary thread-1", Some(Kind::Memory)),
            vec![0]
        );
        assert!(
            catalog.entries[0]
                .context
                .ends_with("stage1_outputs / thread-1")
        );
        assert_eq!(Path::new(&catalog.entries[0].sources[0]), db);
    }
    assert!(!db.with_extension("sqlite-wal").exists());
}

#[test]
fn linked_files_need_not_be_indexed_and_binary_files_are_rejected() {
    let (dir, _) = fixture();
    let path = dir.path().join("notes.txt");
    file(path.clone(), "# Local notes\n[Follow](index.md)");
    let entry = Entry::linked(&path).unwrap();
    assert_eq!(entry.title, "Local notes");
    assert_eq!(entry.kind, Kind::LinkedFile);
    assert_eq!(entry.links()[0].target, "index.md");
    file(path.clone(), "a\0b");
    assert!(Entry::linked(&path).is_err());
    assert!(Entry::linked(dir.path()).is_err());
}

#[test]
fn missing_roots_are_empty_and_bad_sources_do_not_hide_good_entries() {
    let (_dir, p) = fixture();
    let empty = load(&p);
    assert!(empty.entries.is_empty() && empty.issues.is_empty());
    file(p.home.join(".codex/memories_1.sqlite"), "not sqlite");
    file(p.home.join(".pi/agent/skills/test/SKILL.md"), "# Good");
    let partial = load(&p);
    assert_eq!(partial.entries.len(), 1);
    assert_eq!(partial.issues.len(), 1);
    assert!(partial.issues[0].contains("memories_1.sqlite"));
}

#[test]
fn discovers_configured_skill_roots_on_refresh() {
    let (_dir, p) = fixture();
    let installed = p.home.join("custom/plugins");
    let source = p.home.join("source");
    for dir in [
        source.join("cleanup"),
        source.join("login"),
        installed.join("merge"),
        installed.join(".installing-example"),
    ] {
        file(dir.join("index.ts"), "export {};");
        file(dir.join("skills/one/SKILL.md"), "# One");
    }
    file(
        installed.join("other/skills/extra/SKILL.md"),
        "# Missing entry point",
    );
    symlink(source.join("cleanup"), installed.join("cleanup")).unwrap();
    file(p.home.join("local/notes/SKILL.md"), "# Notes");
    assert!(load(&p).entries.is_empty());
    let config = p.config_path();
    file(
        config.clone(),
        r#"{"sources":[
            {"path":"~/custom/plugins/*","label":"Passe plugin","requires":"index.ts","skills":["skills"]},
            {"path":"~/source/*","label":"Source","skills":["skills"]},
            {"path":"~/local","label":"Local","skills":["."]}
        ]}"#,
    );
    let catalog = load(&p);
    assert!(catalog.issues.is_empty());
    assert_eq!(catalog.entries.len(), 4);
    let matches = catalog.matches("passe cleanup", Some(Kind::Skill));
    assert_eq!(matches.len(), 1);
    let entry = &catalog.entries[matches[0]];
    assert_eq!(entry.context, "Passe plugin cleanup");
    assert_eq!(entry.sources.len(), 2);
    assert_eq!(catalog.matches("source login", None).len(), 1);
    assert_eq!(catalog.matches("plugin merge", None).len(), 1);
    file(config, "{}");
    assert!(load(&p).entries.is_empty());
}

#[test]
fn broken_config_reports_the_error_without_scanning_other_folders() {
    let (_dir, p) = fixture();
    file(p.home.join(".pi/agent/skills/test/SKILL.md"), "# Private");
    file(p.config_path(), "invalid");
    let catalog = load(&p);
    assert!(catalog.entries.is_empty());
    assert_eq!(catalog.issues.len(), 1);
    assert!(catalog.issues[0].contains("config.json"));
    assert!(p.plugin_roots().is_empty());
}

#[test]
fn config_replaces_every_default_and_controls_project_discovery() {
    let (_dir, mut p) = fixture();
    p.cwd = Some(p.home.join("current"));
    p.projects.push(p.home.join("explicit"));
    for path in [
        ".claude/CLAUDE.md",
        ".codex/memories/notes.md",
        ".codex/skills/.system/one/SKILL.md",
        ".agents/skills/one/SKILL.md",
        "development/repos/owner/repo/AGENTS.md",
        "current/AGENTS.md",
        "explicit/AGENTS.md",
        "custom/topics/demo/notes/session.md",
        "custom/rules/TEAM.md",
        "custom/tools/test/SKILL.md",
        "code/repo/policy.md",
        "code/repo/tools/debug/SKILL.md",
        "code/other/policy.md",
        "current/policy.md",
        "explicit/policy.md",
    ] {
        file(p.home.join(path), path);
    }
    file(p.home.join("development/repos/owner/repo/.git"), "");
    file(p.home.join("code/repo/.git"), "");
    assert_eq!(load(&p).entries.len(), 7);
    assert_eq!(p.plugin_roots().len(), 2);
    file(
        p.config_path(),
        r#"{
            "sources": [{
                "path": "~/custom",
                "memories": ["topics/*/notes"],
                "instructions": ["rules/TEAM.md"],
                "skills": ["tools"]
            }],
            "projects": {
                "repositories": ["~/code/*"],
                "instructions": ["policy.md"],
                "skills": ["tools"]
            },
            "plugins": ["~/extensions", "@bundle/extras"]
        }"#,
    );
    let catalog = load(&p);
    assert!(catalog.issues.is_empty());
    assert_eq!(catalog.entries.len(), 6);
    assert_eq!(catalog.matches("demo", Some(Kind::Memory)).len(), 1);
    assert_eq!(catalog.matches("team", Some(Kind::Instruction)).len(), 1);
    assert_eq!(catalog.matches("explicit policy", None).len(), 1);
    assert_eq!(catalog.matches("tools", Some(Kind::Skill)).len(), 2);
    assert_eq!(catalog.matches("repo policy", None).len(), 1);
    assert_eq!(
        p.plugin_roots(),
        [
            p.home.join("extensions"),
            p.home.join("App/Contents/extras")
        ]
    );
    file(p.config_path(), "{}");
    assert!(load(&p).entries.is_empty());
    assert!(p.plugin_roots().is_empty());
}
