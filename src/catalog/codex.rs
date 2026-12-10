use super::{Entry, Kind};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;
use url::Url;

pub(super) fn read(path: &Path) -> Result<Vec<Entry>, Box<dyn std::error::Error>> {
    let mut uri = Url::from_file_path(path.canonicalize()?).map_err(|_| "invalid database path")?;
    uri.query_pairs_mut().append_pair("mode", "ro");
    let sidecar = |suffix: &str| Path::new(&format!("{}{suffix}", path.display())).exists();
    if !sidecar("-wal") && !sidecar("-shm") && !sidecar("-journal") {
        uri.query_pairs_mut().append_pair("immutable", "1");
    } else if sidecar("-wal") && !sidecar("-shm") {
        return Err(
            "WAL has no shared-memory file; refresh after Codex opens or checkpoints it".into(),
        );
    }
    let conn = Connection::open_with_flags(
        uri.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    let mut query = conn.prepare("SELECT thread_id, rollout_slug, raw_memory, rollout_summary, source_updated_at FROM stage1_outputs")?;
    let mut rows = query.query([])?;
    let mut entries = Vec::new();
    while let Some(row) = rows.next()? {
        let thread: String = row.get(0)?;
        let slug: Option<String> = row.get(1)?;
        let raw: Option<String> = row.get(2)?;
        let summary: Option<String> = row.get(3)?;
        let body = match (
            raw.filter(|s| !s.trim().is_empty()),
            summary.filter(|s| !s.trim().is_empty()),
        ) {
            (Some(raw), Some(summary)) => format!("{raw}\n\n# Rollout summary\n\n{summary}"),
            (Some(text), None) | (None, Some(text)) => text,
            (None, None) => continue,
        };
        let title = slug
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| thread.clone());
        let source = path.display().to_string();
        let updated: i64 = row.get(4)?;
        let mut entry = Entry::new(
            Kind::Memory,
            title,
            format!("Codex / stage1_outputs / {thread}"),
            source,
            body,
            updated.max(0) as u64,
        );
        entry.database_row = true;
        entries.push(entry);
    }
    Ok(entries)
}
