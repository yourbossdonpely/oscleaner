// OS Cleaner v0.2 — directory scanner with hardlink-aware sizing,
// largest/oldest tracking, and hash-based duplicate detection.
// Each unique file is counted once, however many names point at it
// (the WinSxS lesson). Symlinks are never followed.
// Learn more about Tauri commands at https://tauri.app/develop/calling-rust/

use jwalk::WalkDir;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const TOP_N: usize = 100;
const DUP_GROUP_CAP: usize = 500;
const DUP_FILES_CAP: usize = 100;

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
struct Agg {
    size: u64,
    files: u64,
    dirs: u64,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    name: String,
    path: String,
    size: u64,
    modified: u64,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ScanNode {
    name: String,
    path: String,
    size: u64,
    files: u64,
    dirs: u64,
    errors: u64,
    largest: Vec<FileEntry>,
    oldest: Vec<FileEntry>,
    children: Vec<ScanNode>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DupGroup {
    hash: String,
    size: u64,
    files: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DupReport {
    groups: Vec<DupGroup>,
    errors: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Roots {
    roots: Vec<String>,
    home: String,
    temp: String,
    os: String,
}

fn unix_secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Stable identity for a file: (volume, file index).
/// `None` means "no identity available" — count normally.
#[cfg(windows)]
fn file_id(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let f = std::fs::File::open(path).ok()?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let handle = f.as_raw_handle() as HANDLE;
    let ok = unsafe { GetFileInformationByHandle(handle, &mut info as *mut _) };
    if ok == 0 {
        return None;
    }
    let index = ((info.nFileIndexHigh as u64) << 32) | (info.nFileIndexLow as u64);
    Some((info.dwVolumeSerialNumber as u64, index))
}

#[cfg(unix)]
fn file_id(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let md = path.metadata().ok()?;
    Some((md.dev(), md.ino()))
}

#[cfg(not(any(windows, unix)))]
fn file_id(_path: &Path) -> Option<(u64, u64)> {
    None
}

fn node_name(path: &Path) -> String {
    path.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn file_entry(path: &Path, size: u64, modified: u64) -> FileEntry {
    FileEntry {
        name: node_name(path),
        path: path.to_string_lossy().into_owned(),
        size,
        modified,
    }
}

fn scan_path(root: &Path) -> Result<ScanNode, String> {
    let root_md = root
        .metadata()
        .map_err(|e| format!("Cannot read {}: {e}", root.display()))?;
    if root_md.is_file() {
        return Ok(ScanNode {
            name: node_name(root),
            path: root.to_string_lossy().into_owned(),
            size: root_md.len(),
            files: 1,
            dirs: 0,
            errors: 0,
            largest: vec![],
            oldest: vec![],
            children: vec![],
        });
    }
    if !root_md.is_dir() {
        return Err(format!("Not a file or folder: {}", root.display()));
    }

    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut buckets: HashMap<PathBuf, Agg> = HashMap::new();
    let mut largest: BinaryHeap<Reverse<(u64, u64, PathBuf)>> = BinaryHeap::new();
    let mut oldest: BinaryHeap<(SystemTime, PathBuf, u64)> = BinaryHeap::new();
    let mut total = Agg::default();
    let mut errors: u64 = 0;

    for entry in WalkDir::new(root)
        .min_depth(1)
        .follow_links(false)
        .into_iter()
    {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => {
                errors += 1;
                continue;
            }
        };
        let ftype = entry.file_type();
        if ftype.is_symlink() {
            continue;
        }
        let rel = match entry.path().strip_prefix(root) {
            Ok(r) => r.to_path_buf(),
            Err(_) => continue,
        };
        let top: PathBuf = match rel.components().next() {
            Some(c) => root.join(c),
            None => continue,
        };
        let agg = buckets.entry(top).or_default();
        if ftype.is_dir() {
            total.dirs += 1;
            agg.dirs += 1;
        } else if ftype.is_file() {
            let md = match entry.path().metadata() {
                Ok(m) => m,
                Err(_) => {
                    errors += 1;
                    continue;
                }
            };
            // Hardlink-aware: count each unique file once.
            if let Some(key) = file_id(&entry.path()) {
                if !seen.insert(key) {
                    continue;
                }
            }
            total.files += 1;
            total.size += md.len();
            agg.files += 1;
            agg.size += md.len();
            // Track largest files (min-heap on size, capped).
            let mtime = md.modified().map(unix_secs).unwrap_or(0);
            if largest.len() < TOP_N {
                largest.push(Reverse((md.len(), mtime, entry.path())));
            } else if let Some(Reverse((smallest, _, _))) = largest.peek() {
                if md.len() > *smallest {
                    largest.pop();
                    largest.push(Reverse((md.len(), mtime, entry.path())));
                }
            }
            // Track oldest files (max-heap on mtime, capped).
            if let Ok(mtime_t) = md.modified() {
                if oldest.len() < TOP_N {
                    oldest.push((mtime_t, entry.path(), md.len()));
                } else if let Some((newest, _, _)) = oldest.peek() {
                    if mtime_t < *newest {
                        oldest.pop();
                        oldest.push((mtime_t, entry.path(), md.len()));
                    }
                }
            }
        }
        // sockets, pipes, and other special files: ignored deliberately.
    }

    let mut children: Vec<ScanNode> = buckets
        .into_iter()
        .map(|(p, a)| ScanNode {
            name: node_name(&p),
            path: p.to_string_lossy().into_owned(),
            size: a.size,
            files: a.files,
            dirs: a.dirs,
            errors: 0,
            largest: vec![],
            oldest: vec![],
            children: vec![],
        })
        .collect();
    children.sort_by(|a, b| b.size.cmp(&a.size));

    let mut largest: Vec<FileEntry> = largest
        .into_iter()
        .map(|Reverse((size, modified, p))| file_entry(&p, size, modified))
        .collect();
    largest.sort_by(|a, b| b.size.cmp(&a.size));
    let mut oldest: Vec<FileEntry> = oldest
        .into_iter()
        .map(|(t, p, size)| file_entry(&p, size, unix_secs(t)))
        .collect();
    oldest.sort_by(|a, b| a.modified.cmp(&b.modified));

    Ok(ScanNode {
        name: node_name(root),
        path: root.to_string_lossy().into_owned(),
        size: total.size,
        files: total.files,
        dirs: total.dirs,
        errors,
        largest,
        oldest,
        children,
    })
}

fn hash_file(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

#[tauri::command]
fn scan_dir(path: String) -> Result<ScanNode, String> {
    scan_path(Path::new(&path))
}

#[tauri::command]
fn list_roots() -> Roots {
    #[cfg(windows)]
    let roots: Vec<String> = ('C'..='Z')
        .map(|c| format!("{c}:\\"))
        .filter(|p| Path::new(p).exists())
        .collect();
    #[cfg(not(windows))]
    let roots = vec!["/".to_string()];
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    Roots {
        roots,
        home,
        temp: std::env::temp_dir().to_string_lossy().into_owned(),
        os: std::env::consts::OS.to_string(),
    }
}

#[tauri::command]
fn find_duplicates(path: String) -> Result<DupReport, String> {
    let root = Path::new(&path);
    let md = root
        .metadata()
        .map_err(|e| format!("Cannot read {}: {e}", root.display()))?;
    if !md.is_dir() {
        return Err(format!("Pick a folder: {}", root.display()));
    }
    // Phase 1: group by size (cheap). Hardlinks collapse to one entry.
    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut errors: u64 = 0;
    for entry in WalkDir::new(root)
        .min_depth(1)
        .follow_links(false)
        .into_iter()
    {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => {
                errors += 1;
                continue;
            }
        };
        let ftype = entry.file_type();
        if !ftype.is_file() || ftype.is_symlink() {
            continue;
        }
        let p = entry.path();
        let len = match p.metadata() {
            Ok(m) => m.len(),
            Err(_) => {
                errors += 1;
                continue;
            }
        };
        if len == 0 {
            continue;
        }
        if let Some(key) = file_id(&p) {
            if !seen.insert(key) {
                continue;
            }
        }
        by_size.entry(len).or_default().push(p);
    }
    // Phase 2: hash only same-size candidates, group by digest.
    let mut groups: Vec<DupGroup> = Vec::new();
    for (size, paths) in by_size.into_iter().filter(|(_, v)| v.len() > 1) {
        let mut by_hash: HashMap<String, Vec<String>> = HashMap::new();
        for p in paths {
            match hash_file(&p) {
                Ok(h) => {
                    by_hash
                        .entry(h)
                        .or_default()
                        .push(p.to_string_lossy().into_owned());
                }
                Err(_) => {
                    errors += 1;
                }
            }
        }
        for (hash, mut files) in by_hash.into_iter().filter(|(_, v)| v.len() > 1) {
            files.sort();
            files.truncate(DUP_FILES_CAP);
            groups.push(DupGroup { hash, size, files });
            if groups.len() >= DUP_GROUP_CAP {
                break;
            }
        }
        if groups.len() >= DUP_GROUP_CAP {
            break;
        }
    }
    groups.sort_by(|a, b| b.size.cmp(&a.size));
    Ok(DupReport { groups, errors })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashItem {
    path: String,
    ok: bool,
    error: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashReport {
    results: Vec<TrashItem>,
    trashed: u64,
    failed: u64,
}

const TRASH_CAP: usize = 500;

/// Collapse `.` and `..` lexically (no symlink resolution).
fn lexical_normal(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut head = PathBuf::new();
    let mut parts: Vec<std::ffi::OsString> = Vec::new();
    for c in p.components() {
        match c {
            Component::Prefix(p) => head.push(p.as_os_str()),
            Component::RootDir => head.push(std::path::MAIN_SEPARATOR.to_string()),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop();
            }
            Component::Normal(s) => parts.push(s.to_os_string()),
        }
    }
    for part in parts {
        head.push(part);
    }
    head
}

/// Directories the trash command will never accept, even when asked.
fn protected_dirs() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        for c in 'C'..='Z' {
            let root = PathBuf::from(format!("{c}:\\"));
            if root.exists() {
                v.push(root);
            }
        }
        for var in ["USERPROFILE", "SystemRoot"] {
            if let Ok(h) = std::env::var(var) {
                v.push(PathBuf::from(h));
            }
        }
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Ok(h) = std::env::var(var) {
                v.push(PathBuf::from(h));
            }
        }
        if let Ok(w) = std::env::var("SystemRoot") {
            v.push(PathBuf::from(&w).join("System32"));
            v.push(PathBuf::from(&w).join("SysWOW64"));
        }
    }
    #[cfg(not(windows))]
    {
        for p in ["/", "/bin", "/sbin", "/usr", "/etc", "/System", "/Library"] {
            v.push(PathBuf::from(p));
        }
        if let Ok(h) = std::env::var("HOME") {
            v.push(PathBuf::from(h));
        }
    }
    v.into_iter().map(|p| lexical_normal(&p)).collect()
}

fn refusal(path: &str) -> Option<String> {
    let p = Path::new(path);
    if !p.is_absolute() {
        return Some("Refusing: path must be absolute".to_string());
    }
    let norm = lexical_normal(p);
    let canon = std::fs::canonicalize(p).ok();
    for prot in protected_dirs() {
        if norm == prot {
            return Some(format!("Refusing: {} is protected", prot.display()));
        }
        if let Some(c) = &canon {
            if *c == prot {
                return Some(format!(
                    "Refusing: {} resolves to protected {}",
                    path,
                    prot.display()
                ));
            }
        }
    }
    None
}

/// Move paths to the OS recycle bin / trash. Never a permanent delete.
/// Refuses protected locations, caps batch size, reports per-path results.
#[tauri::command]
fn trash_delete(paths: Vec<String>) -> Result<TrashReport, String> {
    if paths.is_empty() {
        return Err("Nothing to delete.".to_string());
    }
    if paths.len() > TRASH_CAP {
        return Err(format!("Refusing: too many at once ({} max).", TRASH_CAP));
    }
    let mut results: Vec<TrashItem> = Vec::with_capacity(paths.len());
    let mut trashed: u64 = 0;
    let mut failed: u64 = 0;
    for path in &paths {
        if let Some(reason) = refusal(path) {
            results.push(TrashItem {
                path: path.clone(),
                ok: false,
                error: reason,
            });
            failed += 1;
            continue;
        }
        match trash::delete(path) {
            Ok(()) => {
                results.push(TrashItem {
                    path: path.clone(),
                    ok: true,
                    error: String::new(),
                });
                trashed += 1;
            }
            Err(e) => {
                results.push(TrashItem {
                    path: path.clone(),
                    ok: false,
                    error: e.to_string(),
                });
                failed += 1;
            }
        }
    }
    Ok(TrashReport {
        results,
        trashed,
        failed,
    })
}

// ---- Installer orphans (Windows) ----

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct OrphanEntry {
    name: String,
    path: String,
    size: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrphanReport {
    orphans: Vec<OrphanEntry>,
    total_bytes: u64,
    scanned: u64,
    referenced: u64,
}

fn lower(p: &str) -> String {
    p.replace('/', "\\").to_lowercase()
}

fn expand_env(s: &str) -> String {
    let mut out = s.to_string();
    loop {
        let Some(a) = out.find('%') else {
            break;
        };
        let Some(rel) = out[a + 1..].find('%') else {
            break;
        };
        let b = a + 1 + rel;
        let name = out[a + 1..b].to_string();
        let val = std::env::var(&name).unwrap_or_default();
        out.replace_range(a..=b, &val);
    }
    out
}

#[cfg(windows)]
fn collect_local_packages() -> HashSet<String> {
    use winreg::enums::*;
    use winreg::RegKey;
    fn walk(key: &RegKey, out: &mut HashSet<String>) {
        if let Ok(v) = key.get_value::<String, _>("LocalPackage") {
            out.insert(lower(&expand_env(&v)));
        }
        for name in key.enum_keys().flatten() {
            if let Ok(sub) = key.open_subkey(&name) {
                walk(&sub, out);
            }
        }
    }
    let mut out = HashSet::new();
    for (hive, path) in [
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData",
        ),
        (
            HKEY_CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer",
        ),
    ] {
        if let Ok(root) = RegKey::predef(hive).open_subkey(path) {
            walk(&root, &mut out);
        }
    }
    out
}

fn find_orphans(
    cached: &[(String, PathBuf, u64)],
    referenced: &HashSet<String>,
) -> Vec<OrphanEntry> {
    let mut orphans: Vec<OrphanEntry> = cached
        .iter()
        .filter(|(norm, _, _)| !referenced.contains(norm))
        .map(|(_, p, size)| OrphanEntry {
            name: node_name(p),
            path: p.to_string_lossy().into_owned(),
            size: *size,
        })
        .collect();
    orphans.sort_by(|a, b| b.size.cmp(&a.size));
    orphans
}

#[cfg(windows)]
const INSTALLER_DIR: &str = r"C:\Windows\Installer";
#[cfg(windows)]
const ORPHAN_BACKUP_DIR: &str = r"C:\Installer-Orphans-Backup";

#[tauri::command]
fn scan_installer_orphans() -> Result<OrphanReport, String> {
    #[cfg(not(windows))]
    {
        return Err("Installer orphans: Windows only.".to_string());
    }
    #[cfg(windows)]
    {
        let dir = Path::new(INSTALLER_DIR);
        let entries =
            std::fs::read_dir(dir).map_err(|e| format!("Cannot read {}: {e}", dir.display()))?;
        let mut cached: Vec<(String, PathBuf, u64)> = Vec::new();
        for e in entries.flatten() {
            let p = e.path();
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            if ext != "msi" && ext != "msp" {
                continue;
            }
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            cached.push((lower(&p.to_string_lossy()), p, size));
        }
        let referenced = collect_local_packages();
        let scanned = cached.len() as u64;
        let orphans = find_orphans(&cached, &referenced);
        let total_bytes = orphans.iter().map(|o| o.size).sum();
        Ok(OrphanReport {
            orphans,
            total_bytes,
            scanned,
            referenced: referenced.len() as u64,
        })
    }
}

/// Move files into a backup dir. Every path must live under `allowed_root`.
fn move_paths_to_backup(
    paths: &[String],
    backup: &Path,
    allowed_root: &Path,
) -> Result<TrashReport, String> {
    if paths.is_empty() {
        return Err("Nothing to move.".to_string());
    }
    if paths.len() > TRASH_CAP {
        return Err(format!("Refusing: too many at once ({} max).", TRASH_CAP));
    }
    std::fs::create_dir_all(backup)
        .map_err(|e| format!("Cannot create {}: {e}", backup.display()))?;
    let allowed = lexical_normal(allowed_root);
    let mut results: Vec<TrashItem> = Vec::with_capacity(paths.len());
    let mut trashed: u64 = 0;
    let mut failed: u64 = 0;
    for path in paths {
        let p = Path::new(path);
        let norm = lexical_normal(p);
        if !norm.starts_with(&allowed) {
            results.push(TrashItem {
                path: path.clone(),
                ok: false,
                error: format!("Refusing: outside {}", allowed.display()),
            });
            failed += 1;
            continue;
        }
        let dest = backup.join(p.file_name().unwrap_or_default());
        match std::fs::rename(p, &dest) {
            Ok(()) => {
                results.push(TrashItem {
                    path: path.clone(),
                    ok: true,
                    error: String::new(),
                });
                trashed += 1;
            }
            Err(e) => {
                results.push(TrashItem {
                    path: path.clone(),
                    ok: false,
                    error: e.to_string(),
                });
                failed += 1;
            }
        }
    }
    Ok(TrashReport {
        results,
        trashed,
        failed,
    })
}

#[tauri::command]
fn backup_orphans(paths: Vec<String>) -> Result<TrashReport, String> {
    #[cfg(not(windows))]
    {
        let _ = paths;
        return Err("Installer orphans: Windows only.".to_string());
    }
    #[cfg(windows)]
    {
        move_paths_to_backup(&paths, Path::new(ORPHAN_BACKUP_DIR), Path::new(INSTALLER_DIR))
    }
}

#[tauri::command]
fn list_orphan_backup() -> Result<Vec<FileEntry>, String> {
    #[cfg(not(windows))]
    {
        return Err("Installer orphans: Windows only.".to_string());
    }
    #[cfg(windows)]
    {
        let dir = Path::new(ORPHAN_BACKUP_DIR);
        if !dir.exists() {
            return Ok(vec![]);
        }
        let mut out: Vec<FileEntry> = Vec::new();
        for e in std::fs::read_dir(dir)
            .map_err(|e| format!("Cannot read {}: {e}", dir.display()))?
            .flatten()
        {
            let p = e.path();
            if !e.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            let (size, modified) = e
                .metadata()
                .map(|m| (m.len(), m.modified().map(unix_secs).unwrap_or(0)))
                .unwrap_or((0, 0));
            out.push(file_entry(&p, size, modified));
        }
        out.sort_by(|a, b| b.size.cmp(&a.size));
        Ok(out)
    }
}

#[tauri::command]
fn restore_orphans(paths: Vec<String>) -> Result<TrashReport, String> {
    #[cfg(not(windows))]
    {
        let _ = paths;
        return Err("Installer orphans: Windows only.".to_string());
    }
    #[cfg(windows)]
    {
        move_paths_to_backup(
            &paths,
            Path::new(INSTALLER_DIR),
            Path::new(ORPHAN_BACKUP_DIR),
        )
    }
}

// ---- Remnant sweep ----

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RemnantEntry {
    name: String,
    path: String,
    size: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemnantReport {
    empty_dirs: Vec<RemnantEntry>,
    stale_files: Vec<RemnantEntry>,
    errors: u64,
}

const REMNANT_CAP: usize = 2000;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemnantOptions {
    root: String,
    min_age_days: u64,
}

#[tauri::command]
fn scan_remnants(options: RemnantOptions) -> Result<RemnantReport, String> {
    let min_age_days = options.min_age_days;
    let root = Path::new(&options.root);
    if !root.is_dir() {
        return Err(format!("Pick a folder: {}", root.display()));
    }
    let cutoff = SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(
            min_age_days.saturating_mul(86400),
        ))
        .unwrap_or(UNIX_EPOCH);
    let mut empty_dirs: Vec<RemnantEntry> = Vec::new();
    let mut stale_files: Vec<RemnantEntry> = Vec::new();
    let mut errors: u64 = 0;
    'walk: for entry in WalkDir::new(root)
        .min_depth(1)
        .follow_links(false)
        .into_iter()
    {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => {
                errors += 1;
                continue;
            }
        };
        let ftype = entry.file_type();
        if ftype.is_symlink() {
            continue;
        }
        if empty_dirs.len() + stale_files.len() >= REMNANT_CAP {
            break 'walk;
        }
        let p = entry.path();
        if ftype.is_dir() {
            match std::fs::read_dir(&p) {
                Ok(mut it) => {
                    if it.next().is_none() {
                        empty_dirs.push(RemnantEntry {
                            name: node_name(&p),
                            path: p.to_string_lossy().into_owned(),
                            size: 0,
                        });
                    }
                }
                Err(_) => {
                    errors += 1;
                }
            }
        } else if ftype.is_file() {
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            if ext != "tmp" && ext != "log" && ext != "bak" {
                continue;
            }
            match p.metadata() {
                Ok(m) => {
                    let old = m.modified().map(|t| t < cutoff).unwrap_or(false);
                    if old {
                        stale_files.push(RemnantEntry {
                            name: node_name(&p),
                            path: p.to_string_lossy().into_owned(),
                            size: m.len(),
                        });
                    }
                }
                Err(_) => {
                    errors += 1;
                }
            }
        }
    }
    stale_files.sort_by(|a, b| b.size.cmp(&a.size));
    Ok(RemnantReport {
        empty_dirs,
        stale_files,
        errors,
    })
}

// ---- Elevation ----

#[tauri::command]
fn is_elevated() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::IsUserAnAdmin;
        unsafe { IsUserAnAdmin() != 0 }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[tauri::command]
fn restart_elevated() -> Result<(), String> {
    #[cfg(not(windows))]
    {
        return Err("Elevation relaunch: Windows only.".to_string());
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        fn wide(s: &str) -> Vec<u16> {
            s.encode_utf16().chain(std::iter::once(0)).collect()
        }
        let exe =
            std::env::current_exe().map_err(|e| format!("No exe path: {e}"))?;
        let op = wide("runas");
        let file = wide(&exe.to_string_lossy());
        let ret = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if (ret as isize) <= 32 {
            return Err(format!(
                "Elevation relaunch failed (code {}).",
                ret as isize
            ));
        }
        Ok(())
    }
}

// ---- Stale drivers (Windows, report only in v0.5) ----

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DriverEntry {
    published: String,
    original: String,
    provider: String,
    class_name: String,
    version: String,
    size: u64,
    superseded: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverReport {
    drivers: Vec<DriverEntry>,
    total_bytes: u64,
    store_bytes: u64,
}

/// Parse `pnputil /enum-drivers` output into entries (size filled later).
fn parse_pnputil(text: &str) -> Vec<DriverEntry> {
    let mut out: Vec<DriverEntry> = Vec::new();
    let mut cur: HashMap<String, String> = HashMap::new();
    let flush = |cur: &mut HashMap<String, String>, out: &mut Vec<DriverEntry>| {
        if let Some(published) = cur.remove("Published Name") {
            out.push(DriverEntry {
                published,
                original: cur.remove("Original Name").unwrap_or_default(),
                provider: cur.remove("Provider Name").unwrap_or_default(),
                class_name: cur.remove("Class Name").unwrap_or_default(),
                version: cur.remove("Driver Version").unwrap_or_default(),
                size: 0,
                superseded: false,
            });
        }
        cur.clear();
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            flush(&mut cur, &mut out);
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            cur.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    flush(&mut cur, &mut out);
    out
}

/// Compare dotted versions numerically ("32.0.15.1" > "31.9.0").
fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let norm = |s: &str| {
        s.rsplit(',')
            .next()
            .unwrap_or(s)
            .split('.')
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    let (mut av, mut bv) = (norm(a), norm(b));
    let n = av.len().max(bv.len());
    av.resize(n, 0);
    bv.resize(n, 0);
    av.cmp(&bv).then_with(|| a.cmp(b))
}

/// Match `nv_dispi.inf` to every `nv_dispi.inf_amd64_<hash>` store dir
/// (case-insensitive; several can share one original name).
fn match_repo_dirs<'a>(original: &str, dirs: &'a [String]) -> Vec<&'a str> {
    let prefix = format!("{original}_").to_lowercase();
    dirs.iter()
        .map(String::as_str)
        .filter(|d| d.to_lowercase().starts_with(&prefix))
        .collect()
}

/// Flag all-but-newest within each (provider, class) group.
fn flag_superseded(drivers: &mut [DriverEntry]) {
    use std::collections::HashMap;
    let mut groups: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (i, d) in drivers.iter().enumerate() {
        if !d.published.to_lowercase().starts_with("oem") {
            continue;
        }
        groups
            .entry((d.provider.to_lowercase(), d.class_name.to_lowercase()))
            .or_default()
            .push(i);
    }
    for idxs in groups.values() {
        if idxs.len() < 2 {
            continue;
        }
        let mut best = idxs[0];
        for &i in &idxs[1..] {
            if compare_versions(&drivers[i].version, &drivers[best].version)
                == std::cmp::Ordering::Greater
            {
                best = i;
            }
        }
        for &i in idxs {
            if i != best {
                drivers[i].superseded = true;
            }
        }
    }
}

#[tauri::command]
fn scan_drivers() -> Result<DriverReport, String> {
    #[cfg(not(windows))]
    {
        return Err("Stale drivers: Windows only.".to_string());
    }
    #[cfg(windows)]
    {
        let out = std::process::Command::new("pnputil")
            .arg("/enum-drivers")
            .output()
            .map_err(|e| format!("pnputil failed to run: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "pnputil failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        let mut drivers = parse_pnputil(&String::from_utf8_lossy(&out.stdout));
        // One walk of the driver store: full-store total plus a per-dir
        // map joined to packages by original-name prefix.
        let repo = Path::new(r"C:\Windows\System32\DriverStore\FileRepository");
        let mut sizes: HashMap<String, u64> = HashMap::new();
        let mut store_bytes: u64 = 0;
        if let Ok(entries) = std::fs::read_dir(repo) {
            for e in entries.flatten() {
                let p = e.path();
                if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    continue;
                }
                let name = p
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let mut total: u64 = 0;
                for f in WalkDir::new(&p).min_depth(1).follow_links(false).into_iter().flatten()
                {
                    if f.file_type().is_file() {
                        total += f.path().metadata().map(|m| m.len()).unwrap_or(0);
                    }
                }
                store_bytes += total;
                sizes.insert(name, total);
            }
        }
        let names: Vec<String> = sizes.keys().cloned().collect();
        for d in &mut drivers {
            d.size = match_repo_dirs(&d.original, &names)
                .iter()
                .map(|dir| sizes.get(*dir).copied().unwrap_or(0))
                .sum();
        }
        flag_superseded(&mut drivers);
        drivers.sort_by(|a, b| b.size.cmp(&a.size));
        let total_bytes = drivers.iter().map(|d| d.size).sum();
        Ok(DriverReport {
            drivers,
            total_bytes,
            store_bytes,
        })
    }
}

// ---- AppX cleanup (Windows) ----

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AppxEntry {
    name: String,
    full_name: String,
    version: String,
    size: u64,
    provisioned: bool,
    blocked: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppxReport {
    apps: Vec<AppxEntry>,
    total_bytes: u64,
}

/// Packages that must never be removed, even when asked.
fn appx_blocked(name: &str, is_framework: bool) -> Option<&'static str> {
    if is_framework {
        return Some("framework package");
    }
    const NEVER: &[&str] = &[
        "microsoft.windows.shellexperiencehost",
        "microsoft.windows.startmenuexperiencehost",
        "microsoft.windows.search",
        "microsoft.windows.cortana",
        "windows.immersivecontrolpanel",
        "microsoft.windowsstore",
        "microsoft.storepurchaseapp",
        "microsoft.desktopappinstaller",
        "microsoft.microsoftedge.stable",
        "microsoft.microsoftedge",
        "microsoft.ui.xaml.2.7",
        "microsoft.ui.xaml.2.8",
        "microsoft.vclibs.140.00",
        "microsoft.vclibs.140.00.uwpdesktop",
        "microsoft.windowsappsdk.1.5",
        "microsoft.windowsappsdk.1.6",
        "windows.devicesflow",
        "sechealthui",
    ];
    let lower = name.to_lowercase();
    if NEVER.iter().any(|n| lower.starts_with(n)) {
        return Some("system package");
    }
    None
}

fn safe_arg(s: &str) -> bool {
    !s.is_empty()
        && s.len() < 300
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn parse_appx_list(json_text: &str) -> Vec<(String, String, String, bool)> {
    let v: serde_json::Value = match serde_json::from_str(json_text) {
        Ok(v) => v,
        Err(_) => return vec![],
    };
    let items: Vec<&serde_json::Value> = match &v {
        serde_json::Value::Array(a) => a.iter().collect(),
        serde_json::Value::Object(_) => vec![&v],
        _ => vec![],
    };
    let mut out = Vec::new();
    for it in items {
        let get = |k: &str| it.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let name = get("Name");
        if name.is_empty() {
            continue;
        }
        let is_framework = it
            .get("IsFramework")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        out.push((name, get("PackageFullName"), get("Version"), is_framework));
    }
    out
}

fn dir_size(path: &Path) -> u64 {
    let mut total: u64 = 0;
    for f in WalkDir::new(path)
        .min_depth(1)
        .follow_links(false)
        .into_iter()
        .flatten()
    {
        if f.file_type().is_file() {
            total += f.path().metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
    total
}

#[tauri::command]
fn scan_appx() -> Result<AppxReport, String> {
    #[cfg(not(windows))]
    {
        return Err("AppX cleanup: Windows only.".to_string());
    }
    #[cfg(windows)]
    {
        let ps = r#"Get-AppxPackage | Select-Object Name,PackageFullName,Version,IsFramework | ConvertTo-Json -Compress -Depth 3"#;
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", ps])
            .output()
            .map_err(|e| format!("AppX query failed to run: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "AppX query failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        let prov: HashSet<String> = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "Get-AppxProvisionedPackage -Online | Select-Object -ExpandProperty DisplayName",
            ])
            .output()
            .ok()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .map(|l| l.trim().to_lowercase())
                    .filter(|l| !l.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let mut apps: Vec<AppxEntry> = Vec::new();
        for (name, full_name, version, is_framework) in
            parse_appx_list(&String::from_utf8_lossy(&out.stdout))
        {
            // Size from the install location is expensive per app; do a
            // bounded lookup via the package dir name when present.
            let mut size: u64 = 0;
            let base = Path::new(r"C:\Program Files\WindowsApps").join(&full_name);
            if base.is_dir() {
                size = dir_size(&base);
            }
            apps.push(AppxEntry {
                blocked: appx_blocked(&name, is_framework)
                    .unwrap_or("")
                    .to_string(),
                provisioned: prov.contains(&name.to_lowercase()),
                name,
                full_name,
                version,
                size,
            });
        }
        apps.sort_by(|a, b| b.size.cmp(&a.size));
        let total_bytes = apps.iter().map(|a| a.size).sum();
        Ok(AppxReport { apps, total_bytes })
    }
}

#[tauri::command]
fn remove_appx(packages: Vec<String>) -> Result<TrashReport, String> {
    if packages.is_empty() {
        return Err("Nothing selected.".to_string());
    }
    if packages.len() > TRASH_CAP {
        return Err(format!("Refusing: too many at once ({} max).", TRASH_CAP));
    }
    let mut results: Vec<TrashItem> = Vec::with_capacity(packages.len());
    let mut trashed: u64 = 0;
    let mut failed: u64 = 0;
    for full in &packages {
        let name = full.split('_').next().unwrap_or(full);
        let mut error = String::new();
        if !safe_arg(full) {
            error = "Refusing: unexpected package name.".to_string();
        } else if let Some(reason) = appx_blocked(name, false) {
            error = format!("Refusing: {reason}.");
        } else {
            let ps = format!("Remove-AppxPackage -Package '{full}'");
            match std::process::Command::new("powershell")
                .args(["-NoProfile", "-Command", &ps])
                .output()
            {
                Ok(o) if o.status.success() => {}
                Ok(o) => {
                    error = String::from_utf8_lossy(&o.stderr).trim().to_string();
                    if error.is_empty() {
                        error = "Removal failed.".to_string();
                    }
                }
                Err(e) => {
                    error = e.to_string();
                }
            }
        }
        if error.is_empty() {
            results.push(TrashItem {
                path: full.clone(),
                ok: true,
                error: String::new(),
            });
            trashed += 1;
        } else {
            results.push(TrashItem {
                path: full.clone(),
                ok: false,
                error,
            });
            failed += 1;
        }
    }
    Ok(TrashReport {
        results,
        trashed,
        failed,
    })
}

// ---- Component store (Windows, DISM, admin only) ----

fn dism_args() -> Vec<&'static str> {
    // StartComponentCleanup WITHOUT ResetBase: keeps updates uninstallable.
    // Never runs AnalyzeComponentStore (known-flaky hang path).
    vec![
        "/Online",
        "/Cleanup-Image",
        "/StartComponentCleanup",
    ]
}

#[tauri::command]
fn run_component_cleanup() -> Result<TrashReport, String> {
    #[cfg(not(windows))]
    {
        return Err("Component store: Windows only.".to_string());
    }
    #[cfg(windows)]
    {
        if !is_elevated() {
            return Err("Administrator rights needed. Restart elevated first.".to_string());
        }
        let system_root =
            std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
        let dism = format!("{system_root}\\System32\\Dism.exe");
        let t0 = std::time::Instant::now();
        let out = std::process::Command::new(&dism)
            .args(dism_args())
            .output()
            .map_err(|e| format!("DISM failed to run: {e}"))?;
        let secs = t0.elapsed().as_secs();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let tail: String = text.chars().rev().take(1500).collect::<String>().chars().rev().collect();
        let ok = out.status.success();
        Ok(TrashReport {
            results: vec![TrashItem {
                path: format!("Component cleanup ({}s)", secs),
                ok,
                error: if ok {
                    tail
                } else {
                    format!("exit {}: {tail}", out.status)
                },
            }],
            trashed: u64::from(ok),
            failed: u64::from(!ok),
        })
    }
}

// ---- System monitors ----

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DiskStat {
    mount: String,
    total: u64,
    free: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SysStats {
    cpu: f32,
    mem_used: u64,
    mem_total: u64,
    disks: Vec<DiskStat>,
}

#[tauri::command]
fn system_stats() -> Result<SysStats, String> {
    let mut sys =
        sysinfo::System::new().map_err(|e| format!("stats unavailable: {e}"))?;
    // CPU usage needs two samples to form a delta.
    sys.refresh_cpu_all();
    std::thread::sleep(std::time::Duration::from_millis(200));
    sys.refresh_cpu_all();
    sys.refresh_memory();
    let disks = sysinfo::Disks::new_with_refreshed_list()
        .map_err(|e| format!("disk list unavailable: {e}"))?;
    Ok(SysStats {
        cpu: sys.global_cpu_usage(),
        mem_used: sys.used_memory(),
        mem_total: sys.total_memory(),
        disks: disks
            .iter()
            .take(16)
            .map(|d| DiskStat {
                mount: d.mount_point().to_string_lossy().into_owned(),
                total: d.total_space(),
                free: d.available_space(),
            })
            .collect(),
    })
}

// ---- Driver removal (Windows, active-driver guarded) ----

/// Third-party packages currently bound to attached hardware (lowercase
/// `oemNN.inf` names). Read-only: enumerates devices, resolves each
/// device's driver key to its InfPath.
#[cfg(windows)]
fn active_driver_set() -> HashSet<String> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
        SetupDiGetDeviceRegistryPropertyW, SP_DEVINFO_DATA,
    };
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    const DIGCF_ALLCLASSES: u32 = 4;
    const SPDRP_DRIVER: u32 = 9;
    let mut out = HashSet::new();
    let hdev = unsafe {
        SetupDiGetClassDevsW(
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            DIGCF_ALLCLASSES,
        )
    };
    // INVALID_HANDLE_VALUE: HDEVINFO is pointer-sized int in windows-sys.
    if hdev == INVALID_HANDLE_VALUE as isize {
        return out;
    }
    let mut index: u32 = 0;
    loop {
        let mut info: SP_DEVINFO_DATA = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
        let ok = unsafe { SetupDiEnumDeviceInfo(hdev, index, &mut info as *mut _) };
        if ok == 0 {
            break;
        }
        index += 1;
        let mut regtype: u32 = 0;
        let mut needed: u32 = 0;
        let mut buf = vec![0u16; 512];
        let ok = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                hdev,
                &info as *const _,
                SPDRP_DRIVER,
                &mut regtype,
                buf.as_mut_ptr() as *mut u8,
                (buf.len() * 2) as u32,
                &mut needed,
            )
        };
        if ok == 0 {
            continue;
        }
        let wlen = (needed as usize / 2).min(buf.len());
        let key = String::from_utf16_lossy(&buf[..wlen])
            .trim_end_matches('\0')
            .to_string();
        if key.is_empty() {
            continue;
        }
        let subkey = format!(r"SYSTEM\CurrentControlSet\Control\Class\{key}");
        if let Ok(hk) =
            winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(&subkey)
        {
            if let Ok(inf) = hk.get_value::<String, _>("InfPath") {
                if let Some(name) = Path::new(&inf).file_name().and_then(|s| s.to_str()) {
                    out.insert(name.to_lowercase());
                }
            }
        }
    }
    unsafe {
        SetupDiDestroyDeviceInfoList(hdev);
    }
    out
}

fn validate_driver_name(name: &str, active: &HashSet<String>) -> Result<(), String> {
    let lower = name.to_lowercase();
    if !lower.starts_with("oem") || !lower.ends_with(".inf") {
        return Err(format!("Refusing: not a third-party package: {name}"));
    }
    if !lower
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(format!("Refusing: unexpected package name: {name}"));
    }
    if active.contains(&lower) {
        return Err(format!(
            "{name} is in use by attached hardware and was skipped."
        ));
    }
    Ok(())
}

#[tauri::command]
fn active_drivers() -> Result<Vec<String>, String> {
    #[cfg(not(windows))]
    {
        return Err("Driver removal: Windows only.".to_string());
    }
    #[cfg(windows)]
    {
        let mut v: Vec<String> = active_driver_set().into_iter().collect();
        v.sort();
        Ok(v)
    }
}

#[tauri::command]
fn remove_drivers(published: Vec<String>) -> Result<TrashReport, String> {
    if published.is_empty() {
        return Err("Nothing selected.".to_string());
    }
    if published.len() > TRASH_CAP {
        return Err(format!("Refusing: too many at once ({} max).", TRASH_CAP));
    }
    #[cfg(not(windows))]
    {
        let _ = published;
        return Err("Driver removal: Windows only.".to_string());
    }
    #[cfg(windows)]
    {
        if !is_elevated() {
            return Err("Administrator rights needed. Restart elevated first.".to_string());
        }
        // Fresh identity check at removal time, not scan time.
        let active = active_driver_set();
        let mut results: Vec<TrashItem> = Vec::with_capacity(published.len());
        let mut trashed: u64 = 0;
        let mut failed: u64 = 0;
        for name in &published {
            let mut error = String::new();
            if let Err(reason) = validate_driver_name(name, &active) {
                error = reason;
            } else {
                match std::process::Command::new("pnputil")
                    .args(["/delete-driver", name, "/uninstall"])
                    .output()
                {
                    Ok(o) if o.status.success() => {}
                    Ok(o) => {
                        error = String::from_utf8_lossy(&o.stderr).trim().to_string();
                        if error.is_empty() {
                            error = "Removal failed.".to_string();
                        }
                    }
                    Err(e) => {
                        error = e.to_string();
                    }
                }
            }
            if error.is_empty() {
                results.push(TrashItem {
                    path: name.clone(),
                    ok: true,
                    error: String::new(),
                });
                trashed += 1;
            } else {
                results.push(TrashItem {
                    path: name.clone(),
                    ok: false,
                    error,
                });
                failed += 1;
            }
        }
        Ok(TrashReport {
            results,
            trashed,
            failed,
        })
    }
}

// ---- App leftovers (Windows) ----

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LeftoverEntry {
    name: String,
    path: String,
    detail: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeftoverReport {
    broken: Vec<LeftoverEntry>,
    candidates: Vec<LeftoverEntry>,
}

fn normalize_app_name(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

fn likely_leftover(dir_name: &str, age_days: u64, installed: &HashSet<String>) -> bool {
    const GENERIC: &[&str] = &[
        "cache", "caches", "temp", "tmp", "logs", "log", "data", "config", "configs",
        "local", "roaming", "common", "shared", "microsoft", "windows", "system", "program",
        "files", "apps", "packages",
    ];
    let n = normalize_app_name(dir_name);
    if n.len() < 4 || GENERIC.contains(&n.as_str()) || age_days < 180 {
        return false;
    }
    !installed
        .iter()
        .any(|a| a.contains(&n) || n.contains(a))
}

#[cfg(windows)]
fn installed_app_names() -> HashSet<String> {
    use winreg::enums::*;
    use winreg::RegKey;
    let mut out = HashSet::new();
    for (hive, base) in [
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            HKEY_CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
    ] {
        let Ok(root) = RegKey::predef(hive).open_subkey(base) else {
            continue;
        };
        for name in root.enum_keys().flatten() {
            let Ok(sub) = root.open_subkey(&name) else {
                continue;
            };
            if let Ok(dn) = sub.get_value::<String, _>("DisplayName") {
                if !dn.is_empty() {
                    out.insert(normalize_app_name(&dn));
                }
            }
        }
    }
    out
}

fn valid_uninstall_key(key: &str) -> bool {
    // All-uppercase: compared against the uppercased key.
    const BASES: &[&str] = &[
        r"HKLM\SOFTWARE\MICROSOFT\WINDOWS\CURRENTVERSION\UNINSTALL",
        r"HKLM\SOFTWARE\WOW6432NODE\MICROSOFT\WINDOWS\CURRENTVERSION\UNINSTALL",
        r"HKCU\SOFTWARE\MICROSOFT\WINDOWS\CURRENTVERSION\UNINSTALL",
    ];
    if !key.chars().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c, '\\' | '{' | '}' | '-' | '_' | '.' | ' ')
    }) {
        return false;
    }
    let upper = key.to_uppercase();
    BASES.iter().any(|b| {
        upper.starts_with(b) && {
            let rest = &upper[b.len()..];
            rest.starts_with('\\') && rest.len() > 1
        }
    })
}

