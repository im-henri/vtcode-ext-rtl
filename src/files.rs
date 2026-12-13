//! File membership comes from the language worker, never from a second scan.
//! Sort each name once on arrival. Sorting a full workspace of long paths in
//! a single sidebar call can exceed the Wasm instruction budget.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use views::{copy, row, section};
use vtcode_extension_api::language::Navigation;

#[derive(Default)]
pub(super) struct Index {
    // Encoded URI directories (including the slash) and their basenames.
    dirs: BTreeMap<String, BTreeSet<String>>,
    path_bytes: usize,
}

// Reserve room for one heading per file, JSON, copy actions and source
// previews in the host's 4096-row / 2 MiB response budget.
const FILES: usize = 1500;
const PATH_BYTES: usize = 200 * 1024;

fn split(uri: &str) -> (&str, &str) {
    uri.split_at(uri.rfind('/').map_or(0, |i| i + 1))
}

fn decode(s: &str) -> String {
    percent_decode_str(s).decode_utf8_lossy().into_owned()
}

fn path(uri: &str) -> String {
    let path = uri.strip_prefix("file://").unwrap_or(uri);
    if path.starts_with('/') && path.as_bytes().get(2) == Some(&b':') {
        decode(&path[1..])
    } else {
        decode(path)
    }
}

// The sidebar rejects labels over 1 KiB and control characters.
fn label(encoded: &str) -> String {
    let mut name = decode(encoded);
    if name.len() > 1024 {
        name = format!("…{}", &name[name.ceil_char_boundary(name.len() - 1021)..]);
    }
    name.replace(char::is_control, "�")
}

impl Index {
    pub fn add(&mut self, uri: &str) {
        let (dir, name) = split(uri);
        let files = if let Some(files) = self.dirs.get_mut(dir) {
            files
        } else {
            self.dirs.entry(dir.to_owned()).or_default()
        };
        files.insert(name.to_owned());
        self.path_bytes += uri.len();
    }

    pub fn remove(&mut self, uri: &str) {
        let (dir, name) = split(uri);
        if let Some(files) = self.dirs.get_mut(dir)
            && files.remove(name)
        {
            self.path_bytes -= uri.len();
            if files.is_empty() {
                self.dirs.remove(dir);
            }
        }
    }

    // The first and last sorted paths bound the prefix shared by all folders.
    // Keep its last component to identify the design even in older hosts.
    fn prefix(&self) -> &str {
        let first = self.dirs.first_key_value().unwrap().0.as_str();
        let last = self.dirs.last_key_value().unwrap().0.as_str();
        let mut common = first;
        while !last.starts_with(common) {
            common = split(common.trim_end_matches('/')).0;
        }
        common
    }
}

// Both the folder list and the contents of an individual folder can be
// larger than a reply. Split at file boundaries, never truncate a result.
fn ranges<'a>(names: impl Iterator<Item = &'a String>, dir_len: usize) -> Vec<Range<usize>> {
    let (mut start, mut end, mut bytes) = (0, 0, 0);
    let mut pages = Vec::new();
    for name in names {
        let size = dir_len + name.len();
        if end > start && (end - start >= FILES || bytes + size > PATH_BYTES) {
            pages.push(start..end);
            start = end;
            bytes = 0;
        }
        end += 1;
        bytes += size;
    }
    pages.push(start..end);
    pages
}

fn step(trail: &[Value], kind: &str) -> Option<usize> {
    trail
        .iter()
        .find_map(|s| s.as_str()?.strip_prefix(kind)?.parse().ok())
}

