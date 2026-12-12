use super::*;
use vtcode_extension_api::language::{Action, Row, RowAction};

pub(super) fn jump(title: &str, location: Value) -> RowAction {
    RowAction {
        title: title.into(),
        action: Action::Location(location),
    }
}
pub(super) fn copy(title: &str, text: String) -> RowAction {
    RowAction {
        title: title.into(),
        action: Action::Copy(text),
    }
}

impl Symbol<'_> {
    /// Build this only for the inspected symbol. Sending complete instantiations
    /// with every module in a workspace outline would dwarf the outline itself.
    fn template(self, vhdl: bool) -> Option<String> {
        if self.decl.kind != "module" || self.name().starts_with('\\') {
            return None;
        }
        let scope = self.doc.scope_at[self.decl.name];
        let mut ports = Vec::new();
        let mut params = Vec::new();
        let mut seen = HashSet::new();
        let mut size = 0;
        for d in &self.doc.decls {
            if d.scope != scope {
                continue;
            }
            let group = match d.kind {
                "parameter" if self.doc.generic(d) => &mut params,
                "input" | "output" | "inout" => &mut ports,
                _ => continue,
            };
            let name = self.doc.text(d.name);
            if !seen.insert(name) {
                continue;
            }
            size += name.len() * 2 + 12;
            if size > 30_000 || name.starts_with('\\') {
                return None;
            }
            group.push(if vhdl {
                format!("    {name} => {name}")
            } else {
                format!("    .{name}({name})")
            });
        }
        let name = self.name();
        if vhdl {
            let target = if self.doc.vhdl.is_some() {
                format!("entity work.{name}")
            } else {
                name.to_owned()
            };
            let mut text = format!("u_{name} : {target}");
            for (kind, items) in [("generic", params), ("port", ports)] {
                if !items.is_empty() {
                    text.push_str(&format!("\n  {kind} map (\n{}\n  )", items.join(",\n")));
                }
            }
            text.push(';');
            return Some(text);
        }
        let overrides = if params.is_empty() {
            String::new()
        } else {
            format!(" #(\n{}\n)", params.join(",\n"))
        };
        let bindings = if ports.is_empty() {
            String::new()
        } else {
            format!("\n{}\n", ports.join(",\n"))
        };
        Some(format!("{name}{overrides} u_{name} ({bindings});"))
    }

    pub(super) fn actions(self, row: &mut Row) {
        row.actions
            .push(copy("declaration", self.doc.signature(self.decl)));
        if let Some(owner) = self.owner() {
            row.actions
                .push(copy("qualified name", format!("{owner}.{}", self.name())));
        }
        let vhdl = self.doc.vhdl.is_some();
        if let Some(template) = self.template(vhdl) {
            row.actions.push(copy("instance template", template));
            if let Some(other) = self.template(!vhdl) {
                row.actions.push(copy(
                    if vhdl {
                        "Verilog instance"
                    } else {
                        "VHDL component instance"
                    },
                    other,
                ));
            }
        }
    }
}

pub(super) fn row(
    kind: &str,
    label: impl Into<String>,
    detail: impl Into<String>,
    location: Option<Value>,
) -> Row {
    Row {
        kind: kind.into(),
        label: label.into(),
        detail: detail.into(),
        location,
        ..Row::default()
    }
}
pub(super) fn section(rows: &mut Vec<Row>, title: &str, count: usize) {
    rows.push(row("section", title, count.to_string(), None));
}

pub(super) fn finish(mut rows: Vec<Row>) -> Value {
    if rows.len() > 3500 {
        rows.truncate(3500);
        rows.push(row("", "Outline truncated", "", None));
    }
    serde_json::to_value(rows).unwrap_or_default()
}

impl Navigator {
    pub(super) fn symbols(&self, query: &str) -> Value {
        // Rank exact matches ahead of prefixes, then substrings. Avoid
        // allocating or converting locations until the result set is bounded.
        let query = query.to_ascii_lowercase();
        let mut matches = Vec::new();
        for (uri, doc) in &self.docs {
            for decl in &doc.decls {
                if doc.inherited(decl).is_some() {
                    continue;
                }
                if query.is_empty() && decl.kind != "module" {
                    continue;
                }
                let name = doc.text(decl.name);
                let Some(pos) = name
                    .as_bytes()
                    .windows(query.len().max(1))
                    .position(|window| {
                        query.is_empty() || window.eq_ignore_ascii_case(query.as_bytes())
                    })
                else {
                    continue;
                };
                let rank = if query.len() == name.len() {
                    0
                } else if pos == 0 {
                    1
                } else {
                    2
                };
                matches.push(((rank, name, uri, decl.name), decl));
            }
        }
        if matches.len() > 256 {
            matches.select_nth_unstable_by_key(256, |item| item.0);
            matches.truncate(256);
        }
        matches.sort_unstable_by_key(|item| item.0);
        Value::Array(
            matches
                .into_iter()
                .map(|((_, name, uri, _), decl)| {
                    let doc = &self.docs[uri];
                    let kind = match decl.kind {
                        "module" => 2,
                        "interface" => 11,
                        "function" | "task" => 12,
                        "macro" | "parameter" => 14,
                        "input" | "output" | "inout" => 8,
                        "instance" => 19,
                        _ => 13,
                    };
                    json!({"name":name,"kind":kind,"location":location(uri,doc,decl.name)})
                })
                .collect(),
        )
    }