#[tauri::command]
fn scan_leftovers() -> Result<LeftoverReport, String> {
    #[cfg(not(windows))]
    {
        return Err("App leftovers: Windows only.".to_string());
    }
    #[cfg(windows)]
    {
        use winreg::enums::*;
        use winreg::RegKey;
        let mut broken: Vec<LeftoverEntry> = Vec::new();
        for (hive, hive_name, base) in [
            (
                HKEY_LOCAL_MACHINE,
                "HKLM",
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
            (
                HKEY_LOCAL_MACHINE,
                "HKLM",
                r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
            (
                HKEY_CURRENT_USER,
                "HKCU",
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
        ] {
            let Ok(root) = RegKey::predef(hive).open_subkey(base) else {
                continue;
            };
            for name in root.enum_keys().flatten() {
                let Ok(sub) = root.open_subkey(&name) else {
                    continue;
                };
                let disp: String = sub.get_value("DisplayName").unwrap_or_default();
                if disp.is_empty() {
                    continue;
                }
                let loc: String = sub.get_value("InstallLocation").unwrap_or_default();
                if loc.is_empty() || Path::new(&loc).exists() {
                    continue;
                }
                broken.push(LeftoverEntry {
                    name: disp,
                    path: format!("{hive_name}\\{base}\\{name}"),
                    detail: format!("points at missing {}", loc),
                });
                if broken.len() >= 200 {
                    break;
                }
            }
        }
        // Orphaned vendor folders: top level of the app-data roots only.
        // Store apps (Local\Packages) belong to the AppX module, not here.
        let installed = installed_app_names();
        let mut roots: Vec<PathBuf> = Vec::new();
        for var in ["APPDATA", "LOCALAPPDATA"] {
            if let Ok(p) = std::env::var(var) {
                roots.push(PathBuf::from(p));
            }
        }
        if let Ok(p) = std::env::var("ProgramData") {
            roots.push(PathBuf::from(p));
        }
        let mut candidates: Vec<LeftoverEntry> = Vec::new();
        let now = SystemTime::now();
        'roots: for scope in roots {
            let entries = match std::fs::read_dir(&scope) {
                Ok(e) => e,
                Err(_) => continue,
            };
            for e in entries.flatten() {
                if candidates.len() >= 200 {
                    break 'roots;
                }
                let p = e.path();
                if p.file_name().and_then(|s| s.to_str()) == Some("Packages") {
                    continue;
                }
                let md = match e.metadata() {
                    Ok(m) if m.is_dir() => m,
                    _ => continue,
                };
                let age_days = md
                    .modified()
                    .ok()
                    .and_then(|t| now.duration_since(t).ok())
                    .map(|d| d.as_secs() / 86400)
                    .unwrap_or(0);
                let Some(fname) = p.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if likely_leftover(fname, age_days, &installed) {
                    candidates.push(LeftoverEntry {
                        name: fname.to_string(),
                        path: p.to_string_lossy().into_owned(),
                        detail: format!("no installed app matches; untouched {age_days}d"),
                    });
                }
            }
        }
        candidates.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(LeftoverReport { broken, candidates })
    }
}

#[tauri::command]
fn remove_leftover_keys(keys: Vec<String>) -> Result<TrashReport, String> {
    if keys.is_empty() {
        return Err("Nothing selected.".to_string());
    }
    if keys.len() > TRASH_CAP {
        return Err(format!("Refusing: too many at once ({} max).", TRASH_CAP));
    }
    #[cfg(not(windows))]
    {
        let _ = keys;
        return Err("App leftovers: Windows only.".to_string());
    }
    #[cfg(windows)]
    {
        let backup_dir = std::env::var("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir())
            .join("OSCleaner")
            .join("reg-backups");
        if let Err(e) = std::fs::create_dir_all(&backup_dir) {
            return Err(format!("Cannot create backup dir: {e}"));
        }
        let mut results: Vec<TrashItem> = Vec::with_capacity(keys.len());
        let mut trashed: u64 = 0;
        let mut failed: u64 = 0;
        for key in &keys {
            let mut error = String::new();
            if !valid_uninstall_key(key) {
                error = format!("Refusing: outside the uninstall keys: {key}");
            } else {
                let safe: String = key
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() {
                            c
                        } else {
                            '_'
                        }
                    })
                    .collect();
                let dest = backup_dir.join(format!("{safe}.reg"));
                let exported = std::process::Command::new("reg")
                    .args(["export", key, &dest.to_string_lossy(), "/y"])
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                if !exported {
                    error = "Backup export failed; key untouched.".to_string();
                } else {
                    match std::process::Command::new("reg")
                        .args(["delete", key, "/f"])
                        .output()
                    {
                        Ok(o) if o.status.success() => {}
                        Ok(o) => {
                            error = String::from_utf8_lossy(&o.stderr).trim().to_string();
                            if error.is_empty() {
                                error = "Removal failed.".to_string();
                            }
                        }
                        Err(e) => {
                            error = e.to_string();
                        }
                    }
                }
            }
            if error.is_empty() {
                results.push(TrashItem {
                    path: key.clone(),
                    ok: true,
                    error: String::new(),
                });
                trashed += 1;
            } else {
                results.push(TrashItem {
                    path: key.clone(),
                    ok: false,
                    error,
                });
                failed += 1;
            }
        }
        Ok(TrashReport {
            results,
            trashed,
            failed,
        })
    }
}

// ---- Mail attachments (v0.12): large-attachment report, mailbox untouched ----

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MailAttachment {
    mailbox: String,
    folder: String,
    from: String,
    subject: String,
    date: String,
    filename: String,
    size: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailReport {
    attachments: Vec<MailAttachment>,
    scanned_messages: u64,
    errors: u64,
    mailboxes: Vec<String>,
    truncated: bool,
    note: String,
}

const MIN_ATTACHMENT_BYTES: u64 = 1024 * 1024;
const MAIL_CAP: usize = 500;
const MAX_MESSAGE_BYTES: usize = 150 * 1024 * 1024;
const MAX_EMLX_FILES: usize = 20000;

fn thunderbird_profile_base() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::var("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join("Thunderbird")
            .join("Profiles")
    }
    #[cfg(target_os = "macos")]
    {
        home_dir().join("Library").join("Thunderbird").join("Profiles")
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        home_dir().join(".thunderbird")
    }
}

/// (mailbox label, folder label, mbox path).
fn find_thunderbird_mbox() -> Vec<(String, String, PathBuf)> {
    let mut out = Vec::new();
    let base = thunderbird_profile_base();
    let profiles = match std::fs::read_dir(&base) {
        Ok(r) => r,
        Err(_) => return out,
    };
    for prof in profiles.flatten() {
        let pdir = prof.path();
        if !pdir.is_dir() {
            continue;
        }
        for store in ["Mail", "ImapMail"] {
            let sdir = pdir.join(store);
            let accounts = match std::fs::read_dir(&sdir) {
                Ok(r) => r,
                Err(_) => continue,
            };
            for acc in accounts.flatten() {
                let adir = acc.path();
                if !adir.is_dir() {
                    continue;
                }
                let aname = acc.file_name().to_string_lossy().into_owned();
                let files = match std::fs::read_dir(&adir) {
                    Ok(r) => r,
                    Err(_) => continue,
                };
                for f in files.flatten() {
                    let path = f.path();
                    // mbox files have no extension; indexes/filters do (.msf/.dat).
                    if !path.is_file() || path.extension().is_some() {
                        continue;
                    }
                    let folder =
                        format!("{aname}/{}", f.file_name().to_string_lossy().into_owned());
                    out.push(("Thunderbird".to_string(), folder, path));
                }
            }
        }
    }
    out
}

fn apple_mail_root() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let m = home_dir().join("Library").join("Mail");
        if m.is_dir() {
            return Some(m);
        }
        None
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

fn mail_header(headers: &[(String, String)], name: &str) -> String {
    headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.clone())
        .unwrap_or_default()
}

