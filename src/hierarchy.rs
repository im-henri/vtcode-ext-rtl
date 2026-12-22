//! The instance tree around the module at the cursor: the modules above that
//! instantiate it, and what it instantiates. Each branch opens on demand, and
//! only then are the sources it needs looked for.
use super::*;
use syntax::Instance;
use views::{copy, finish, jump, row, section};
use vtcode_extension_api::language::Row;

/// Levels below the module. The host draws no more.
const DEPTH: usize = 12;
const PER_LEVEL: usize = 512;
const ROWS: usize = 3000;

struct Tree<'a> {
    n: &'a Navigator,
    expanded: HashSet<&'a str>,
    rows: Vec<Row>,
}

impl Navigator {
    /// The instances written in a module, in source order.
    pub(super) fn children<'a>(
        &'a self,
        module: Symbol<'a>,
    ) -> Vec<(&'a str, &'a Document, &'a Instance)> {
        let collect = |uri: &'a str, doc: &'a Document| {
            let mut unit = None;
            doc.instances.iter().filter_map(move |inst| {
                let scope = doc.scope_at[inst.ty];
                let (_, inside) = unit.filter(|&(s, _)| s == scope).unwrap_or_else(|| {
                    let inside = doc.unit(scope).is_some_and(|d| {
                        std::ptr::eq(d, module.decl)
                            || doc.vhdl.is_some()
                                && doc.text(d.name).eq_ignore_ascii_case(module.name())
                    });
                    (scope, inside)
                });
                unit = Some((scope, inside));
                inside.then_some((uri, doc, inst))
            })
        };
        if module.doc.vhdl.is_none() {
            return collect(module.uri, module.doc).collect();
        }
        // Architectures can be in files of their own.
        let mut files: Vec<_> = self
            .globals
            .get(&module.name().to_ascii_lowercase())
            .into_iter()
            .flatten()
            .filter_map(|uri| self.docs.get_key_value(uri))
            .filter(|(_, d)| d.vhdl.is_some())
            .collect();
        files.sort_by_key(|(uri, _)| *uri);
        files.dedup_by_key(|(uri, _)| *uri);
        files
            .into_iter()
            .flat_map(|(uri, doc)| collect(uri, doc))
            .collect()
    }

    pub(super) fn hierarchy(
        &self,
        uri: &str,
        doc: &Document,
        at: Option<usize>,
        params: &Value,
    ) -> Value {
        let unit = at
            .and_then(|i| {
                // The header's name is still outside of the module's scope.
                let named = doc.decls.iter().find(|d| d.name == i && d.kind == "module");
                named.or_else(|| doc.unit(doc.scope_at[i]))
            })
            .or_else(|| {
                doc.decls
                    .iter()
                    .find(|d| matches!(d.kind, "module" | "interface"))
            });
        let Some(decl) = unit else {
            return finish(vec![row("info", "Open a module or entity", "", None)]);
        };
        let mut module = Symbol { uri, doc, decl };
        if module.arch_only()
            && let Some(entity) = self.global(uri, module.name())
        {
            module = entity;
        }
        let parents = self.instances(module);
        let children = self.children(module);
        let mut tree = Tree {
            n: self,
            expanded: params["expanded"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect(),
            rows: Vec::new(),
        };
        tree.rows.push(row(
            "context",
            filename(module.uri),
            format!("L{}", module.doc.line(module.decl.name) + 1),
            None,
        ));
        let mut focus = row(
            "focus",
            module.name(),
            format!("{} up · {} down", parents.len(), children.len()),
            Some(module.location()),
        );
        module.actions(&mut focus);
        tree.rows.push(focus);
        section(&mut tree.rows, "Instantiated by", parents.len());
        if parents.is_empty() {
            let note = if self.demand.offered() {
                "Not instantiated in this workspace"
            } else {
                "Not instantiated in the indexed files"
            };
            tree.rows.push(row("info", note, "", None));
        }
        let mut stack = vec![module.decl as *const Decl];
        tree.up(parents, "p", 0, &mut stack);
        section(&mut tree.rows, "Instances", children.len());
        if children.is_empty() {
            tree.rows.push(row("info", "No child instances", "", None));
        }
        tree.down(children, "c", 0, &mut stack);
        finish(tree.rows)
    }

    /// Every loaded module, below the tree.
    pub(super) fn unit_list(&self) -> Value {
        let mut rows = Vec::new();
        let mut names = self
            .units()
            .filter(|s| s.decl.kind == "module")
            .collect::<Vec<_>>();
        if names.is_empty() {
            return finish(rows);
        }
        section(
            &mut rows,
            if self.demand.offered() {
                "Loaded modules"
            } else if names.iter().any(|s| s.doc.vhdl.is_some()) {
                "Workspace units"
            } else {
                "Workspace modules"
            },
            names.len(),
        );
        rows.last_mut().unwrap().collapsed = names.len() > 6;
        // Moving through Hierarchy on the way to Files must not exhaust the
        // worker on a large index. Only format locations that fit the view.
        let room = 3500usize.saturating_sub(rows.len() + 1);
        if names.len() > room {
            rows.push(row("info", "Search all units", "Ctrl+T", None));
            names.select_nth_unstable_by_key(room, |s| (s.name(), s.uri));
            names.truncate(room);
        }
        names.sort_unstable_by_key(|s| (s.name(), s.uri));
        for symbol in names {
            rows.push(row(
                "module",
                symbol.name(),
                filename(symbol.uri),
                Some(symbol.location()),
            ));
        }
        finish(rows)
    }
}

