//! Pure-Rust tests for launcher fuzzy ranking, deterministic ordering, and cache rebuilds.

use shell_state::{
    AppEntryId, IconKey, LAUNCHER_CACHE_SCHEMA_VERSION, LauncherCacheFile, LauncherEntry,
};
use shell_win32::app_index::{
    AppIndex, load_launcher_cache, load_or_build_entries, parse_launcher_cache,
};
use smol_str::SmolStr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn entry(id: u32, name: &str, target: &str) -> LauncherEntry {
    LauncherEntry {
        id: AppEntryId(id),
        name: SmolStr::new(name),
        target_path: SmolStr::new(target),
        args: SmolStr::new(""),
        working_dir: SmolStr::new(""),
        icon_key: IconKey::from_path(target),
    }
}

fn sample_entries() -> Vec<LauncherEntry> {
    vec![
        entry(
            0,
            "Windows Terminal",
            r"C:\Windows\System32\WindowsTerminal.exe",
        ),
        entry(
            1,
            "Settings",
            r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe",
        ),
        entry(2, "Notepad", r"C:\Windows\System32\notepad.exe"),
        entry(3, "Calculator", r"C:\Windows\System32\calc.exe"),
        entry(4, "Command Prompt", r"C:\Windows\System32\cmd.exe"),
        entry(5, "Task Manager", r"C:\Windows\System32\Taskmgr.exe"),
    ]
}

fn unique_cache_path(label: &str) -> PathBuf {
    let unique = FILE_COUNTER.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir().join(format!(
        "winshell-launcher-cache-{label}-{}-{unique}.json",
        std::process::id()
    ))
}

#[test]
fn fuzzy_search_ranks_windows_terminal_above_settings() {
    let mut index = AppIndex::new(sample_entries());
    let hits = index.search("term", 10);
    assert!(!hits.is_empty(), "expected fuzzy hits for 'term'");
    assert_eq!(hits[0].name.as_str(), "Windows Terminal");
    assert!(
        hits.iter().all(|hit| hit.name.as_str() != "Settings"),
        "'Settings' does not contain the letters of 'term'"
    );
    // All hits carry the original entry ids and non-zero nucleo scores.
    assert_eq!(hits[0].id, AppEntryId(0));
    assert!(hits[0].score > 0);

    // Limit is honored and results are deterministic across calls.
    let limited_first = index.search("term", 1);
    let limited_second = index.search("term", 1);
    assert_eq!(limited_first.len(), 1);
    assert_eq!(limited_first, limited_second);
    assert_eq!(limited_first[0].name.as_str(), "Windows Terminal");

    // A query with no matching characters yields no hits.
    assert!(index.search("zzzzzz", 5).is_empty());

    // nucleo uses smart-case: a lowercase query matches case-insensitively, while a
    // query with uppercase letters matches those letters case-sensitively.
    let lowercase = index.search("terminal", 5);
    let controlled_case = index.search("Term", 5);
    assert!(!lowercase.is_empty());
    assert_eq!(lowercase[0].name.as_str(), "Windows Terminal");
    assert!(!controlled_case.is_empty());
    assert_eq!(controlled_case[0].name.as_str(), "Windows Terminal");
}

#[test]
fn empty_query_returns_top_deterministic_entries() {
    let mut index = AppIndex::new(sample_entries());
    let hits = index.search("", 3);
    let names: Vec<&str> = hits.iter().map(|hit| hit.name.as_str()).collect();
    assert_eq!(names, vec!["Calculator", "Command Prompt", "Notepad"]);
    assert!(hits.iter().all(|hit| hit.score == 0));
    assert_eq!(hits[0].id, AppEntryId(3));

    // Whitespace-only behaves like an empty query.
    let whitespace = index.search("   ", 3);
    assert_eq!(whitespace, hits);

    // Repeated calls are identical.
    assert_eq!(index.search("", 3), hits);
    assert_eq!(index.search("", 0).len(), 0);

    // Mixed-case names sort case-insensitively.
    let mut mixed = AppIndex::new(vec![
        entry(0, "beta", "b.exe"),
        entry(1, "Alpha", "a.exe"),
        entry(2, "gamma", "g.exe"),
    ]);
    let names: Vec<String> = mixed
        .search("", 10)
        .into_iter()
        .map(|hit| hit.name.to_string())
        .collect();
    assert_eq!(names, vec!["Alpha", "beta", "gamma"]);
}