/// Split raw headers into unfolded (name, value) pairs.
fn parse_headers(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(last) = out.last_mut() {
                last.1.push(' ');
                last.1.push_str(line.trim());
            }
            continue;
        }
        if let Some((n, v)) = line.split_once(':') {
            out.push((n.trim().to_string(), v.trim().to_string()));
        }
    }
    out
}

fn split_head_body(part: &str) -> (Vec<(String, String)>, &str) {
    let mut head = String::new();
    let mut body = "";
    let mut pos = 0usize;
    for chunk in part.split_inclusive('\n') {
        if chunk.trim().is_empty() {
            pos += chunk.len();
            body = part.get(pos..).unwrap_or("");
            break;
        }
        head.push_str(chunk);
        pos += chunk.len();
    }
    (parse_headers(&head), body)
}

/// `boundary="..."` (or bare) from a Content-Type value.
fn boundary_of(ctype: &str) -> Option<String> {
    let low = ctype.to_lowercase();
    let at = low.find("boundary=")?;
    let mut v = ctype[at + "boundary=".len()..].trim();
    if let Some(end) = v.find(';') {
        v = v[..end].trim();
    }
    v = v.trim_matches('"').trim();
    if v.is_empty() {
        None
    } else {
        Some(v.to_string())
    }
}

/// Split a multipart body on its boundary; skips preface/epilogue.
fn split_boundary(body: &str, boundary: &str) -> Vec<String> {
    let delim = format!("--{boundary}");
    let close = format!("--{boundary}--");
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_part = false;
    for line in body.split_inclusive('\n') {
        let t = line.trim_end_matches(['\r', '\n']);
        if t == close {
            if in_part && !cur.is_empty() {
                parts.push(std::mem::take(&mut cur));
            }
            break;
        } else if t == delim {
            if in_part && !cur.is_empty() {
                parts.push(std::mem::take(&mut cur));
            }
            cur.clear();
            in_part = true;
        } else if in_part {
            cur.push_str(line);
        }
    }
    parts
}

/// `filename="..."` / `filename=x` (or `name=`) parameter, quotes stripped.
fn mime_param(value: &str, key: &str) -> Option<String> {
    let low = value.to_lowercase();
    let needle = format!("{key}=");
    let at = low.find(&needle)?;
    let mut v = value[at + needle.len()..].trim();
    if v.starts_with('"') {
        v = v.get(1..).unwrap_or("");
        if let Some(end) = v.find('"') {
            v = &v[..end];
        }
    } else {
        let end = v.find([';', ' ', '\t', '\r', '\n']).unwrap_or(v.len());
        v = v[..end].trim();
    }
    // RFC 2231: charset''percent-encoded — keep the tail raw.
    if let Some(stripped) = v.split("''").last() {
        v = stripped;
    }
    if v.is_empty() {
        None
    } else {
        Some(v.to_string())
    }
}

fn clean_filename(raw: &str) -> String {
    let mut n = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw)
        .trim()
        .to_string();
    if n.is_empty() {
        n = "(unnamed)".to_string();
    }
    if n.chars().count() > 120 {
        n = n.chars().take(120).collect();
    }
    n
}

fn decoded_len(body: &str, encoding: &str) -> u64 {
    if encoding.contains("base64") {
        let n: u64 = body.chars().filter(|c| !c.is_whitespace()).count() as u64;
        let pad = body
            .chars()
            .rev()
            .take_while(|c| *c == '=')
            .count() as u64;
        n.saturating_sub(pad) * 3 / 4
    } else {
        body.len() as u64
    }
}

fn walk_parts(
    headers: &[(String, String)],
    body: &str,
    depth: u8,
    out: &mut Vec<(String, u64)>,
) {
    let ctype = mail_header(headers, "content-type");
    if ctype.to_lowercase().starts_with("multipart/") && depth < 6 {
        if let Some(b) = boundary_of(&ctype) {
            for part in split_boundary(body, &b) {
                let (h, b) = split_head_body(&part);
                walk_parts(&h, b, depth + 1, out);
            }
            return;
        }
    }
    let disp = mail_header(headers, "content-disposition");
    let filename = mime_param(&disp, "filename")
        .or_else(|| mime_param(&disp, "filename*"))
        .or_else(|| mime_param(&ctype, "name"));
    if let Some(fname) = filename {
        let enc = mail_header(headers, "content-transfer-encoding").to_lowercase();
        let size = decoded_len(body, &enc);
        if size >= MIN_ATTACHMENT_BYTES {
            out.push((clean_filename(&fname), size));
        }
    }
}