    pub(super) fn inspect(
        &self,
        symbol: Symbol<'_>,
        uri: &str,
        doc: &Document,
        at: usize,
    ) -> Value {
        let line = symbol.doc.line(symbol.decl.name) + 1;
        let signature = symbol.doc.signature(symbol.decl);
        let bits = trace::fixed_width(symbol.doc, symbol.decl)
            .map_or_else(String::new, |v| format!("{v}b"));
        let mut rows = vec![
            row("section", "At cursor", format!("L{line}"), None),
            row(
                symbol.decl.kind,
                symbol.name(),
                symbol.kind_name(),
                Some(symbol.location()),
            ),
            row("code", signature, bits, Some(symbol.location())),
            row(
                "file",
                filename(symbol.uri),
                "source",
                Some(symbol.location()),
            ),
        ];
        symbol.actions(&mut rows[1]);
        if matches!(symbol.decl.kind, "module" | "interface") {
            let scope = symbol.doc.scope_at[symbol.decl.name];
            let mut buckets = [
                ("input", "Inputs", 0, None),
                ("output", "Outputs", 0, None),
                ("inout", "Bidirectional", 0, None),
            ];
            let mut total = 0;
            for d in &symbol.doc.decls {
                if d.scope == scope
                    && let Some(bucket) = buckets.iter_mut().find(|b| b.0 == d.kind)
                {
                    bucket.2 += 1;
                    bucket.3.get_or_insert(d.name);
                    total += 1;
                }
            }
            if total > 0 {
                // A port distribution is more useful than repeating "module X".
                rows.remove(2);
                for (kind, title, count, first) in buckets {
                    if let Some(i) = first {
                        let mut item = row(
                            kind,
                            title,
                            count.to_string(),
                            Some(location(symbol.uri, symbol.doc, i)),
                        );
                        item.meter = Some(((count * 100 + total / 2) / total).max(1) as u8);
                        rows.push(item);
                    }
                }
            }
        }
        if let Some(other) = self.connected(uri, doc, at) {
            rows[1]
                .actions
                .push(jump("Go to connected symbol", other.location()));
            rows.push(row(
                "connection",
                format!("{}.{}", other.owner().unwrap_or("local"), other.name()),
                "connected",
                Some(other.location()),
            ));
        }
        if let Some(uses) = doc.hits(symbol.name()) {
            let hits = uses
                .iter()
                .copied()
                .filter(|&i| {
                    i != at
                        && self
                            .resolve(uri, doc, i)
                            .is_some_and(|s| std::ptr::eq(s.decl, symbol.decl))
                })
                .take(5)
                .collect::<Vec<_>>();
            if !hits.is_empty() {
                let label = hits
                    .iter()
                    .take(4)
                    .map(|&i| (doc.line(i) + 1).to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                rows.push(row(
                    "reference",
                    format!("Lines {label}{}", if hits.len() > 4 { " …" } else { "" }),
                    "uses",
                    Some(location(uri, doc, hits[0])),
                ));
            }
        }
        finish(rows)
    }

    pub(super) fn outline(&self, uri: &str, doc: &Document) -> Value {
        let mut rows = Vec::new();
        if let Some(v) = &doc.vhdl {
            let packages = v
                .imports
                .iter()
                .filter_map(|&i| self.global(uri, doc.text(i)))
                .filter(|s| s.decl.kind == "package")
                .map(|s| row("file", s.name(), filename(s.uri), Some(s.location())))
                .collect();
            trace::group(&mut rows, "Imported packages", packages);
        }
        if !doc.includes.is_empty() {
            section(&mut rows, "Includes", doc.includes.len());
            for &i in &doc.includes {
                let file = doc.text(i);
                let target = self.include(uri, file);
                rows.push(row(
                    "file",
                    file.trim_matches('"'),
                    if target.is_some() { "↗" } else { "missing" },
                    target
                        .map(file_location)
                        .or_else(|| Some(location(uri, doc, i))),
                ));
            }
        }
        for (title, kinds) in [
            (
                if doc.vhdl.is_some() {
                    "Entities & packages"
                } else {
                    "Modules"
                },
                &["module", "interface", "package"][..],
            ),
            ("Architectures", &["architecture"][..]),
            ("Processes", &["process"][..]),
            ("Types", &["type"][..]),
            ("Enumeration values", &["enum"][..]),
            ("Instances", &["instance"][..]),
            ("Inputs", &["input"][..]),
            ("Outputs", &["output"][..]),
            ("Bidirectional", &["inout"][..]),
            (
                if doc.vhdl.is_some() {
                    "Generics & constants"
                } else {
                    "Parameters"
                },
                &["parameter", "macro"][..],
            ),
            (
                if doc.vhdl.is_some() {
                    "Subprograms"
                } else {
                    "Functions & tasks"
                },
                &["function", "task"][..],
            ),
            ("Signals", &["signal"][..]),
        ] {
            let group = doc
                .decls
                .iter()
                .filter(|decl| kinds.contains(&decl.kind) && doc.inherited(decl).is_none());
            let count = group.clone().count();
            if count == 0 {
                continue;
            }
            section(&mut rows, title, count);
            rows.last_mut().unwrap().collapsed = count > 10;
            for decl in group {
                if rows.len() > 3500 {
                    return finish(rows);
                }
                let name = doc.text(decl.name);
                let detail = if let Some(target) = decl.target {
                    doc.text(target).to_owned()
                } else if matches!(decl.kind, "signal" | "input" | "output" | "inout") {
                    if doc.vhdl.is_some() {
                        trace::fixed_width(doc, decl)
                    } else {
                        width(&doc.signature(decl))
                    }
                    .map(|bits| format!("{bits}b"))
                    .unwrap_or_else(|| {
                        if doc.vhdl.is_some() {
                            format!("L{}", doc.line(decl.name) + 1)
                        } else {
                            doc.text(decl.prefix).to_owned()
                        }
                    })
                } else {
                    format!("L{}", doc.line(decl.name) + 1)
                };
                rows.push(row(
                    decl.kind,
                    name,
                    detail,
                    Some(location(uri, doc, decl.name)),
                ));
            }
        }
        finish(rows)
    }

    pub(super) fn hierarchy(&self, uri: &str, doc: &Document) -> Value {
        let mut rows = Vec::new();
        let modules = doc
            .decls
            .iter()
            .filter(|d| d.kind == "module")
            .collect::<Vec<_>>();
        let mut parents = Vec::new();
        for (file, other) in &self.docs {
            for (&ty, &idx) in &other.types {
                if modules
                    .iter()
                    .any(|d| doc.text(d.name).eq_ignore_ascii_case(other.text(ty)))
                    && self
                        .global(file, other.text(ty))
                        .is_some_and(|s| s.uri == uri)
                {
                    let instance = &other.decls[idx];
                    parents.push(row(
                        "instance",
                        other.text(instance.name),
                        filename(file),
                        Some(location(file, other, ty)),
                    ));
                }
            }
        }
        if !parents.is_empty() {
            parents.sort_by(|a, b| a.label.cmp(&b.label));
            section(&mut rows, "Instantiated by", parents.len());
            rows.extend(parents);
        }
        for module in modules {
            let scope = doc.scope_at[module.name];
            let children = doc
                .decls
                .iter()
                .filter(|d| d.scope == scope && d.kind == "instance");
            section(&mut rows, doc.text(module.name), children.clone().count());
            rows.push(row(
                "module",
                doc.text(module.name),
                "root",
                Some(location(uri, doc, module.name)),
            ));
            for inst in children {
                let ty = doc.text(inst.target.unwrap());
                let child = self.global(uri, ty);
                let target = child.map(Symbol::location);
                let name = doc.text(inst.name);
                let detail = if let Some((_, suffix)) = name.rsplit_once('_')
                    && suffix.len() >= 12
                    && suffix.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    format!("…{}", &suffix[suffix.len() - 8..])
                } else {
                    name.to_owned()
                };
                rows.push(row(
                    if target.is_some() {
                        "instance"
                    } else {
                        "warning"
                    },
                    ty,
                    if let Some(s) = child
                        && (doc.vhdl.is_some() || s.doc.vhdl.is_some())
                    {
                        format!("{} · {detail}", s.dialect())
                    } else {
                        detail
                    },
                    target.or_else(|| Some(location(uri, doc, inst.name))),
                ));
                let item = rows.last_mut().unwrap();
                item.actions
                    .push(jump("Go to instance wiring", location(uri, doc, inst.name)));
                item.actions.push(copy("instance name", name.to_owned()));
            }
        }
        let mut names = self
            .units()
            .filter(|s| s.decl.kind == "module")
            .collect::<Vec<_>>();
        names.sort_by_key(|s| (s.name(), s.uri));
        section(
            &mut rows,
            if names.iter().any(|s| s.doc.vhdl.is_some()) {
                "Workspace units"
            } else {
                "Workspace modules"
            },
            names.len(),
        );
        rows.last_mut().unwrap().collapsed = names.len() > 12;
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
