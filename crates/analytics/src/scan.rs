//! Finds the session logs, re-parses only the ones that changed since the last scan, and
//! returns every record. Nothing runs unless `run` is called.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use usage_meter_core::model::ServiceId;

use crate::parse::{self, Parsed};
use crate::record::Record;

/// Bump when the parser or the record layout changes; a mismatched cache is discarded.
const CACHE_VERSION: u32 = 1;
const MAX_DEPTH: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sources {
    /// `~/.claude/projects`
    pub claude: PathBuf,
    /// `~/.codex/sessions`
    pub codex: PathBuf,
}

impl Sources {
    pub fn default_locations() -> Option<Self> {
        let home = dirs::home_dir()?;
        Some(Self {
            claude: home.join(".claude").join("projects"),
            codex: home.join(".codex").join("sessions"),
        })
    }
}

/// `%APPDATA%\usage-meter\analytics-cache.json`, next to `config.toml`.
pub fn default_cache_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_default()
        .join("usage-meter")
        .join("analytics-cache.json")
}

#[derive(Debug, Default)]
pub struct Scan {
    pub records: Vec<Record>,
    /// Lines that looked like usage data but could not be read.
    pub skipped: u32,
    pub files: usize,
    /// Files parsed in this run; the rest came from the cache.
    pub reparsed: usize,
}

#[derive(Serialize, Deserialize, Default)]
struct Cache {
    version: u32,
    files: BTreeMap<String, Entry>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    size: u64,
    mtime_ms: i64,
    skipped: u32,
    records: Vec<Record>,
}

#[derive(Clone)]
struct Source {
    path: PathBuf,
    service: ServiceId,
    size: u64,
    mtime_ms: i64,
}

/// Scans both sources. Unchanged files (same size and mtime) come from `cache_path`; the cache
/// is rewritten afterwards so that deleted logs drop out of it.
pub fn run(sources: &Sources, cache_path: &Path) -> anyhow::Result<Scan> {
    let found = discover(sources);
    let mut cache = load_cache(cache_path);

    let (cached, changed): (Vec<_>, Vec<_>) = found.iter().partition(|source| {
        let key = key_of(&source.path);
        cache
            .files
            .get(&key)
            .is_some_and(|e| e.size == source.size && e.mtime_ms == source.mtime_ms)
    });

    let parsed = parse_parallel(&changed);

    let mut scan = Scan {
        files: found.len(),
        reparsed: parsed.len(),
        ..Scan::default()
    };
    let mut next = BTreeMap::new();
    for source in &cached {
        let key = key_of(&source.path);
        if let Some(entry) = cache.files.remove(&key) {
            next.insert(key, entry);
        }
    }
    for (source, parsed) in parsed {
        next.insert(
            key_of(&source.path),
            Entry {
                size: source.size,
                mtime_ms: source.mtime_ms,
                skipped: parsed.skipped,
                records: parsed.records,
            },
        );
    }
    for entry in next.values() {
        scan.skipped += entry.skipped;
        scan.records.extend(entry.records.iter().cloned());
    }

    save_cache(
        cache_path,
        &Cache {
            version: CACHE_VERSION,
            files: next,
        },
    )?;
    Ok(scan)
}

fn discover(sources: &Sources) -> Vec<Source> {
    let mut out = Vec::new();
    walk(&sources.claude, ServiceId::Claude, 0, &mut out);
    walk(&sources.codex, ServiceId::Codex, 0, &mut out);
    out
}

fn walk(dir: &Path, service: ServiceId, depth: usize, out: &mut Vec<Source>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            walk(&path, service, depth + 1, out);
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let wanted = match service {
            ServiceId::Claude => name.ends_with(".jsonl"),
            ServiceId::Codex => name.starts_with("rollout-") && name.ends_with(".jsonl"),
            ServiceId::Agy => false,
        };
        if !wanted {
            continue;
        }
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as i64);
        out.push(Source {
            path,
            service,
            size: meta.len(),
            mtime_ms,
        });
    }
}

/// Parses the changed files on a few threads. Files that cannot be read are left out, so they
/// are retried next time.
fn parse_parallel(changed: &[&Source]) -> Vec<(Source, Parsed)> {
    if changed.is_empty() {
        return Vec::new();
    }
    let threads = std::thread::available_parallelism()
        .map_or(2, |n| n.get())
        .min(8)
        .min(changed.len());
    let chunk = changed.len().div_ceil(threads);
    std::thread::scope(|scope| {
        let handles: Vec<_> = changed
            .chunks(chunk)
            .map(|part| {
                scope.spawn(move || {
                    part.iter()
                        .filter_map(|source| {
                            let text = std::fs::read_to_string(&source.path).ok()?;
                            let parsed = match source.service {
                                ServiceId::Claude => parse::parse_claude(&text),
                                ServiceId::Codex => {
                                    let stem = source
                                        .path
                                        .file_stem()
                                        .map(|s| s.to_string_lossy().into_owned())
                                        .unwrap_or_default();
                                    parse::parse_codex(&text, &stem)
                                }
                                ServiceId::Agy => return None,
                            };
                            Some(((*source).clone(), parsed))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    })
}

fn key_of(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn load_cache(path: &Path) -> Cache {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Cache>(&text).ok())
        .filter(|cache| cache.version == CACHE_VERSION)
        .unwrap_or_else(|| Cache {
            version: CACHE_VERSION,
            files: BTreeMap::new(),
        })
}

/// Writes to a temporary file and renames it over the old cache, so a crash never leaves a
/// half-written file behind.
fn save_cache(path: &Path, cache: &Cache) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(cache)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}