fn trunc(s: &str, max: usize) -> String {
    let t = s.trim();
    if t.chars().count() <= max {
        t.to_string()
    } else {
        t.chars().take(max).collect()
    }
}

fn scan_one_message(
    raw: &[u8],
    mailbox: &str,
    folder: &str,
    rep: &mut MailReport,
) {
    let text = String::from_utf8_lossy(raw);
    let (headers, body) = split_head_body(&text);
    rep.scanned_messages += 1;
    let mut found = Vec::new();
    walk_parts(&headers, body, 0, &mut found);
    if found.is_empty() {
        return;
    }
    let from = trunc(&mail_header(&headers, "from"), 200);
    let subject = trunc(&mail_header(&headers, "subject"), 200);
    let date = trunc(&mail_header(&headers, "date"), 100);
    for (filename, size) in found {
        if rep.attachments.len() >= MAIL_CAP {
            rep.truncated = true;
            return;
        }
        rep.attachments.push(MailAttachment {
            mailbox: mailbox.to_string(),
            folder: folder.to_string(),
            from: from.clone(),
            subject: subject.clone(),
            date: date.clone(),
            filename,
            size,
        });
    }
}

/// Stream an mbox file message-by-message (never loads it whole).
fn scan_mbox_file(path: &Path, mailbox: &str, folder: &str, rep: &mut MailReport) {
    use std::io::BufRead;
    let f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => {
            rep.errors += 1;
            return;
        }
    };
    let mut r = std::io::BufReader::new(f);
    let mut line = Vec::new();
    let mut msg: Vec<u8> = Vec::new();
    let mut in_msg = false;
    loop {
        line.clear();
        match r.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => {
                rep.errors += 1;
                return;
            }
        }
        if line.starts_with(b"From ") {
            if in_msg {
                scan_one_message(&msg, mailbox, folder, rep);
                msg.clear();
            }
            in_msg = true;
            continue;
        }
        if in_msg && msg.len() < MAX_MESSAGE_BYTES {
            msg.extend_from_slice(&line);
        }
    }
    if in_msg {
        scan_one_message(&msg, mailbox, folder, rep);
    }
}

/// One .emlx file: first line is a byte count, the rest is the message.
fn scan_emlx_file(path: &Path, mailbox: &str, folder: &str, rep: &mut MailReport) {
    let raw = match std::fs::read(path) {
        Ok(r) => r,
        Err(_) => {
            rep.errors += 1;
            return;
        }
    };
    let start = raw.iter().position(|b| *b == b'\n').map(|i| i + 1).unwrap_or(0);
    if start >= raw.len() {
        return;
    }
    scan_one_message(&raw[start..], mailbox, folder, rep);
}

fn scan_mail_report() -> MailReport {
    let mut rep = MailReport {
        attachments: Vec::new(),
        scanned_messages: 0,
        errors: 0,
        mailboxes: Vec::new(),
        truncated: false,
        note: "Mailboxes are never modified — delete from your mail app. Outlook PST/OST stores can't be read."
            .to_string(),
    };
    let mut seen = HashSet::new();
    for (mailbox, folder, path) in find_thunderbird_mbox() {
        seen.insert(mailbox.clone());
        scan_mbox_file(&path, &mailbox, &folder, &mut rep);
    }
    if let Some(root) = apple_mail_root() {
        let mut n = 0usize;
        for entry in WalkDir::new(&root)
            .min_depth(1)
            .follow_links(false)
            .into_iter()
            .flatten()
        {
            if n >= MAX_EMLX_FILES {
                rep.truncated = true;
                break;
            }
            let p = entry.path();
            if !entry.file_type().is_file() {
                continue;
            }
            if p.extension().and_then(|x| x.to_str()).map(|x| x.eq_ignore_ascii_case("emlx")).unwrap_or(false) {
                n += 1;
                seen.insert("Apple Mail".to_string());
                let folder = p
                    .parent()
                    .and_then(|d| d.file_name())
                    .and_then(|d| d.to_str())
                    .unwrap_or("Mail")
                    .to_string();
                scan_emlx_file(&p, "Apple Mail", &folder, &mut rep);
            }
        }
    }
    let mut boxes: Vec<String> = seen.into_iter().collect();
    boxes.sort();
    rep.mailboxes = boxes;
    rep.attachments.sort_by(|a, b| b.size.cmp(&a.size));
    rep
}

#[tauri::command]
fn scan_mail() -> Result<MailReport, String> {
    Ok(scan_mail_report())
}

// ---- Cloud folders (v0.11): sync-root detection ----

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CloudRoot {
    name: String,
    path: String,
}

fn cloud_candidates() -> Vec<(&'static str, PathBuf)> {
    let home = home_dir();
    let mut v = Vec::new();
    let onedrive = std::env::var("OneDrive")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home.join("OneDrive"));
    v.push(("OneDrive", onedrive));
    v.push(("Dropbox", home.join("Dropbox")));
    v.push(("Google Drive", home.join("Google Drive")));
    v.push(("Google Drive", home.join("My Drive")));
    #[cfg(windows)]
    v.push(("iCloud Drive", home.join("iCloudDrive")));
    #[cfg(target_os = "macos")]
    {
        v.push((
            "iCloud Drive",
            home.join("Library")
                .join("Mobile Documents")
                .join("com~apple~CloudDocs"),
        ));
    }
    v
}

#[tauri::command]
fn scan_cloud_roots() -> Vec<CloudRoot> {
    cloud_candidates()
        .into_iter()
        .filter(|(_, p)| p.is_dir())
        .map(|(name, p)| CloudRoot {
            name: name.to_string(),
            path: p.to_string_lossy().into_owned(),
        })
        .collect()
}

// ---- Privacy cleaner (v0.11): browser caches + cookies/history ----

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PrivacyProfile {
    browser: String,
    browser_name: String,
    profile: String,
    running: bool,
    cache_bytes: u64,
    cookies_bytes: u64,
    history_bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacyReport {
    profiles: Vec<PrivacyProfile>,
    note: String,
}

#[derive(Deserialize)]
pub struct PrivacyItem {
    browser: String,
    profile: String,
    kinds: Vec<String>,
}

fn browser_data_roots() -> Vec<(String, String, PathBuf)> {
    // (id, display name, root dir). Firefox roots point at the Profiles dir.
    #[cfg(windows)]
    {
        let local = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
        let roaming = std::env::var("APPDATA").map(PathBuf::from).unwrap_or_default();
        vec![
            ("chrome".to_string(), "Chrome".to_string(), local.join("Google").join("Chrome").join("User Data")),
            ("edge".to_string(), "Edge".to_string(), local.join("Microsoft").join("Edge").join("User Data")),
            ("brave".to_string(), "Brave".to_string(), local.join("BraveSoftware").join("Brave-Browser").join("User Data")),
            ("firefox".to_string(), "Firefox".to_string(), roaming.join("Mozilla").join("Firefox").join("Profiles")),
        ]
    }
    #[cfg(target_os = "macos")]
    {
        let home = home_dir();
        let app = home.join("Library").join("Application Support");
        vec![
            ("chrome".to_string(), "Chrome".to_string(), app.join("Google").join("Chrome")),
            ("edge".to_string(), "Edge".to_string(), app.join("Microsoft Edge")),
            ("brave".to_string(), "Brave".to_string(), app.join("BraveSoftware").join("Brave-Browser")),
            ("firefox".to_string(), "Firefox".to_string(), app.join("Firefox").join("Profiles")),
        ]
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let home = home_dir();
        let cfg = home.join(".config");
        vec![
            ("chrome".to_string(), "Chrome".to_string(), cfg.join("google-chrome")),
            ("edge".to_string(), "Edge".to_string(), cfg.join("microsoft-edge")),
            ("brave".to_string(), "Brave".to_string(), cfg.join("BraveSoftware").join("Brave-Browser")),
            ("firefox".to_string(), "Firefox".to_string(), home.join(".mozilla").join("firefox")),
        ]
    }
}

fn browser_proc_words(browser: &str) -> &'static [&'static str] {
    #[cfg(windows)]
    {
        match browser {
            "chrome" => &["chrome.exe"],
            "edge" => &["msedge.exe"],
            "brave" => &["brave.exe"],
            "firefox" => &["firefox.exe"],
            _ => &[],
        }
    }
    #[cfg(target_os = "macos")]
    {
        match browser {
            "chrome" => &["google chrome"],
            "edge" => &["microsoft edge"],
            "brave" => &["brave browser"],
            "firefox" => &["firefox"],
            _ => &[],
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        match browser {
            "chrome" => &["chrome", "chromium"],
            "edge" => &["msedge"],
            "brave" => &["brave"],
            "firefox" => &["firefox"],
            _ => &[],
        }
    }
}

fn process_matches(proc_name: &str, words: &[&str]) -> bool {
    let n = proc_name.to_lowercase();
    words.iter().any(|w| n.contains(w))
}

fn running_browsers() -> Result<HashSet<String>, String> {
    let mut sys =
        sysinfo::System::new().map_err(|e| format!("Cannot list processes: {e}"))?;
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    let names: Vec<String> = sys
        .processes()
        .values()
        .map(|p| p.name().to_string_lossy().into_owned())
        .collect();
    let mut out = HashSet::new();
    for id in ["chrome", "edge", "brave", "firefox"] {
        let words = browser_proc_words(id);
        if names.iter().any(|n| process_matches(n, words)) {
            out.insert(id.to_string());
        }
    }
    Ok(out)
}

fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// Self-describing profiles: a subdir counts when it holds cache/cookies/history.
fn scan_browser_root(
    id: &str,
    display: &str,
    root: &Path,
    running: bool,
) -> Vec<PrivacyProfile> {
    let mut out = Vec::new();
    let rd = match std::fs::read_dir(root) {
        Ok(r) => r,
        Err(_) => return out,
    };
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_dir() {
            continue;
        }
        let name = match p.file_name().and_then(|n| n.to_str()) {
            Some(n) => n.to_string(),
            None => continue,
        };
        let (cache_bytes, cookies_bytes, history_bytes) = if id == "firefox" {
            (
                dir_size(&p.join("cache2")),
                file_size(&p.join("cookies.sqlite")),
                file_size(&p.join("places.sqlite")),
            )
        } else {
            (
                dir_size(&p.join("Cache")),
                file_size(&p.join("Cookies")),
                file_size(&p.join("History")),
            )
        };
        if cache_bytes == 0 && cookies_bytes == 0 && history_bytes == 0 {
            continue;
        }
        out.push(PrivacyProfile {
            browser: id.to_string(),
            browser_name: display.to_string(),
            profile: name,
            running,
            cache_bytes,
            cookies_bytes,
            history_bytes,
        });
    }
    out.sort_by(|a, b| a.profile.to_lowercase().cmp(&b.profile.to_lowercase()));
    out
}

fn scan_privacy_in(roots: &[(String, String, PathBuf)], running: &HashSet<String>) -> PrivacyReport {
    let mut profiles = Vec::new();
    for (id, display, root) in roots {
        profiles.extend(scan_browser_root(
            id,
            display,
            root,
            running.contains(id),
        ));
    }
    PrivacyReport {
        profiles,
        note: "Browsers must be closed first — clearing refuses to touch a running browser."
            .to_string(),
    }
}

#[tauri::command]
fn scan_privacy() -> Result<PrivacyReport, String> {
    let running = running_browsers()?;
    Ok(scan_privacy_in(&browser_data_roots(), &running))
}

fn valid_profile_name(name: &str) -> bool {
    !(name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains(".."))
}

fn clear_privacy_in(
    items: &[PrivacyItem],
    roots: &[(String, String, PathBuf)],
    running: &HashSet<String>,
) -> TrashReport {
    let mut results: Vec<TrashItem> = Vec::new();
    let (mut ok_n, mut fail_n) = (0u64, 0u64);
    let mut push = |path: String, ok: bool, error: String| {
        if ok {
            ok_n += 1;
        } else {
            fail_n += 1;
        }
        results.push(TrashItem { path, ok, error });
    };
    for item in items.iter().take(200) {
        let (display, basedir) = match roots.iter().find(|(id, _, _)| id == &item.browser) {
            Some((_, display, root)) => (display.clone(), root.clone()),
            None => {
                push(item.browser.clone(), false, "Unknown browser.".to_string());
                continue;
            }
        };
        if !valid_profile_name(&item.profile) {
            push(item.profile.clone(), false, "Refusing suspicious profile.".to_string());
            continue;
        }
        let dir = basedir.join(&item.profile);
        if !path_inside(&dir, &basedir) {
            push(item.profile.clone(), false, "Refusing: outside browser data.".to_string());
            continue;
        }
        if running.contains(&item.browser) {
            push(
                format!("{display} {}", item.profile),
                false,
                format!("Close {display} first — refusing a running browser."),
            );
            continue;
        }
        for kind in &item.kinds {
            let label = format!("{display} {} {kind}", item.profile);
            let r: Result<(), String> = match kind.as_str() {
                "cache" => {
                    let c = if item.browser == "firefox" {
                        dir.join("cache2")
                    } else {
                        dir.join("Cache")
                    };
                    if c.is_dir() {
                        match std::fs::remove_dir_all(&c) {
                            Ok(()) => {
                                let _ = std::fs::create_dir_all(&c);
                                Ok(())
                            }
                            Err(e) => Err(format!("Cannot clear cache: {e}")),
                        }
                    } else {
                        Ok(())
                    }
                }
                "cookies" => {
                    let f = if item.browser == "firefox" {
                        dir.join("cookies.sqlite")
                    } else {
                        dir.join("Cookies")
                    };
                    if f.is_file() {
                        match std::fs::remove_file(&f) {
                            Ok(()) => Ok(()),
                            Err(e) => Err(format!("Cannot remove cookies: {e}")),
                        }
                    } else {
                        Ok(())
                    }
                }
                "history" => {
                    let f = if item.browser == "firefox" {
                        dir.join("places.sqlite")
                    } else {
                        dir.join("History")
                    };
                    if f.is_file() {
                        match std::fs::remove_file(&f) {
                            Ok(()) => Ok(()),
                            Err(e) => Err(format!("Cannot remove history: {e}")),
                        }
                    } else {
                        Ok(())
                    }
                }
                _ => Err(format!("Unknown kind: {kind}")),
            };
            match r {
                Ok(()) => push(label, true, String::new()),
                Err(e) => push(label, false, e),
            }
        }
    }
    TrashReport {
        results,
        trashed: ok_n,
        failed: fail_n,
    }
}

#[tauri::command]
fn clear_privacy(items: Vec<PrivacyItem>) -> Result<TrashReport, String> {
    if items.is_empty() {
        return Err("Nothing selected.".to_string());
    }
    let running = running_browsers()?;
    Ok(clear_privacy_in(&items, &browser_data_roots(), &running))
}

// ---- Container bases (v0.10): orphaned docker/podman images ----

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ContainerImage {
    id: String,
    repository: String,
    tag: String,
    size: u64,
    size_text: String,
    used: bool,
    dangling: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContainerReport {
    engine: String,
    images: Vec<ContainerImage>,
    reclaimable: u64,
    note: String,
}

/// Parse docker-style human sizes ("3.79GB", "116MB"). Approximate.
fn parse_human_size(text: &str) -> u64 {
    let t = text.trim();
    if t.eq_ignore_ascii_case("n/a") || t.is_empty() {
        return 0;
    }
    let cut = t
        .find(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(t.len());
    let num: f64 = t[..cut].trim().parse().unwrap_or(0.0);
    if num <= 0.0 {
        return 0;
    }
    let unit = t[cut..].trim().to_ascii_lowercase();
    let mult: f64 = match unit.as_str() {
        "b" => 1.0,
        "k" | "kb" | "kib" => 1024.0,
        "m" | "mb" | "mib" => 1024.0 * 1024.0,
        "g" | "gb" | "gib" => 1024.0 * 1024.0 * 1024.0,
        "t" | "tb" | "tib" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return 0,
    };
    (num * mult) as u64
}

/// Parse `docker images --format '{{json .}}'` (one object per line).
/// Bad lines are skipped, never fatal.
fn parse_docker_images(text: &str) -> Vec<ContainerImage> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || !t.starts_with('{') {
            continue;
        }
        let v: serde_json::Value = match serde_json::from_str(t) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let strf = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let repository = strf("Repository");
        let id = strf("ID");
        if repository.is_empty() || id.is_empty() {
            continue;
        }
        let containers: i64 = strf("Containers").parse().unwrap_or(0);
        let size_text = strf("Size");
        out.push(ContainerImage {
            id,
            tag: strf("Tag"),
            size: parse_human_size(&size_text),
            size_text,
            used: containers != 0,
            dangling: repository == "<none>",
            repository,
        });
    }
    out.sort_by(|a, b| b.size.cmp(&a.size));
    out
}

fn detect_engine() -> Option<&'static str> {
    for eng in ["docker", "podman"] {
        let ok = std::process::Command::new(eng)
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if ok {
            return Some(eng);
        }
    }
    None
}

fn list_images(engine: &str) -> Result<Vec<ContainerImage>, String> {
    let out = std::process::Command::new(engine)
        .args(["images", "--format", "{{json .}}"])
        .output()
        .map_err(|e| format!("{engine} didn't run: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{engine} images failed: {}", tail(&err, 400)));
    }
    Ok(parse_docker_images(
        &String::from_utf8_lossy(&out.stdout),
    ))
}

#[tauri::command]
fn scan_containers() -> Result<ContainerReport, String> {
    let engine = match detect_engine() {
        Some(e) => e,
        None => {
            return Ok(ContainerReport {
                engine: "none".to_string(),
                images: Vec::new(),
                reclaimable: 0,
                note: "Neither docker nor podman was found on this machine.".to_string(),
            })
        }
    };
    let images = list_images(engine)?;
    let reclaimable: u64 = images.iter().filter(|i| !i.used).map(|i| i.size).sum();
    Ok(ContainerReport {
        engine: engine.to_string(),
        images,
        reclaimable,
        note: String::new(),
    })
}

enum RemovalGate<'a> {
    Gone,
    Refused(&'a ContainerImage),
    Allowed(&'a ContainerImage),
}

/// Pure removal gate: gone / used-refused / ok-to-remove.
fn removal_gate<'a>(id: &str, live: &'a [ContainerImage]) -> RemovalGate<'a> {
    match live.iter().find(|i| i.id == id || i.id.starts_with(id)) {
        None => RemovalGate::Gone,
        Some(img) if img.used => RemovalGate::Refused(img),
        Some(img) => RemovalGate::Allowed(img),
    }
}