#[test]
fn entry_lookup_and_metadata() {
    let index = AppIndex::new(sample_entries());
    assert_eq!(index.len(), 6);
    assert!(!index.is_empty());
    assert_eq!(
        index.entry(AppEntryId(2)).map(|e| e.name.as_str()),
        Some("Notepad")
    );
    assert!(index.entry(AppEntryId(99)).is_none());
    assert_eq!(index.entries_shared().len(), 6);
}

#[test]
fn stale_cache_schema_version_triggers_clean_rebuild() {
    let path = unique_cache_path("stale");

    // Write a cache file with a stale schema_version (2) and bogus entry.
    let stale = LauncherCacheFile {
        schema_version: 2,
        entries: vec![entry(0, "Stale Entry", "stale.exe")],
    };
    std::fs::write(&path, serde_json::to_string(&stale).unwrap()).unwrap();
    assert!(parse_launcher_cache(&serde_json::to_string(&stale).unwrap()).is_none());
    assert!(load_launcher_cache(&path).is_none());

    // First load: builder runs and the stale cache is replaced with schema_version 1.
    let fresh = vec![entry(0, "Fresh Entry", "fresh.exe")];
    let (entries, rebuilt) = load_or_build_entries(Some(&path), || fresh.clone());
    assert!(rebuilt, "stale cache must trigger a rebuild");
    assert_eq!(entries, fresh);

    let rewritten = load_launcher_cache(&path).expect("rewritten cache loads");
    assert_eq!(rewritten.schema_version, LAUNCHER_CACHE_SCHEMA_VERSION);
    assert_eq!(rewritten.entries, fresh);

    // Second load: valid cache is used without calling the builder.
    let (entries_again, rebuilt_again) = load_or_build_entries(Some(&path), || {
        panic!("builder must not be called when cache schema_version == 1");
    });
    assert!(!rebuilt_again);
    assert_eq!(entries_again, fresh);

    let _ = std::fs::remove_file(&path);
}

#[test]
fn corrupt_or_missing_cache_triggers_clean_rebuild() {
    let path = unique_cache_path("corrupt");
    std::fs::write(&path, "{ not valid json").unwrap();
    assert!(load_launcher_cache(&path).is_none());

    let fresh = vec![entry(0, "Notepad", r"C:\Windows\System32\notepad.exe")];
    let (entries, rebuilt) = load_or_build_entries(Some(&path), || fresh.clone());
    assert!(rebuilt);
    assert_eq!(entries, fresh);
    let _ = std::fs::remove_file(&path);

    // Missing file: rebuild too.
    let missing = unique_cache_path("missing");
    let (entries, rebuilt) = load_or_build_entries(Some(&missing), || fresh.clone());
    assert!(rebuilt);
    assert_eq!(entries, fresh);
    let _ = std::fs::remove_file(&missing);

    // None path: always builds without touching the filesystem.
    let (entries, rebuilt) = load_or_build_entries(None, || fresh.clone());
    assert!(rebuilt);
    assert_eq!(entries, fresh);
}

#[test]
fn parse_cache_rejects_wrong_version_and_corrupt_json() {
    let valid_v1 = LauncherCacheFile::new(vec![entry(0, "Terminal", "wt.exe")]);
    let json = serde_json::to_string(&valid_v1).unwrap();
    assert_eq!(parse_launcher_cache(&json), Some(valid_v1));

    let wrong_version = json.replace("\"schema_version\":1", "\"schema_version\":2");
    assert!(parse_launcher_cache(&wrong_version).is_none());
    assert!(parse_launcher_cache("not json at all").is_none());
    assert!(parse_launcher_cache("{\"schema_version\":1}").is_none());
}