impl Navigator {
    pub(super) fn active_files(&self, current: &str, method: &str, params: &Value) -> Value {
        let index = &self.files;
        let paged = self.docs.len() > FILES || index.path_bytes > PATH_BYTES;
        // A normal project's complete outline survives cursor movement. Only
        // a large project's drill-down needs interactive inspect requests.
        if (method == "vtcode/inspect") != paged {
            return Value::Null;
        }
        if self.docs.is_empty() {
            return Value::Array(Vec::new());
        }
        let compact = params["sourceBrowser"] == true;
        let mut rows = Vec::new();
        if !compact {
            rows.push(row(
                "context",
                "Active files",
                self.docs.len().to_string(),
                None,
            ));
        }
        if !current.is_empty() && !self.docs.contains_key(current) {
            rows.push(row("info", "Current file outside selection", "", None));
        }
        let common = index.prefix();
        let prefix = split(common.trim_end_matches('/')).0.len();
        let folder_name = |dir: &str| {
            if compact {
                let relative = dir.strip_prefix(common).unwrap_or(dir);
                let display = if relative.is_empty() {
                    &dir[prefix..]
                } else {
                    relative
                };
                label(display.trim_end_matches('/'))
            } else {
                label(&dir[prefix..])
            }
        };
        let trail = params["trail"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut selected = 0..index.dirs.len();
        if paged {
            if let Some(i) = step(trail, "folder:").filter(|i| *i < index.dirs.len()) {
                selected = i..i + 1;
            } else {
                let pages = ranges(index.dirs.keys(), 0);
                if let Some(range) = pages.get(step(trail, "dirs:").unwrap_or(usize::MAX)) {
                    selected = range.clone();
                } else if pages.len() > 1 {
                    for (i, range) in pages.iter().enumerate() {
                        let mut item = row(
                            "more",
                            format!("Folders {}–{}", range.start + 1, range.end),
                            "open ›",
                            None,
                        );
                        item.navigation = Some(Navigation::Push(format!("dirs:{i}")));
                        rows.push(item);
                    }
                    return views::finish(rows);
                }
                for (i, (dir, files)) in index
                    .dirs
                    .iter()
                    .enumerate()
                    .skip(selected.start)
                    .take(selected.len())
                {
                    let here = dir == split(current).0;
                    let mut item = row(
                        if here { "focus" } else { "more" },
                        folder_name(dir),
                        format!("{} ›", files.len()),
                        None,
                    );
                    item.navigation = Some(Navigation::Push(format!("folder:{i}")));
                    rows.push(item);
                }
                return views::finish(rows);
            }
        }
        for (dir, files) in index.dirs.iter().skip(selected.start).take(selected.len()) {
            let folder = folder_name(dir);
            let mut shown = 0..files.len();
            if paged {
                let pages = ranges(files.iter(), dir.len());
                if pages.len() > 1 {
                    if let Some(range) = pages.get(step(trail, "page:").unwrap_or(usize::MAX)) {
                        shown = range.clone();
                        rows.push(row(
                            "context",
                            format!("Files {}–{}", shown.start + 1, shown.end),
                            format!("of {}", files.len()),
                            None,
                        ));
                    } else {
                        section(&mut rows, &folder, files.len());
                        for (i, range) in pages.iter().enumerate() {
                            let name = files.iter().nth(range.start).unwrap();
                            let mut item =
                                row("more", label(name), format!("{} ›", range.len()), None);
                            item.navigation = Some(Navigation::Push(format!("page:{i}")));
                            rows.push(item);
                        }
                        return views::finish(rows);
                    }
                }
            }
            // Show top-level files directly. Leave large sibling folders
            // folded and let the host's filter search all their children.
            let grouped =
                !compact || dir != common || paged || (index.dirs.len() > 1 && files.len() > 8);
            if grouped {
                section(&mut rows, &folder, shown.len());
                rows.last_mut().unwrap().collapsed =
                    compact && !paged && dir != split(current).0 && self.docs.len() > 12;
            }
            for name in files.iter().skip(shown.start).take(shown.len()) {
                let uri = format!("{dir}{name}");
                let doc = &self.docs[&uri];
                // Prefer a design unit over a license header or include guard.
                let target = doc
                    .decls
                    .iter()
                    .find(|d| matches!(d.kind, "module" | "interface" | "package"))
                    .map_or_else(|| file_location(&uri), |d| location(&uri, doc, d.name));
                let (kind, detail) = if uri == current {
                    ("focus", if compact { "" } else { "current" })
                } else {
                    ("file", "")
                };
                let mut item = row(kind, label(name), detail, Some(target));
                item.depth = u8::from(compact && grouped);
                item.actions.push(copy("file path", path(&uri)));
                rows.push(item);
            }
        }
        views::finish(rows)
    }
}