#[tauri::command]
fn remove_images(ids: Vec<String>) -> Result<TrashReport, String> {
    if ids.is_empty() {
        return Err("Nothing selected.".to_string());
    }
    let engine = detect_engine().ok_or_else(|| "No container engine found.".to_string())?;
    // Re-list at execution time: refuse anything now used or already gone.
    let live = list_images(engine)?;
    let mut results: Vec<TrashItem> = Vec::with_capacity(ids.len());
    let (mut ok_n, mut fail_n) = (0u64, 0u64);
    for id in ids.iter().take(200) {
        let entry = match removal_gate(id, &live) {
            RemovalGate::Gone => TrashItem {
                path: id.clone(),
                ok: false,
                error: "Already gone.".to_string(),
            },
            RemovalGate::Refused(img) => TrashItem {
                path: format!("{}:{}", img.repository, img.tag),
                ok: false,
                error: "Refusing: still used by a container.".to_string(),
            },
            RemovalGate::Allowed(img) => {
                let label = format!("{}:{} ({})", img.repository, img.tag, img.id);
                match std::process::Command::new(engine)
                    .args(["rmi", &img.id])
                    .output()
                {
                    Ok(o) if o.status.success() => TrashItem {
                        path: label,
                        ok: true,
                        error: String::new(),
                    },
                    Ok(o) => {
                        let msg = format!(
                            "{}\n{}",
                            String::from_utf8_lossy(&o.stdout),
                            String::from_utf8_lossy(&o.stderr)
                        );
                        TrashItem {
                            path: label,
                            ok: false,
                            error: tail(&msg, 400),
                        }
                    }
                    Err(e) => TrashItem {
                        path: label,
                        ok: false,
                        error: e.to_string(),
                    },
                }
            }
        };
        if entry.ok {
            ok_n += 1;
        } else {
            fail_n += 1;
        }
        results.push(entry);
    }
    Ok(TrashReport {
        results,
        trashed: ok_n,
        failed: fail_n,
    })
}

// ---- Similar images (v0.10): perceptual-hash grouping ----

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SimilarFile {
    path: String,
    size: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SimilarGroup {
    hash: String,
    files: Vec<SimilarFile>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SimilarReport {
    dir: String,
    groups: Vec<SimilarGroup>,
    scanned: u64,
    errors: u64,
    truncated: bool,
}

fn is_image_file(name: &str) -> bool {
    matches!(
        name.to_lowercase().rsplit('.').next().unwrap_or(""),
        "jpg" | "jpeg" | "png" | "bmp" | "gif" | "webp"
    )
}

/// 64-bit difference hash: 9x8 grayscale, bit set when a pixel is
/// brighter than its left neighbor. Near-identical pictures land
/// within a few bits of each other.
fn dhash(img: &image::GrayImage) -> u64 {
    let small = image::imageops::resize(img, 9, 8, image::imageops::FilterType::Triangle);
    let mut h = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            h <<= 1;
            if small.get_pixel(x + 1, y)[0] > small.get_pixel(x, y)[0] {
                h |= 1;
            }
        }
    }
    h
}

fn hash_image(path: &Path) -> Option<u64> {
    let img = image::open(path).ok()?;
    Some(dhash(&img.to_luma8()))
}

const SIMILAR_CAP: usize = 5000;
const SIMILAR_DIST: u32 = 5;

fn group_hashes(hashes: &[(u64, SimilarFile)]) -> Vec<SimilarGroup> {
    let n = hashes.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    for i in 0..n {
        for j in (i + 1)..n {
            if (hashes[i].0 ^ hashes[j].0).count_ones() <= SIMILAR_DIST {
                let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
                if ri != rj {
                    parent[ri] = rj;
                }
            }
        }
    }
    let mut acc: HashMap<usize, Vec<(u64, SimilarFile)>> = HashMap::new();
    for (k, (h, f)) in hashes.iter().enumerate() {
        acc.entry(find(&mut parent, k))
            .or_default()
            .push((*h, f.clone()));
    }
    let mut out: Vec<SimilarGroup> = acc
        .into_values()
        .filter(|g| g.len() >= 2)
        .map(|mut g| {
            g.sort_by(|a, b| b.1.size.cmp(&a.1.size));
            SimilarGroup {
                hash: format!("{:016x}", g[0].0),
                files: g.into_iter().map(|(_, f)| f).collect(),
            }
        })
        .collect();
    out.sort_by(|a, b| {
        let sa: u64 = a.files.iter().map(|f| f.size).sum();
        let sb: u64 = b.files.iter().map(|f| f.size).sum();
        sb.cmp(&sa)
    });
    out
}