/// The host refuses keys over 128 bytes.
fn branch_key(key: String) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    if key.len() <= 128 {
        return key;
    }
    let mut hash = DefaultHasher::new();
    key.hash(&mut hash);
    format!("{:016x}", hash.finish())
}

type Site<'a> = (&'a str, &'a Document, &'a Instance);

impl<'a> Tree<'a> {
    fn add(&mut self, mut r: Row, key: String, depth: usize, opens: bool) -> bool {
        r.depth = depth as u8;
        let key = branch_key(key);
        let opens = opens && depth < DEPTH;
        let open = opens && self.expanded.contains(key.as_str());
        if opens {
            r.branch = Some(key);
        }
        self.rows.push(r);
        open
    }

    fn note(&mut self, text: String, depth: usize) {
        let mut r = row("info", text, "", None);
        r.depth = depth as u8;
        self.rows.push(r);
    }

    fn up(&mut self, sites: Vec<Site<'a>>, key: &str, depth: usize, stack: &mut Vec<*const Decl>) {
        let total = sites.len();
        for (index, (uri, doc, inst)) in sites.into_iter().enumerate() {
            if index >= PER_LEVEL || self.rows.len() >= ROWS {
                self.note(format!("{} more", total - index), depth);
                return;
            }
            let name = doc.text(doc.decls[inst.decl].name);
            let site = location(uri, doc, doc.decls[inst.decl].name);
            let unit = doc.unit(doc.scope_at[inst.ty]);
            let parent = unit.map(|decl| {
                let s = Symbol { uri, doc, decl };
                if s.arch_only() {
                    self.n.global(uri, s.name()).unwrap_or(s)
                } else {
                    s
                }
            });
            let mut r = row(
                "instance",
                parent.map_or_else(|| filename(uri), |p| p.name().to_owned()),
                name,
                Some(site),
            );
            let Some(parent) = parent else {
                self.add(r, String::new(), depth, false);
                continue;
            };
            r.actions
                .push(jump("Go to parent module", parent.location()));
            r.actions
                .push(copy("instance path", format!("{}.{name}", parent.name())));
            let cycle = stack.contains(&(parent.decl as *const Decl));
            let key = format!("{key}/{}:{name}", parent.name());
            if self.add(r, key.clone(), depth, !cycle) {
                stack.push(parent.decl);
                let above = self.n.instances(parent);
                if above.is_empty() {
                    self.note("Top of the design".into(), depth + 1);
                }
                self.up(above, &key, depth + 1, stack);
                stack.pop();
            }
        }
    }

    fn down(
        &mut self,
        sites: Vec<Site<'a>>,
        key: &str,
        depth: usize,
        stack: &mut Vec<*const Decl>,
    ) {
        let total = sites.len();
        for (index, (uri, doc, inst)) in sites.into_iter().enumerate() {
            if index >= PER_LEVEL || self.rows.len() >= ROWS {
                self.note(format!("{} more", total - index), depth);
                return;
            }
            let ty = doc.text(inst.ty);
            let decl = &doc.decls[inst.decl];
            let name = doc.text(decl.name);
            let candidates = self.n.nearest(uri, ty);
            let child = candidates.first().copied();
            let site = location(uri, doc, decl.name);
            let short = match name.rsplit_once('_') {
                Some((_, hash))
                    if hash.len() >= 12 && hash.bytes().all(|b| b.is_ascii_hexdigit()) =>
                {
                    format!("…{}", &hash[hash.len() - 8..])
                }
                _ => name.to_owned(),
            };
            let detail = match child {
                None => format!("{short} · not found"),
                Some(_) if candidates.len() > 1 => {
                    format!("{short} · 1 of {}", candidates.len())
                }
                Some(s) if doc.vhdl.is_some() || s.doc.vhdl.is_some() => {
                    format!("{} · {short}", s.dialect())
                }
                _ => short,
            };
            let mut r = row(
                if child.is_some() {
                    "instance"
                } else {
                    "warning"
                },
                ty,
                detail,
                Some(child.map_or_else(|| site.clone(), Symbol::location)),
            );
            r.actions.push(jump("Go to instance wiring", site));
            for other in candidates.iter().skip(1).take(4) {
                r.actions.push(jump(
                    &format!("Go to {}", filename(other.uri)),
                    other.location(),
                ));
            }
            r.actions.push(copy("instance name", name.to_owned()));
            let below = child
                .filter(|c| !stack.contains(&(c.decl as *const Decl)))
                .map(|c| (c, self.n.children(c)))
                .filter(|(_, below)| !below.is_empty());
            let key = format!("{key}/{name}");
            if self.add(r, key.clone(), depth, below.is_some())
                && let Some((child, below)) = below
            {
                stack.push(child.decl);
                self.down(below, &key, depth + 1, stack);
                stack.pop();
            }
        }
    }
}