fn scan_similar_dir(dir: &Path) -> SimilarReport {
    let mut hashes = Vec::new();
    let mut errors = 0u64;
    let mut truncated = false;
    for entry in WalkDir::new(dir)
        .min_depth(1)
        .follow_links(false)
        .into_iter()
    {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => {
                errors += 1;
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        if !is_image_file(&entry.file_name().to_string_lossy()) {
            continue;
        }
        if hashes.len() >= SIMILAR_CAP {
            truncated = true;
            break;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        match hash_image(&entry.path()) {
            Some(h) => hashes.push((
                h,
                SimilarFile {
                    path: entry.path().to_string_lossy().into_owned(),
                    size,
                },
            )),
            None => errors += 1,
        }
    }
    let scanned = hashes.len() as u64;
    let groups = group_hashes(&hashes);
    SimilarReport {
        dir: dir.to_string_lossy().into_owned(),
        groups,
        scanned,
        errors,
        truncated,
    }
}

#[tauri::command]
fn find_similar_images(path: String) -> Result<SimilarReport, String> {
    let root = Path::new(&path);
    if !root.is_dir() {
        return Err(format!("Pick a folder: {}", root.display()));
    }
    Ok(scan_similar_dir(root))
}

#[tauri::command]
fn default_pictures_dir() -> String {
    home_dir()
        .join("Pictures")
        .to_string_lossy()
        .into_owned()
}

// ---- Downloads cleaner (v0.9) ----

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DownloadEntry {
    name: String,
    path: String,
    size: u64,
    modified: u64,
    age_days: u64,
    kind: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadReport {
    dir: String,
    entries: Vec<DownloadEntry>,
    total_bytes: u64,
    errors: u64,
    truncated: bool,
}

fn download_kind(file_name: &str) -> &'static str {
    match file_name.to_lowercase().rsplit('.').next().unwrap_or("") {
        "exe" | "msi" | "dmg" | "pkg" | "deb" | "rpm" | "appimage" | "apk" | "run" => "installer",
        "iso" | "img" | "vhd" | "vhdx" => "diskimage",
        "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" | "zst" | "cab" => "archive",
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "mp3" | "flac" | "wav" | "ogg" | "png" | "jpg"
        | "jpeg" | "gif" | "webp" | "bmp" | "svg" => "media",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "csv" | "epub" => {
            "document"
        }
        _ => "other",
    }
}

const DOWNLOADS_CAP: usize = 2000;

fn home_dir() -> PathBuf {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn scan_downloads_dir(dir: &Path) -> DownloadReport {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut entries = Vec::new();
    let mut errors = 0u64;
    let mut total_bytes = 0u64;
    let mut truncated = false;
    for entry in WalkDir::new(dir)
        .min_depth(1)
        .follow_links(false)
        .into_iter()
    {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => {
                errors += 1;
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        if entries.len() >= DOWNLOADS_CAP {
            truncated = true;
            break;
        }
        let md = match entry.metadata() {
            Ok(m) => m,
            Err(_) => {
                errors += 1;
                continue;
            }
        };
        let modified = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let name = entry.file_name().to_string_lossy().into_owned();
        total_bytes += md.len();
        entries.push(DownloadEntry {
            kind: download_kind(&name).to_string(),
            name,
            path: entry.path().to_string_lossy().into_owned(),
            size: md.len(),
            modified,
            age_days: now.saturating_sub(modified) / 86400,
        });
    }
    entries.sort_by(|a, b| b.size.cmp(&a.size));
    DownloadReport {
        dir: dir.to_string_lossy().into_owned(),
        entries,
        total_bytes,
        errors,
        truncated,
    }
}

#[tauri::command]
fn scan_downloads() -> Result<DownloadReport, String> {
    let home = home_dir();
    if home.as_os_str().is_empty() {
        return Err("Cannot locate your home folder.".to_string());
    }
    let dir = home.join("Downloads");
    if !dir.is_dir() {
        return Err(format!("No Downloads folder at {}.", dir.display()));
    }
    Ok(scan_downloads_dir(&dir))
}

// ---- Performance tasks (v0.9): startup manager + DNS flush ----

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct StartupEntry {
    id: String,
    name: String,
    command: String,
    location: String,
    enabled: bool,
    needs_admin: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupReport {
    entries: Vec<StartupEntry>,
    note: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct StartupBackup {
    id: String,
    name: String,
    command: String,
    location: String,
    origin: String,
    file: String,
    value_data: String,
    expand: bool,
    needs_admin: bool,
}

fn os_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::var("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir())
            .join("OSCleaner")
    }
    #[cfg(target_os = "macos")]
    {
        home_dir()
            .join("Library")
            .join("Application Support")
            .join("OSCleaner")
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        std::env::var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| home_dir().join(".local").join("share"))
            .join("os-cleaner")
    }
}

fn startup_backup_dir() -> PathBuf {
    os_data_dir().join("startup-disabled")
}

fn load_startup_manifest(dir: &Path) -> Vec<StartupBackup> {
    let text = std::fs::read_to_string(dir.join("manifest.json")).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

fn save_startup_manifest(dir: &Path, m: &[StartupBackup]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create backup dir: {e}"))?;
    let text = serde_json::to_string_pretty(m).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("manifest.json"), text)
        .map_err(|e| format!("Cannot write manifest: {e}"))
}

/// (extension, id prefix) of startup files on this OS.
fn startup_file_kind() -> (&'static str, &'static str) {
    #[cfg(windows)]
    {
        ("lnk", "lnk")
    }
    #[cfg(target_os = "macos")]
    {
        ("plist", "launchd")
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        ("desktop", "autostart")
    }
}

/// (dir, location label, needs_admin). Nothing outside these dirs is touched.
fn startup_file_dirs() -> Vec<(PathBuf, &'static str, bool)> {
    #[cfg(windows)]
    {
        let mut v = Vec::new();
        let tail = ["Microsoft", "Windows", "Start Menu", "Programs", "Startup"];
        if let Ok(appdata) = std::env::var("APPDATA") {
            let mut d = PathBuf::from(appdata);
            d.extend(tail);
            v.push((d, "Startup folder", false));
        }
        if let Ok(prog) = std::env::var("PROGRAMDATA") {
            let mut d = PathBuf::from(prog);
            d.extend(tail);
            v.push((d, "Startup folder (all users)", true));
        }
        v
    }
    #[cfg(target_os = "macos")]
    {
        vec![
            (
                home_dir().join("Library").join("LaunchAgents"),
                "LaunchAgents",
                false,
            ),
            (
                PathBuf::from("/Library/LaunchAgents"),
                "LaunchAgents (all users)",
                true,
            ),
        ]
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        vec![
            (
                home_dir().join(".config").join("autostart"),
                "autostart",
                false,
            ),
            (
                PathBuf::from("/etc/xdg/autostart"),
                "autostart (system)",
                true,
            ),
        ]
    }
}

fn scan_startup_dir(dir: &Path, location: &str, needs_admin: bool) -> Vec<StartupEntry> {
    let (ext, prefix) = startup_file_kind();
    let mut out = Vec::new();
    let rd = match std::fs::read_dir(dir) {
        Ok(r) => r,
        Err(_) => return out,
    };
    for e in rd.flatten() {
        let p = e.path();
        let is_kind = p
            .extension()
            .and_then(|x| x.to_str())
            .map(|x| x.eq_ignore_ascii_case(ext))
            .unwrap_or(false);
        if !is_kind {
            continue;
        }
        let (name, command) = startup_file_detail(&p);
        out.push(StartupEntry {
            id: format!("{prefix}:{}", p.to_string_lossy()),
            name,
            command,
            location: location.to_string(),
            enabled: true,
            needs_admin,
        });
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

fn startup_file_detail(path: &Path) -> (String, String) {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("?")
        .to_string();
    #[cfg(windows)]
    {
        (stem, path.to_string_lossy().into_owned())
    }
    #[cfg(target_os = "macos")]
    {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let (label, prog) = parse_launchd_plist(&text);
        (label.unwrap_or(stem), prog.unwrap_or_default())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let (name, exec) = parse_desktop_file(&text);
        (
            name.unwrap_or(stem),
            exec.unwrap_or_default(),
        )
    }
}

/// Minimal launchd plist read: Label + Program (or first ProgramArguments).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_launchd_plist(text: &str) -> (Option<String>, Option<String>) {
    fn string_after(text: &str, key: &str) -> Option<String> {
        let k = text.find(key)?;
        let rest = &text[k + key.len()..];
        let s = rest.find("<string>")?;
        let e = rest[s..].find("</string>")?;
        Some(rest[s + 8..s + e].to_string())
    }
    let label = string_after(text, "<key>Label</key>");
    let prog = string_after(text, "<key>Program</key>").or_else(|| {
        let k = text.find("<key>ProgramArguments</key>")?;
        let arr = text[k..].find("<array>")?;
        let rest = &text[k + arr..];
        let s = rest.find("<string>")?;
        let e = rest[s..].find("</string>")?;
        // Only accept strings inside the array (before </array>).
        let arr_end = rest.find("</array>")?;
        if s > arr_end {
            return None;
        }
        Some(rest[s + 8..s + e].to_string())
    });
    (label, prog)
}

/// Minimal .desktop read: first Name= and Exec= lines.
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
fn parse_desktop_file(text: &str) -> (Option<String>, Option<String>) {
    let mut name = None;
    let mut exec = None;
    for line in text.lines() {
        let t = line.trim();
        if name.is_none() && t.starts_with("Name=") && !t.starts_with("Name[") {
            name = Some(t["Name=".len()..].trim().to_string());
        } else if exec.is_none() && t.starts_with("Exec=") {
            exec = Some(t["Exec=".len()..].trim().to_string());
        }
    }
    (name, exec)
}

#[cfg(windows)]
fn scan_run_key(
    hive: winreg::HKEY,
    hive_tag: &str,
    needs_admin: bool,
) -> Vec<StartupEntry> {
    use winreg::RegKey;
    const RUN: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    let mut out = Vec::new();
    let key = match RegKey::predef(hive).open_subkey(RUN) {
        Ok(k) => k,
        Err(_) => return out,
    };
    for name in key.enum_values().flatten().map(|(n, _)| n) {
        let data: Result<String, _> = key.get_value(&name);
        out.push(StartupEntry {
            id: format!("run:{hive_tag}:{name}"),
            name: name.clone(),
            command: data.unwrap_or_else(|_| "(unreadable value)".to_string()),
            location: format!("Registry {hive_tag} Run"),
            enabled: true,
            needs_admin,
        });
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// Split `run:HKCU:name` (names may contain ':'). (hive_tag, name).
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_run_id(id: &str) -> Result<(&str, &str), String> {
    let rest = id
        .strip_prefix("run:")
        .ok_or_else(|| format!("Not a startup entry: {id}"))?;
    let (hive, name) = rest
        .split_once(':')
        .ok_or_else(|| format!("Not a startup entry: {id}"))?;
    if hive != "HKCU" && hive != "HKLM" {
        return Err(format!("Not a startup entry: {id}"));
    }
    if name.is_empty() || name.contains('\\') {
        return Err(format!("Refusing suspicious value name: {id}"));
    }
    Ok((hive, name))
}

fn path_inside(path: &Path, root: &Path) -> bool {
    let canon = |p: &Path| {
        std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
    };
    canon(path).starts_with(canon(root))
}

fn disable_startup_id(
    id: &str,
    backup_dir: &Path,
    manifest: &mut Vec<StartupBackup>,
) -> Result<String, String> {
    disable_startup_id_in(id, backup_dir, manifest, &startup_file_dirs())
}

fn disable_startup_id_in(
    id: &str,
    backup_dir: &Path,
    manifest: &mut Vec<StartupBackup>,
    dirs: &[(PathBuf, &'static str, bool)],
) -> Result<String, String> {
    if manifest.iter().any(|b| b.id == id) {
        return Err("Already disabled by OS Cleaner.".to_string());
    }
    let (_, prefix) = startup_file_kind();
    if let Some(rest) = id.strip_prefix(&format!("{prefix}:")) {
        let origin = PathBuf::from(rest);
        let found = dirs
            .iter()
            .find(|(d, _, _)| path_inside(&origin, d))
            .ok_or_else(|| format!("Refusing: outside the startup folders: {id}"))?;
        if !origin.is_file() {
            return Err("Entry is gone already.".to_string());
        }
        let (name, command) = startup_file_detail(&origin);
        std::fs::create_dir_all(backup_dir)
            .map_err(|e| format!("Cannot create backup dir: {e}"))?;
        let fname = origin
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("entry");
        let mut dest = backup_dir.join(fname);
        let mut n = 1;
        while dest.exists() {
            n += 1;
            dest = backup_dir.join(format!(
                "{}-{n}.{}",
                origin
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("entry"),
                startup_file_kind().0
            ));
        }
        std::fs::rename(&origin, &dest).map_err(|e| {
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                "Needs admin rights — restart elevated and try again.".to_string()
            } else {
                format!("Cannot move to backup: {e}")
            }
        })?;
        manifest.push(StartupBackup {
            id: id.to_string(),
            name: name.clone(),
            command,
            location: found.1.to_string(),
            origin: origin.to_string_lossy().into_owned(),
            file: dest
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string(),
            value_data: String::new(),
            expand: false,
            needs_admin: found.2,
        });
        return Ok(name);
    }
    #[cfg(windows)]
    {
        if id.starts_with("run:") {
            return disable_run_value(id, manifest);
        }
    }
    #[cfg(not(windows))]
    {
        if id.starts_with("run:") {
            return Err("Registry entries: Windows only.".to_string());
        }
    }
    Err(format!("Not a startup entry on this OS: {id}"))
}

#[cfg(windows)]
fn disable_run_value(id: &str, manifest: &mut Vec<StartupBackup>) -> Result<String, String> {
    use winreg::enums::*;
    use winreg::RegKey;
    const RUN: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    let (hive_tag, name) = parse_run_id(id)?;
    let hive = if hive_tag == "HKCU" {
        HKEY_CURRENT_USER
    } else {
        HKEY_LOCAL_MACHINE
    };
    let key = RegKey::predef(hive)
        .open_subkey_with_flags(RUN, KEY_READ | KEY_SET_VALUE)
        .map_err(|e| format!("Cannot open Run key: {e}"))?;
    let raw = key
        .get_raw_value(name)
        .map_err(|_| "Entry is gone already.".to_string())?;
    if raw.vtype != REG_SZ && raw.vtype != REG_EXPAND_SZ {
        return Err("Refusing: non-string value, cannot restore faithfully.".to_string());
    }
    let data = String::from_utf16_lossy(
        &raw.bytes
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], *c.get(1).unwrap_or(&0)]))
            .collect::<Vec<u16>>(),
    )
    .trim_end_matches('\0')
    .to_string();
    // Backup first (in the manifest), then delete.
    let entry = StartupBackup {
        id: id.to_string(),
        name: name.to_string(),
        command: data.clone(),
        location: format!("Registry {hive_tag} Run"),
        origin: format!("{hive_tag}:{name}"),
        file: "-".to_string(),
        value_data: data,
        expand: raw.vtype == REG_EXPAND_SZ,
        needs_admin: hive_tag == "HKLM",
    };
    key.delete_value(name).map_err(|e| {
        let msg = e.to_string();
        if msg.contains("denied") || msg.contains("permission") {
            "Needs admin rights — restart elevated and try again.".to_string()
        } else {
            format!("Cannot remove value: {msg}")
        }
    })?;
    manifest.push(entry);
    Ok(name.to_string())
}

fn restore_startup_id(
    id: &str,
    backup_dir: &Path,
    manifest: &mut Vec<StartupBackup>,
) -> Result<String, String> {
    let pos = manifest
        .iter()
        .position(|b| b.id == id)
        .ok_or_else(|| "No OS Cleaner backup for this entry.".to_string())?;
    let b = manifest[pos].clone();
    if b.file == "-" {
        #[cfg(windows)]
        {
            restore_run_value(&b)?;
        }
        #[cfg(not(windows))]
        {
            let _ = &b;
            return Err("Registry entries: Windows only.".to_string());
        }
    } else {
        let origin = PathBuf::from(&b.origin);
        if origin.exists() {
            return Err("Already back at its location; backup kept.".to_string());
        }
        if let Some(parent) = origin.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::rename(backup_dir.join(&b.file), &origin).map_err(|e| {
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                "Needs admin rights — restart elevated and try again.".to_string()
            } else {
                format!("Cannot restore: {e}")
            }
        })?;
    }
    manifest.remove(pos);
    Ok(b.name)
}

#[cfg(windows)]
fn restore_run_value(b: &StartupBackup) -> Result<(), String> {
    use winreg::enums::*;
    use winreg::RegKey;
    use winreg::RegValue;
    const RUN: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    let (hive_tag, name) = parse_run_id(&b.id)?;
    if b.origin != format!("{hive_tag}:{name}") {
        return Err("Backup does not match this entry; refusing.".to_string());
    }
    let hive = if hive_tag == "HKCU" {
        HKEY_CURRENT_USER
    } else {
        HKEY_LOCAL_MACHINE
    };
    let key = RegKey::predef(hive)
        .open_subkey_with_flags(RUN, KEY_READ | KEY_SET_VALUE)
        .map_err(|e| format!("Cannot open Run key: {e}"))?;
    if key.get_raw_value(name).is_ok() {
        return Err("Value already present; backup kept.".to_string());
    }
    let mut wide: Vec<u16> = b.value_data.encode_utf16().collect();
    wide.push(0);
    let mut bytes = Vec::with_capacity(wide.len() * 2);
    for w in wide {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    key.set_raw_value(
        name,
        &RegValue {
            bytes,
            vtype: if b.expand { REG_EXPAND_SZ } else { REG_SZ },
        },
    )
    .map_err(|e| {
        let msg = e.to_string();
        if msg.contains("denied") || msg.contains("permission") {
            "Needs admin rights — restart elevated and try again.".to_string()
        } else {
            format!("Cannot restore value: {msg}")
        }
    })?;
    Ok(())
}

#[tauri::command]
fn scan_startup() -> Result<StartupReport, String> {
    let mut entries = Vec::new();
    for (dir, location, admin) in startup_file_dirs() {
        entries.extend(scan_startup_dir(&dir, location, admin));
    }
    #[cfg(windows)]
    {
        use winreg::enums::*;
        entries.extend(scan_run_key(HKEY_CURRENT_USER, "HKCU", false));
        entries.extend(scan_run_key(HKEY_LOCAL_MACHINE, "HKLM", true));
    }
    for b in load_startup_manifest(&startup_backup_dir()) {
        entries.push(StartupEntry {
            id: b.id,
            name: b.name,
            command: b.command,
            location: b.location,
            enabled: false,
            needs_admin: b.needs_admin,
        });
    }
    entries.sort_by(|a, b| {
        b.enabled
            .cmp(&a.enabled)
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    #[cfg(windows)]
    let note = "HKLM entries and the all-users Startup folder need admin rights — restart elevated to change them.";
    #[cfg(target_os = "macos")]
    let note = "Disabling a login agent takes effect at your next login.";
    #[cfg(not(any(windows, target_os = "macos")))]
    let note = "System autostart entries need root to change.";
    Ok(StartupReport {
        entries,
        note: note.to_string(),
    })
}

#[tauri::command]
fn set_startup_enabled(ids: Vec<String>, enabled: bool) -> Result<TrashReport, String> {
    if ids.is_empty() {
        return Err("Nothing selected.".to_string());
    }
    let backup_dir = startup_backup_dir();
    let mut manifest = load_startup_manifest(&backup_dir);
    let mut results: Vec<TrashItem> = Vec::with_capacity(ids.len());
    let (mut ok_n, mut fail_n) = (0u64, 0u64);
    for id in ids.iter().take(200) {
        let r = if enabled {
            restore_startup_id(id, &backup_dir, &mut manifest)
        } else {
            disable_startup_id(id, &backup_dir, &mut manifest)
        };
        match r {
            Ok(name) => {
                ok_n += 1;
                results.push(TrashItem {
                    path: name,
                    ok: true,
                    error: String::new(),
                });
            }
            Err(e) => {
                fail_n += 1;
                results.push(TrashItem {
                    path: id.clone(),
                    ok: false,
                    error: e,
                });
            }
        }
    }
    if let Err(e) = save_startup_manifest(&backup_dir, &manifest) {
        results.push(TrashItem {
            path: "manifest.json".to_string(),
            ok: false,
            error: format!("Backup list not saved ({e}); files were still moved — restore them by hand from the backup folder."),
        });
        fail_n += 1;
    }
    Ok(TrashReport {
        results,
        trashed: ok_n,
        failed: fail_n,
    })
}

fn single_task(name: &str, ok: bool, detail: String) -> TrashReport {
    TrashReport {
        results: vec![TrashItem {
            path: name.to_string(),
            ok,
            error: detail,
        }],
        trashed: u64::from(ok),
        failed: u64::from(!ok),
    }
}

#[tauri::command]
fn flush_dns() -> Result<TrashReport, String> {
    #[cfg(windows)]
    {
        let out = std::process::Command::new("ipconfig")
            .args(["/flushdns"])
            .output()
            .map_err(|e| format!("ipconfig didn't run: {e}"))?;
        let msg = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(single_task("DNS cache", out.status.success(), tail(&msg, 300)))
    }
    #[cfg(target_os = "macos")]
    {
        let a = std::process::Command::new("dscacheutil")
            .args(["-flushcache"])
            .output();
        let b = std::process::Command::new("killall")
            .args(["-HUP", "mDNSResponder"])
            .output();
        let ok = a.as_ref().map(|o| o.status.success()).unwrap_or(false)
            && b.as_ref().map(|o| o.status.success()).unwrap_or(false);
        Ok(single_task(
            "DNS cache",
            ok,
            if ok {
                "Resolver cache flushed.".to_string()
            } else {
                "One of the flush steps failed.".to_string()
            },
        ))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        for prog in ["resolvectl", "systemd-resolve"] {
            let args: &[&str] = if prog == "resolvectl" {
                &["flush-caches"]
            } else {
                &["--flush-caches"]
            };
            match std::process::Command::new(prog).args(args).output() {
                Ok(o) => {
                    let msg = format!(
                        "{}\n{}",
                        String::from_utf8_lossy(&o.stdout),
                        String::from_utf8_lossy(&o.stderr)
                    );
                    return Ok(single_task(
                        "DNS cache",
                        o.status.success(),
                        tail(&msg, 300),
                    ));
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("{prog} didn't run: {e}")),
            }
        }
        Err("No systemd resolver found; nothing to flush.".to_string())
    }
}

// ---- App updater (v0.8): winget on Windows, Homebrew on macOS ----

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdate {
    name: String,
    id: String,
    version: String,
    available: String,
    source: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateScan {
    manager: String,
    updates: Vec<AppUpdate>,
    note: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateResult {
    id: String,
    ok: bool,
    message: String,
}

/// Last `max` chars of a log, for short per-app messages.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn tail(text: &str, max: usize) -> String {
    let t = text.trim();
    if t.chars().count() <= max {
        return t.to_string();
    }
    t.chars()
        .rev()
        .take(max)
        .collect::<String>()
        .chars()
        .rev()
        .collect()
}

/// Byte-safe column slice: clamps to char boundaries so multibyte names
/// (e.g. "HWiNFO®") can never panic the parser.
fn col_slice(line: &str, start: usize, end: usize) -> &str {
    let len = line.len();
    let mut s = start.min(len);
    let mut e = end.min(len);
    while s < len && !line.is_char_boundary(s) {
        s += 1;
    }
    while e > s && !line.is_char_boundary(e) {
        e -= 1;
    }
    line.get(s..e).unwrap_or("").trim()
}

fn is_single_token(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(|c| c.is_whitespace())
}

/// Parse `winget upgrade` table output. winget offers no stable
/// machine-readable format here, so column edges come from the header row
/// (names may contain spaces; Id/Version/Available/Source never do).
/// en-US headers assumed; anything else yields an empty list, never garbage.
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_winget_upgrade_table(text: &str) -> Vec<AppUpdate> {
    let mut lines = text.lines();
    let header = match lines.by_ref().find(|l| {
        l.starts_with("Name") && l.contains("Available") && l.contains("Source")
    }) {
        Some(h) => h,
        None => return Vec::new(),
    };
    let mut starts = Vec::with_capacity(5);
    for h in ["Name", "Id", "Version", "Available", "Source"] {
        match header.find(h) {
            Some(p) => starts.push(p),
            None => return Vec::new(),
        }
    }
    if starts.windows(2).any(|w| w[0] >= w[1]) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for line in lines {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if t.chars().all(|c| c == '-' || c == ' ') {
            continue; // ---- separator
        }
        if t.ends_with("available.") || t.starts_with("No ") {
            continue; // "N upgrades available." / "No applicable update found."
        }
        if let Some(u) = parse_winget_row(line, &starts) {
            out.push(u);
        }
    }
    out
}

#[cfg_attr(not(windows), allow(dead_code))]
fn parse_winget_row(line: &str, starts: &[usize]) -> Option<AppUpdate> {
    let ends = [starts[1], starts[2], starts[3], starts[4], usize::MAX];
    let name = col_slice(line, starts[0], ends[0]);
    let id = col_slice(line, starts[1], ends[1]);
    let version = col_slice(line, starts[2], ends[2]);
    let available = col_slice(line, starts[3], ends[3]);
    let source = col_slice(line, starts[4], ends[4]);
    if !name.is_empty()
        && [id, version, available, source]
            .iter()
            .all(|c| is_single_token(c))
    {
        return Some(AppUpdate {
            name: name.to_string(),
            id: id.to_string(),
            version: version.to_string(),
            available: available.to_string(),
            source: source.to_string(),
        });
    }
    // Fallback for rows whose multibyte names shift byte columns: the last
    // four whitespace tokens are Id/Version/Available/Source, but only when
    // Source is a known winget source — this keeps warning prose
    // ("6 package(s) have version numbers...") out of the list.
    let toks: Vec<&str> = line.split_whitespace().collect();
    if toks.len() < 5 {
        return None;
    }
    let n = toks.len();
    let (id, version, available, source) = (toks[n - 4], toks[n - 3], toks[n - 2], toks[n - 1]);
    if source != "winget" && source != "msstore" {
        return None;
    }
    let name_end = line.find(id).unwrap_or(0);
    let name = line.get(..name_end).unwrap_or("").trim();
    if name.is_empty()
        || !is_single_token(id)
        || !is_single_token(version)
        || !is_single_token(available)
    {
        return None;
    }
    Some(AppUpdate {
        name: name.to_string(),
        id: id.to_string(),
        version: version.to_string(),
        available: available.to_string(),
        source: source.to_string(),
    })
}

/// Parse `brew outdated --json=v2`. Value-based so extra brew fields can't
/// break us; unknown shapes yield an empty list.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_brew_outdated_json(text: &str) -> Vec<AppUpdate> {
    let v: serde_json::Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for (key, source) in [("formulae", "brew:formula"), ("casks", "brew:cask")] {
        let arr = match v.get(key).and_then(|a| a.as_array()) {
            Some(a) => a,
            None => continue,
        };
        for e in arr {
            let name = e.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let current = e
                .get("current_version")
                .and_then(|c| c.as_str())
                .unwrap_or("");
            let installed = e
                .get("installed_versions")
                .and_then(|iv| iv.as_array())
                .and_then(|iv| iv.first())
                .and_then(|iv| iv.as_str())
                .unwrap_or("?");
            if name.is_empty() || current.is_empty() || installed == current {
                continue;
            }
            out.push(AppUpdate {
                name: name.to_string(),
                id: name.to_string(),
                version: installed.to_string(),
                available: current.to_string(),
                source: source.to_string(),
            });
        }
    }
    out
}

#[tauri::command]
fn scan_updates() -> Result<UpdateScan, String> {
    #[cfg(windows)]
    {
        let out = std::process::Command::new("winget")
            .args([
                "upgrade",
                "--accept-source-agreements",
                "--disable-interactivity",
            ])
            .output()
            .map_err(|e| {
                format!(
                    "winget didn't run ({e}). Install App Installer from the Microsoft Store, then try again."
                )
            })?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let mut updates = parse_winget_upgrade_table(&text);
        if !out.status.success() && updates.is_empty() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("winget exited {}: {}", out.status, tail(&err, 400)));
        }
        updates.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(UpdateScan {
            manager: "winget".to_string(),
            updates,
            note: String::new(),
        })
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("brew")
            .args(["outdated", "--json=v2"])
            .output()
            .map_err(|e| {
                format!("Homebrew not found ({e}). Install it from https://brew.sh, then try again.")
            })?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("brew outdated failed: {}", tail(&err, 400)));
        }
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let mut updates = parse_brew_outdated_json(&text);
        updates.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(UpdateScan {
            manager: "brew".to_string(),
            updates,
            note: String::new(),
        })
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Ok(UpdateScan {
            manager: "none".to_string(),
            updates: Vec::new(),
            note: "App updates are supported on Windows (winget) and macOS (Homebrew) for now."
                .to_string(),
        })
    }
}

#[tauri::command]
fn apply_updates(ids: Vec<String>) -> Result<Vec<UpdateResult>, String> {
    if ids.is_empty() {
        return Err("Nothing selected.".to_string());
    }
    #[cfg(windows)]
    {
        let mut out = Vec::new();
        for id in ids.iter().take(500) {
            // --exact re-verifies the target at execution time: no fuzzy id.
            let r = std::process::Command::new("winget")
                .args([
                    "upgrade",
                    "--id",
                    id,
                    "--exact",
                    "--silent",
                    "--accept-source-agreements",
                    "--accept-package-agreements",
                    "--disable-interactivity",
                ])
                .output();
            match r {
                Ok(o) => {
                    let msg = format!(
                        "{}\n{}",
                        String::from_utf8_lossy(&o.stdout),
                        String::from_utf8_lossy(&o.stderr)
                    );
                    out.push(UpdateResult {
                        id: id.clone(),
                        ok: o.status.success(),
                        message: if o.status.success() {
                            "Updated.".to_string()
                        } else {
                            tail(&msg, 400)
                        },
                    });
                }
                Err(e) => out.push(UpdateResult {
                    id: id.clone(),
                    ok: false,
                    message: e.to_string(),
                }),
            }
        }
        Ok(out)
    }
    #[cfg(target_os = "macos")]
    {
        let mut out = Vec::new();
        for id in ids.iter().take(500) {
            let r = std::process::Command::new("brew")
                .args(["upgrade", id])
                .output();
            match r {
                Ok(o) => {
                    let msg = format!(
                        "{}\n{}",
                        String::from_utf8_lossy(&o.stdout),
                        String::from_utf8_lossy(&o.stderr)
                    );
                    out.push(UpdateResult {
                        id: id.clone(),
                        ok: o.status.success(),
                        message: if o.status.success() {
                            "Updated.".to_string()
                        } else {
                            tail(&msg, 400)
                        },
                    });
                }
                Err(e) => out.push(UpdateResult {
                    id: id.clone(),
                    ok: false,
                    message: e.to_string(),
                }),
            }
        }
        Ok(out)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = &ids;
        Err("App updates are supported on Windows (winget) and macOS (Homebrew) for now."
            .to_string())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            use tauri::menu::{Menu, MenuItem};
            use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
            use tauri::Manager;
            let show = MenuItem::with_id(app, "show", "Show OS Cleaner", true, None::<&str>)?;
            let hide = MenuItem::with_id(app, "hide", "Hide", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &hide, &quit])?;
            TrayIconBuilder::with_id("main")
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .tooltip("OS Cleaner")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "hide" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.hide();
                        }
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                })
                .build(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            scan_dir,
            list_roots,
            find_duplicates,
            trash_delete,
            scan_installer_orphans,
            backup_orphans,
            list_orphan_backup,
            restore_orphans,
            scan_remnants,
            is_elevated,
            restart_elevated,
            scan_drivers,
            scan_appx,
            remove_appx,
            run_component_cleanup,
            system_stats,
            active_drivers,
            remove_drivers,
            scan_leftovers,
            remove_leftover_keys,
            scan_updates,
            apply_updates,
            scan_downloads,
            scan_startup,
            set_startup_enabled,
            flush_dns,
            scan_containers,
            remove_images,
            find_similar_images,
            default_pictures_dir,
            scan_cloud_roots,
            scan_privacy,
            clear_privacy,
            scan_mail
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("oc-test-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a").join("deep")).unwrap();
        fs::write(dir.join("a").join("f1.bin"), vec![7u8; 1000]).unwrap();
        fs::write(dir.join("a").join("deep").join("f2.bin"), vec![7u8; 500]).unwrap();
        fs::write(dir.join("top.bin"), vec![7u8; 100]).unwrap();
        dir
    }

    #[test]
    fn aggregates_sizes_and_counts() {
        let dir = fixture("agg");
        let node = scan_path(&dir).unwrap();
        assert_eq!(node.size, 1600);
        assert_eq!(node.files, 3);
        assert!(node.dirs >= 2);
        let a = node.children.iter().find(|c| c.name == "a").unwrap();
        assert_eq!(a.size, 1500);
        assert_eq!(a.files, 2);
        let sizes: Vec<u64> = node.largest.iter().map(|f| f.size).collect();
        assert_eq!(sizes, vec![1000, 500, 100]);
        let mut names: Vec<&str> = node.oldest.iter().map(|f| f.name.as_str()).collect();
        names.sort();
        assert_eq!(names, vec!["f1.bin", "f2.bin", "top.bin"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn single_file_scans() {
        let dir = fixture("file");
        let node = scan_path(&dir.join("top.bin")).unwrap();
        assert_eq!(node.size, 100);
        assert_eq!(node.files, 1);
        assert!(node.children.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_path_errors() {
        let r = scan_path(Path::new("C:\\definitely-not-here-oc-test-12345"));
        assert!(r.is_err());
    }

    #[test]
    fn finds_duplicates() {
        let dir = fixture("dup");
        fs::write(dir.join("copy-of-f1.bin"), vec![7u8; 1000]).unwrap();
        let report = find_duplicates(dir.to_string_lossy().into_owned()).unwrap();
        assert_eq!(report.groups.len(), 1);
        assert_eq!(report.groups[0].size, 1000);
        assert_eq!(report.groups[0].files.len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn hardlink_counted_once() {
        let dir = fixture("hardlink");
        let target = dir.join("a").join("f1.bin");
        let link = dir.join("a").join("f1-link.bin");
        if fs::hard_link(&target, &link).is_err() {
            // Filesystem doesn't support hardlinks; skip.
            let _ = fs::remove_dir_all(&dir);
            return;
        }
        let node = scan_path(&dir).unwrap();
        // f1.bin counted once despite two names: 1600, not 2600.
        assert_eq!(node.size, 1600);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalizer_collapses_dots() {
        #[cfg(windows)]
        {
            assert_eq!(
                lexical_normal(Path::new("C:\\a\\..\\b\\.\\c")),
                PathBuf::from("C:\\b\\c")
            );
            assert_eq!(lexical_normal(Path::new("C:\\..")), PathBuf::from("C:\\"));
        }
        #[cfg(not(windows))]
        {
            assert_eq!(
                lexical_normal(Path::new("/a/../b/./c")),
                PathBuf::from("/b/c")
            );
        }
    }

    #[test]
    fn trash_roundtrip_moves_files_away() {
        let dir = fixture("trash");
        let a = dir.join("a").join("f1.bin");
        let b = dir.join("top.bin");
        let report = trash_delete(vec![
            a.to_string_lossy().into_owned(),
            b.to_string_lossy().into_owned(),
        ])
        .unwrap();
        assert_eq!(report.trashed, 2);
        assert_eq!(report.failed, 0);
        assert!(!a.exists());
        assert!(!b.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn trash_refuses_protected_and_missing() {
        let missing = std::env::temp_dir().join("oc-test-nope-12345-missing.bin");
        let home = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_default();
        let report = trash_delete(vec![
            "C:\\".to_string(),
            home,
            missing.to_string_lossy().into_owned(),
        ])
        .unwrap();
        assert_eq!(report.trashed, 0);
        assert_eq!(report.failed, 3);
        assert!(report.results.iter().all(|r| !r.ok));
    }

    #[test]
    fn trash_rejects_empty_and_huge_lists() {
        assert!(trash_delete(vec![]).is_err());
        let big = vec!["C:\\x".to_string(); TRASH_CAP + 1];
        assert!(trash_delete(big).is_err());
    }

    #[test]
    fn orphan_matching_is_case_insensitive() {
        let cached = vec![
            (
                "c:\\windows\\installer\\a.msi".to_string(),
                PathBuf::from("C:\\Windows\\Installer\\a.msi"),
                100,
            ),
            (
                "c:\\windows\\installer\\b.msi".to_string(),
                PathBuf::from("C:\\Windows\\Installer\\b.msi"),
                200,
            ),
        ];
        let mut referenced = HashSet::new();
        referenced.insert("c:\\windows\\installer\\b.msi".to_string());
        let orphans = find_orphans(&cached, &referenced);
        assert_eq!(orphans.len(), 1);
        assert_eq!(orphans[0].size, 100);
    }

    #[test]
    fn env_expansion_works() {
        unsafe { std::env::set_var("OC_TEST_VAR", "hello") };
        assert_eq!(expand_env("%OC_TEST_VAR%\\x"), "hello\\x");
        assert_eq!(expand_env("plain"), "plain");
        assert_eq!(expand_env("%OC_TEST_MISSING_zzz%"), "");
    }

    #[test]
    fn backup_roundtrip_stays_inside_allowed_root() {
        let dir = std::env::temp_dir().join(format!("oc-test-{}-backup", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let src = dir.join("src");
        let backup = dir.join("backup");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("x.msi"), vec![1u8; 10]).unwrap();
        let rep = move_paths_to_backup(
            &[src.join("x.msi").to_string_lossy().into_owned()],
            &backup,
            &src,
        )
        .unwrap();
        assert_eq!(rep.trashed, 1);
        assert!(backup.join("x.msi").exists());
        assert!(!src.join("x.msi").exists());
        let outside = std::env::temp_dir().join("oc-test-outside-x.msi");
        fs::write(&outside, vec![1u8; 5]).unwrap();
        let rep2 = move_paths_to_backup(
            &[outside.to_string_lossy().into_owned()],
            &backup,
            &src,
        )
        .unwrap();
        assert_eq!(rep2.failed, 1);
        assert!(outside.exists());
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&outside);
    }

    #[test]
    fn pnputil_parsing_and_superseded_flags() {
        let sample = "Published Name:     oem9.inf\nOriginal Name:      nv_dispi.inf\nProvider Name:      NVIDIA\nClass Name:         Display adapters\nDriver Version:     07/10/2024,32.0.15.6600\n\nPublished Name:     oem62.inf\nOriginal Name:      nv_dispi.inf\nProvider Name:      NVIDIA\nClass Name:         Display adapters\nDriver Version:     01/12/2024,31.0.15.1234\n";
        let mut drivers = parse_pnputil(sample);
        assert_eq!(drivers.len(), 2);
        assert_eq!(drivers[0].published, "oem9.inf");
        flag_superseded(&mut drivers);
        let old = drivers.iter().find(|d| d.published == "oem62.inf").unwrap();
        let new = drivers.iter().find(|d| d.published == "oem9.inf").unwrap();
        assert!(old.superseded);
        assert!(!new.superseded);
        assert_eq!(
            compare_versions("32.0.15.6600", "31.0.15.1234"),
            std::cmp::Ordering::Greater
        );
        let dirs = vec![
            "nv_dispi.inf_amd64_deadbeef".to_string(),
            "NV_DISPI.inf_amd64_cafe1234".to_string(),
        ];
        assert_eq!(
            match_repo_dirs("nv_dispi.inf", &dirs),
            vec![
                "nv_dispi.inf_amd64_deadbeef",
                "NV_DISPI.inf_amd64_cafe1234"
            ]
        );
        assert!(match_repo_dirs("other.inf", &dirs).is_empty());
    }

    #[test]
    fn appx_parsing_and_blocklist() {
        let json = r#"[{"Name":"Some.App","PackageFullName":"Some.App_1.0_x64__abc","Version":"1.0.0.0","IsFramework":false},{"Name":"Microsoft.Windows.ShellExperienceHost","PackageFullName":"Microsoft.Windows.ShellExperienceHost_1.0_neutral__xyz","Version":"1.0.0.0","IsFramework":false}]"#;
        let apps = parse_appx_list(json);
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].0, "Some.App");
        assert!(appx_blocked("Some.App", false).is_none());
        assert!(appx_blocked("Microsoft.Windows.ShellExperienceHost", false).is_some());
        assert!(appx_blocked("Anything", true).is_some());
        assert!(safe_arg("Some.App_1.0_x64__abc"));
        assert!(!safe_arg("a'b;rm"));
        assert!(!safe_arg(""));
    }

    #[test]
    fn dism_args_have_no_resetbase_or_analyze() {
        let args = dism_args();
        assert!(args.contains(&"/StartComponentCleanup"));
        assert!(!args.iter().any(|a| *a == "/ResetBase"));
        assert!(!args.iter().any(|a| a.contains("Analyze")));
    }

    #[test]
    fn remnants_find_empty_dirs_and_stale_temps() {
        let dir = std::env::temp_dir().join(format!("oc-test-{}-remnant", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("empty1")).unwrap();
        fs::create_dir_all(dir.join("full")).unwrap();
        fs::write(dir.join("full").join("keep.txt"), b"no").unwrap();
        fs::write(dir.join("old.tmp"), b"tmp").unwrap();
        fs::write(dir.join("old.log"), b"log").unwrap();
        let rep = scan_remnants(RemnantOptions {
            root: dir.to_string_lossy().into_owned(),
            min_age_days: 0,
        })
        .unwrap();
        assert_eq!(rep.empty_dirs.len(), 1);
        assert_eq!(rep.empty_dirs[0].name, "empty1");
        assert_eq!(rep.stale_files.len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn system_stats_are_sane() {
        let s = system_stats().unwrap();
        assert!(s.mem_total > 0);
        assert!(s.mem_total >= s.mem_used);
        assert!(!s.disks.is_empty());
        assert!(s.cpu >= 0.0);
    }

    #[test]
    fn driver_name_validation() {
        let mut active = HashSet::new();
        active.insert("oem9.inf".to_string());
        assert!(validate_driver_name("oem62.inf", &active).is_ok());
        assert!(validate_driver_name("oem9.inf", &active).is_err());
        assert!(validate_driver_name("OEM9.INF", &active).is_err());
        assert!(validate_driver_name("ntfs.inf", &active).is_err());
        assert!(validate_driver_name("oem1.inf;del", &active).is_err());
        assert!(validate_driver_name("", &active).is_err());
    }

    #[test]
    fn leftover_matching_and_key_guard() {
        let mut installed = HashSet::new();
        installed.insert(normalize_app_name("Google Chrome"));
        assert!(!likely_leftover("Google", 400, &installed));
        assert!(likely_leftover("DeadAppPro", 400, &installed));
        assert!(!likely_leftover("DeadAppPro", 30, &installed));
        assert!(!likely_leftover("cache", 400, &installed));
        assert!(valid_uninstall_key(
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{GUID-1234}"
        ));
        assert!(!valid_uninstall_key(
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run"
        ));
        assert!(!valid_uninstall_key("HKLM\\SOFTWARE\\x;del"));
    }

    #[cfg(not(windows))]
    #[test]
    fn windows_only_commands_err_elsewhere() {
        assert!(active_drivers().is_err());
        assert!(remove_drivers(vec!["oem1.inf".to_string()]).is_err());
        assert!(scan_leftovers().is_err());
        assert!(apply_updates(Vec::new()).is_err());
        assert!(remove_leftover_keys(vec!["HKLM\\SOFTWARE\\x".to_string()]).is_err());
    }

    const WINGET_TABLE: &str = concat!(
        "Name                Id              Version    Available  Source\n",
        "----------------------------------------------------------------------\n",
        "7-Zip               7zip.7zip       26.05      26.06      winget\n",
        "Foo  Bar Tool       foo.bar         1.0        2.0        winget\n",
        "HWiNFO® 64         hw.info         8.54       8.60       winget\n",
        "Calc                m.calc          1.0        1.1        msstore\n",
        "Same                s.same          2.0        2.0        winget\n",
        "6 package(s) have version numbers that cannot be determined. Use --include-unknown to see all results.\n",
        "5 upgrades available.\n",
    );

    #[test]
    fn winget_table_parses_rows_and_skips_prose() {
        let u = parse_winget_upgrade_table(WINGET_TABLE);
        let ids: Vec<&str> = u.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["7zip.7zip", "foo.bar", "hw.info", "m.calc", "s.same"]
        );
        assert_eq!(u[0].name, "7-Zip");
        assert_eq!(u[0].version, "26.05");
        assert_eq!(u[0].available, "26.06");
        assert_eq!(u[0].source, "winget");
        // Double space inside a name survives (positional columns, not split).
        assert_eq!(u[1].name, "Foo  Bar Tool");
        // Multibyte name never panics and parses whole.
        assert_eq!(u[2].name, "HWiNFO® 64");
        assert_eq!(u[2].available, "8.60");
        assert_eq!(u[3].source, "msstore");
    }

    #[test]
    fn winget_table_rejects_unknown_headers() {
        // Non-English headers (or no table at all) -> empty list, not garbage.
        assert!(parse_winget_upgrade_table("Nom  ID  Version  Disponible  Source\n").is_empty());
        assert!(parse_winget_upgrade_table("No applicable update found.\n").is_empty());
        assert!(parse_winget_upgrade_table("").is_empty());
    }

    #[test]
    fn winget_row_falls_back_when_columns_shift() {
        // Simulates a row whose byte columns don't match the header
        // (multibyte padding drift): right-anchored fallback still parses it.
        let starts = [0usize, 20, 30, 40, 50];
        let row = parse_winget_row("My App 1.0 my.app 1.0 2.0 winget", &starts).unwrap();
        assert_eq!(row.name, "My App 1.0");
        assert_eq!(row.id, "my.app");
        assert_eq!(row.available, "2.0");
        // ...but warning prose with an unknown trailing token stays out.
        assert!(
            parse_winget_row(
                "6 package(s) have version numbers that require attention please",
                &starts
            )
            .is_none()
        );
    }

    #[test]
    fn col_slice_never_panics_on_multibyte() {
        assert_eq!(col_slice("ab®cd", 0, 3), "ab");
        assert_eq!(col_slice("ab®cd", 2, 4), "®");
        assert_eq!(col_slice("x", 5, 99), "");
        assert_eq!(tail("abcdef", 4), "cdef");
        assert_eq!(tail("  ab  ", 4), "ab");
    }

    const BREW_JSON: &str = r#"{"formulae":[{"name":"git","installed_versions":["2.55.0"],"current_version":"2.56.1"}],"casks":[{"name":"vlc","installed_versions":["3.0.20"],"current_version":"3.0.21"},{"name":"same","installed_versions":["1.0"],"current_version":"1.0"}]}"#;

    #[test]
    fn brew_json_parses_formulae_and_casks() {
        let u = parse_brew_outdated_json(BREW_JSON);
        assert_eq!(u.len(), 2);
        assert_eq!(u[0].id, "git");
        assert_eq!(u[0].version, "2.55.0");
        assert_eq!(u[0].available, "2.56.1");
        assert_eq!(u[0].source, "brew:formula");
        assert_eq!(u[1].id, "vlc");
        assert_eq!(u[1].source, "brew:cask");
    }

    #[test]
    fn brew_json_rejects_garbage() {
        assert!(parse_brew_outdated_json("not json").is_empty());
        assert!(parse_brew_outdated_json("{}").is_empty());
    }

    #[test]
    fn download_kind_classifies() {
        assert_eq!(download_kind("setup.exe"), "installer");
        assert_eq!(download_kind("SETUP.EXE"), "installer");
        assert_eq!(download_kind("app.dmg"), "installer");
        assert_eq!(download_kind("pkg.deb"), "installer");
        assert_eq!(download_kind("a.tar.gz"), "archive");
        assert_eq!(download_kind("x.zip"), "archive");
        assert_eq!(download_kind("w.iso"), "diskimage");
        assert_eq!(download_kind("m.mp4"), "media");
        assert_eq!(download_kind("p.jpg"), "media");
        assert_eq!(download_kind("d.pdf"), "document");
        assert_eq!(download_kind("noext"), "other");
        assert_eq!(download_kind("weird.xyz"), "other");
    }

    #[test]
    fn downloads_dir_scans_sorted() {
        let dir = std::env::temp_dir().join(format!("oc-test-dl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("a.zip"), vec![1u8; 100]).unwrap();
        fs::write(dir.join("sub").join("b.exe"), vec![2u8; 500]).unwrap();
        let rep = scan_downloads_dir(&dir);
        assert_eq!(rep.entries.len(), 2);
        assert_eq!(rep.total_bytes, 600);
        assert_eq!(rep.entries[0].name, "b.exe");
        assert_eq!(rep.entries[0].kind, "installer");
        assert_eq!(rep.entries[1].kind, "archive");
        assert_eq!(rep.entries[0].age_days, 0);
        assert!(!rep.truncated);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn desktop_file_parses() {
        let (n, e) =
            parse_desktop_file("[Desktop Entry]\nName=Foo App\nExec=/usr/bin/foo --x\n");
        assert_eq!(n.as_deref(), Some("Foo App"));
        assert_eq!(e.as_deref(), Some("/usr/bin/foo --x"));
        let (n, e) = parse_desktop_file("nothing here\n");
        assert!(n.is_none() && e.is_none());
    }

    #[test]
    fn launchd_plist_parses() {
        let with_prog = "<dict><key>Label</key><string>com.x.y</string><key>Program</key><string>/bin/y</string></dict>";
        let (l, p) = parse_launchd_plist(with_prog);
        assert_eq!(l.as_deref(), Some("com.x.y"));
        assert_eq!(p.as_deref(), Some("/bin/y"));
        let with_args = "<dict><key>Label</key><string>com.x.z</string><key>ProgramArguments</key><array><string>/bin/z</string><string>--a</string></array></dict>";
        let (l, p) = parse_launchd_plist(with_args);
        assert_eq!(l.as_deref(), Some("com.x.z"));
        assert_eq!(p.as_deref(), Some("/bin/z"));
        assert_eq!(parse_launchd_plist("garbage"), (None, None));
    }

    #[test]
    fn run_id_parses_and_rejects() {
        assert_eq!(parse_run_id("run:HKCU:Foo"), Ok(("HKCU", "Foo")));
        assert_eq!(parse_run_id("run:HKLM:A:B"), Ok(("HKLM", "A:B")));
        assert!(parse_run_id("run:HKCU:").is_err());
        assert!(parse_run_id("run:HKCU:a\\b").is_err());
        assert!(parse_run_id("run:XX:a").is_err());
        assert!(parse_run_id("bogus:x").is_err());
    }

    #[test]
    fn startup_dir_scan_filters_kind() {
        let dir = std::env::temp_dir().join(format!("oc-test-sd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (ext, _) = startup_file_kind();
        fs::write(dir.join(format!("b.{ext}")), b"x").unwrap();
        fs::write(dir.join(format!("a.{ext}")), b"x").unwrap();
        fs::write(dir.join("note.txt"), b"x").unwrap();
        let entries = scan_startup_dir(&dir, "Loc", false);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["a", "b"]);
        assert!(entries.iter().all(|e| e.enabled && !e.needs_admin));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_file_disable_restore_roundtrip() {
        let base = std::env::temp_dir().join(format!("oc-test-su-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let startdir = base.join("startup");
        let backup = base.join("backup");
        fs::create_dir_all(&startdir).unwrap();
        let (ext, prefix) = startup_file_kind();
        let victim = startdir.join(format!("victim.{ext}"));
        fs::write(&victim, b"dummy").unwrap();
        let id = format!("{prefix}:{}", victim.to_string_lossy());
        let dirs = vec![(startdir.clone(), "Test startup", false)];
        let mut manifest = Vec::new();
        // Outside the allowed root: refused.
        let outside = base.join(format!("evil.{ext}"));
        fs::write(&outside, b"x").unwrap();
        let evil_id = format!("{prefix}:{}", outside.to_string_lossy());
        assert!(disable_startup_id_in(&evil_id, &backup, &mut manifest, &dirs).is_err());
        // Disable moves the file and records the manifest.
        let name = disable_startup_id_in(&id, &backup, &mut manifest, &dirs).unwrap();
        assert!(!victim.exists());
        assert_eq!(manifest.len(), 1);
        assert_eq!(manifest[0].origin, victim.to_string_lossy());
        assert!(disable_startup_id_in(&id, &backup, &mut manifest, &dirs).is_err());
        // The manifest survives a save/load cycle.
        save_startup_manifest(&backup, &manifest).unwrap();
        let loaded = load_startup_manifest(&backup);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, id);
        // Restore puts it back and clears the manifest.
        let back = restore_startup_id(&id, &backup, &mut manifest).unwrap();
        assert_eq!(back, name);
        assert!(victim.exists());
        assert!(manifest.is_empty());
        assert!(restore_startup_id(&id, &backup, &mut manifest).is_err());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn startup_commands_reject_empty() {
        assert!(set_startup_enabled(Vec::new(), false).is_err());
    }

    const DOCKER_SAMPLE: &str = concat!(
        "{\"Repository\":\"isdm-linux-build\",\"Tag\":\"x64\",\"ID\":\"25f824f2d733\",\"Size\":\"3.79GB\",\"Containers\":\"0\"}\n",
        "{\"Repository\":\"debian\",\"Tag\":\"bookworm-slim\",\"ID\":\"e67eeead736f\",\"Size\":\"116MB\",\"Containers\":\"2\"}\n",
        "{\"Repository\":\"\\u003cnone\\u003e\",\"Tag\":\"\\u003cnone\\u003e\",\"ID\":\"abc123\",\"Size\":\"12.1MB\",\"Containers\":\"0\"}\n",
        "not json\n",
    );

    #[test]
    fn docker_images_parse() {
        let imgs = parse_docker_images(DOCKER_SAMPLE);
        assert_eq!(imgs.len(), 3);
        assert_eq!(imgs[0].id, "25f824f2d733");
        assert_eq!(imgs[0].size, (3.79 * 1024.0 * 1024.0 * 1024.0) as u64);
        assert!(!imgs[0].used && !imgs[0].dangling);
        assert_eq!(imgs[1].repository, "debian");
        assert!(imgs[1].used);
        assert!(imgs[2].dangling);
        assert_eq!(imgs[2].repository, "<none>");
    }

    #[test]
    fn human_sizes_parse() {
        assert_eq!(parse_human_size("116MB"), 116 * 1024 * 1024);
        assert_eq!(
            parse_human_size("1.5gb"),
            (1.5 * 1024.0 * 1024.0 * 1024.0) as u64
        );
        assert_eq!(parse_human_size("2KiB"), 2048);
        assert_eq!(parse_human_size("42B"), 42);
        assert_eq!(parse_human_size("N/A"), 0);
        assert_eq!(parse_human_size("bogus"), 0);
        assert_eq!(parse_human_size(""), 0);
    }

    #[test]
    fn remove_images_rejects_empty() {
        assert!(remove_images(Vec::new()).is_err());
    }

    fn test_image(id: &str, used: bool) -> ContainerImage {
        ContainerImage {
            id: id.to_string(),
            repository: "repo".to_string(),
            tag: "t".to_string(),
            size: 1,
            size_text: "1B".to_string(),
            used,
            dangling: false,
        }
    }

    #[test]
    fn removal_gate_refuses_used_and_missing() {
        let live = vec![test_image("aaa111", true), test_image("bbb222", false)];
        assert!(matches!(
            removal_gate("aaa111", &live),
            RemovalGate::Refused(_)
        ));
        assert!(matches!(removal_gate("bbb", &live), RemovalGate::Allowed(_)));
        assert!(matches!(removal_gate("zzz", &live), RemovalGate::Gone));
    }

    fn paint_split(path: &Path, speck: bool) {
        let mut img = image::RgbImage::new(64, 64);
        for (x, _, p) in img.enumerate_pixels_mut() {
            *p = if x < 32 {
                image::Rgb([0, 0, 0])
            } else {
                image::Rgb([255, 255, 255])
            };
        }
        if speck {
            img.put_pixel(10, 10, image::Rgb([255, 0, 0]));
        }
        img.save(path).unwrap();
    }

    fn paint_solid(path: &Path) {
        let mut img = image::RgbImage::new(64, 64);
        for p in img.pixels_mut() {
            *p = image::Rgb([128, 128, 128]);
        }
        img.save(path).unwrap();
    }

    #[test]
    fn dhash_groups_near_and_splits_far() {
        let dir = std::env::temp_dir().join(format!("oc-test-sim-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        paint_split(&dir.join("a.png"), false);
        paint_split(&dir.join("b.png"), true);
        paint_solid(&dir.join("c.png"));
        paint_split(&dir.join("q.jpg"), false);
        fs::write(dir.join("bad.png"), b"not a png").unwrap();
        fs::write(dir.join("note.txt"), "ignored").unwrap();
        assert!(is_image_file("P.JPG") && !is_image_file("note.txt"));
        let ha = hash_image(&dir.join("a.png")).unwrap();
        let hb = hash_image(&dir.join("b.png")).unwrap();
        let hc = hash_image(&dir.join("c.png")).unwrap();
        let hj = hash_image(&dir.join("q.jpg")).unwrap();
        assert!(
            (ha ^ hb).count_ones() <= SIMILAR_DIST,
            "near-dup distance too big"
        );
        assert!(
            (ha ^ hc).count_ones() > SIMILAR_DIST,
            "far pair would group"
        );
        assert!((ha ^ hj).count_ones() < (ha ^ hc).count_ones());
        let rep = scan_similar_dir(&dir);
        assert_eq!(rep.scanned, 4);
        assert_eq!(rep.errors, 1);
        assert_eq!(rep.groups.len(), 1);
        // a, b and the jpeg re-encode land together.
        assert_eq!(rep.groups[0].files.len(), 3);
        assert!(!rep.truncated);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn process_matcher_spots_browsers() {
        assert!(process_matches("chrome.exe", &["chrome.exe"]));
        assert!(process_matches("Google Chrome", &["google chrome"]));
        assert!(!process_matches("notchrome", &["chrome.exe"]));
        assert!(!process_matches("anything", &[]));
        for id in ["chrome", "edge", "brave", "firefox"] {
            assert!(!browser_proc_words(id).is_empty());
        }
    }

    fn privacy_fixture(tag: &str) -> (PathBuf, Vec<(String, String, PathBuf)>) {
        let base = std::env::temp_dir().join(format!("oc-test-pr-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let chrome = base.join("chrome_data");
        let def = chrome.join("Default");
        fs::create_dir_all(def.join("Cache")).unwrap();
        fs::write(def.join("Cache").join("f.bin"), vec![1u8; 100]).unwrap();
        fs::write(def.join("Cookies"), vec![2u8; 50]).unwrap();
        fs::write(def.join("History"), vec![3u8; 60]).unwrap();
        fs::create_dir_all(chrome.join("Profile 1").join("Cache")).unwrap();
        fs::write(
            chrome.join("Profile 1").join("Cache").join("x"),
            vec![4u8; 10],
        )
        .unwrap();
        fs::create_dir_all(chrome.join("System Profile")).unwrap();
        let ff = base.join("ff_profiles");
        let prof = ff.join("abc.default");
        fs::create_dir_all(prof.join("cache2")).unwrap();
        fs::write(prof.join("cache2").join("y"), vec![5u8; 20]).unwrap();
        fs::write(prof.join("cookies.sqlite"), vec![6u8; 5]).unwrap();
        fs::write(prof.join("places.sqlite"), vec![7u8; 6]).unwrap();
        let roots = vec![
            ("chrome".to_string(), "Chrome".to_string(), chrome),
            ("firefox".to_string(), "Firefox".to_string(), ff),
        ];
        (base, roots)
    }

    #[test]
    fn privacy_scan_finds_self_describing_profiles() {
        let (base, roots) = privacy_fixture("scan");
        let mut running = HashSet::new();
        running.insert("firefox".to_string());
        let rep = scan_privacy_in(&roots, &running);
        assert_eq!(rep.profiles.len(), 3);
        let def = rep.profiles.iter().find(|p| p.profile == "Default").unwrap();
        assert_eq!(def.cache_bytes, 100);
        assert_eq!(def.cookies_bytes, 50);
        assert_eq!(def.history_bytes, 60);
        assert!(!def.running);
        let ff = rep.profiles.iter().find(|p| p.browser == "firefox").unwrap();
        assert_eq!(ff.profile, "abc.default");
        assert_eq!(ff.cache_bytes, 20);
        assert_eq!(ff.cookies_bytes, 5);
        assert_eq!(ff.history_bytes, 6);
        assert!(ff.running);
        assert!(rep.profiles.iter().all(|p| p.profile != "System Profile"));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn privacy_clear_guards_and_clears() {
        let (base, roots) = privacy_fixture("clear");
        let mk = |browser: &str, profile: &str, kinds: &[&str]| PrivacyItem {
            browser: browser.to_string(),
            profile: profile.to_string(),
            kinds: kinds.iter().map(|k| k.to_string()).collect(),
        };
        // Running browser: refused, files untouched.
        let mut running = HashSet::new();
        running.insert("chrome".to_string());
        let r = clear_privacy_in(
            &[mk("chrome", "Default", &["cache"])],
            &roots,
            &running,
        );
        assert_eq!(r.failed, 1);
        assert!(roots[0].2.join("Default").join("Cache").join("f.bin").is_file());
        // Unknown browser / kind / profile: refused.
        let empty = HashSet::new();
        let r = clear_privacy_in(&[mk("opera", "Default", &["cache"])], &roots, &empty);
        assert_eq!(r.failed, 1);
        let r = clear_privacy_in(&[mk("chrome", "../evil", &["cache"])], &roots, &empty);
        assert_eq!(r.failed, 1);
        let r = clear_privacy_in(&[mk("chrome", "Default", &["passwords"])], &roots, &empty);
        assert_eq!(r.failed, 1);
        // Happy path: cache emptied (dir kept), cookies/history files gone.
        let r = clear_privacy_in(
            &[mk("chrome", "Default", &["cache", "cookies", "history"])],
            &roots,
            &empty,
        );
        assert_eq!(r.failed, 0);
        assert_eq!(r.trashed, 3);
        let def = roots[0].2.join("Default");
        assert!(def.join("Cache").is_dir());
        assert!(!def.join("Cache").join("f.bin").exists());
        assert!(!def.join("Cookies").exists());
        assert!(!def.join("History").exists());
        // Idempotent: missing targets still report ok.
        let r = clear_privacy_in(
            &[mk("chrome", "Default", &["cache", "cookies", "history"])],
            &roots,
            &empty,
        );
        assert_eq!(r.failed, 0);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn privacy_and_cloud_commands_smoke() {
        assert!(clear_privacy(Vec::new()).is_err());
        let _roots: Vec<CloudRoot> = scan_cloud_roots();
    }

    fn mail_fixture_mbox() -> String {
        // 'A' is valid base64 (zero bytes): 1_400_000 chars ≈ 1.05 MB decoded.
        let big = "A".repeat(1_400_000);
        let mut mbox = String::new();
        mbox.push_str("From sender@example.com Mon Nov 30 12:00:00 2026\n");
        mbox.push_str("From: alice@example.com\nSubject: plain note\nDate: Mon, 30 Nov 2026 12:00:00 +0000\nContent-Type: text/plain\n\njust words\n>From escaped line stays in body\n");
        mbox.push_str("From sender@example.com Mon Nov 30 12:01:00 2026\n");
        mbox.push_str("From: bob@example.com\nSubject: the big file\nDate: Mon, 30 Nov 2026 12:01:00 +0000\nContent-Type: multipart/mixed; boundary=\"XYZ\"\n\n--XYZ\nContent-Type: text/plain\n\nsee attached\n--XYZ\nContent-Type: application/pdf; name=\"big-report.pdf\"\nContent-Disposition: attachment; filename=\"big-report.pdf\"\nContent-Transfer-Encoding: base64\n\n");
        mbox.push_str(&big);
        mbox.push_str("\n--XYZ--\n");
        mbox.push_str("From sender@example.com Mon Nov 30 12:02:00 2026\n");
        mbox.push_str("From: carol@example.com\nSubject: tiny\nDate: Mon, 30 Nov 2026 12:02:00 +0000\nContent-Type: multipart/mixed; boundary=B2\n\n--B2\nContent-Type: text/plain; name=\"small.txt\"\nContent-Transfer-Encoding: base64\n\nQUJD\n--B2--\n");
        mbox
    }

    fn empty_mail_report() -> MailReport {
        MailReport {
            attachments: Vec::new(),
            scanned_messages: 0,
            errors: 0,
            mailboxes: Vec::new(),
            truncated: false,
            note: String::new(),
        }
    }

    #[test]
    fn mbox_scan_finds_only_large_attachments() {
        let dir = std::env::temp_dir().join(format!("oc-test-mb-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mbox = dir.join("Inbox");
        fs::write(&mbox, mail_fixture_mbox()).unwrap();
        let mut rep = empty_mail_report();
        scan_mbox_file(&mbox, "Thunderbird", "Local Folders/Inbox", &mut rep);
        assert_eq!(rep.scanned_messages, 3);
        assert_eq!(rep.errors, 0);
        assert_eq!(rep.attachments.len(), 1);
        let a = &rep.attachments[0];
        assert_eq!(a.filename, "big-report.pdf");
        assert_eq!(a.from, "bob@example.com");
        assert_eq!(a.subject, "the big file");
        assert_eq!(a.mailbox, "Thunderbird");
        assert!((a.size as i64 - 1_050_000).abs() < 1000, "size {}", a.size);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn emlx_and_nested_multipart_parse() {
        let dir = std::env::temp_dir().join(format!("oc-test-em-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let big = "A".repeat(1_400_000);
        let mut msg = String::from("From: d@example.com\nSubject: nested\nDate: Tue\nContent-Type: multipart/mixed; boundary=OUTER\n\n--OUTER\nContent-Type: multipart/related; boundary=INNER\n\n--INNER\nContent-Type: application/zip; name=\"C:\\\\tmp\\\\deep.zip\"\nContent-Disposition: attachment; filename=\"deep.zip\"\nContent-Transfer-Encoding: base64\n\n");
        msg.push_str(&big);
        msg.push_str("\n--INNER--\n--OUTER--\n");
        let emlx = dir.join("1.emlx");
        fs::write(&emlx, format!("{}\n{msg}", msg.len())).unwrap();
        let mut rep = empty_mail_report();
        scan_emlx_file(&emlx, "Apple Mail", "INBOX", &mut rep);
        assert_eq!(rep.scanned_messages, 1);
        assert_eq!(rep.attachments.len(), 1);
        assert_eq!(rep.attachments[0].filename, "deep.zip");
        assert_eq!(rep.attachments[0].mailbox, "Apple Mail");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mail_edge_cases_never_crash() {
        let mut rep = empty_mail_report();
        scan_one_message(b"no headers here, no From line", "T", "F", &mut rep);
        scan_one_message(b"From: x\nSubject: y\n\nbody", "T", "F", &mut rep);
        scan_one_message(
            b"From: x\nContent-Type: multipart/mixed\n\nno boundary anywhere",
            "T",
            "F",
            &mut rep,
        );
        assert_eq!(rep.scanned_messages, 3);
        assert!(rep.attachments.is_empty());
        assert_eq!(decoded_len("QUJD", "base64"), 3);
        assert_eq!(decoded_len("QUI=", "base64"), 2);
        assert_eq!(decoded_len("hello", "7bit"), 5);
        assert_eq!(clean_filename("C:\\dir\\a.pdf"), "a.pdf");
        assert_eq!(clean_filename(""), "(unnamed)");
        assert_eq!(
            boundary_of("multipart/mixed; boundary=\"XYZ\"; x=1"),
            Some("XYZ".to_string())
        );
        assert_eq!(boundary_of("text/plain"), None);
        let dir = std::env::temp_dir().join(format!("oc-test-mg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut rep2 = empty_mail_report();
        scan_mbox_file(&dir.join("missing"), "T", "F", &mut rep2);
        assert_eq!(rep2.errors, 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
