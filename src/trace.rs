use super::*;
use views::{finish, row, section};
use vtcode_extension_api::language::Row;

// Limit the number of source previews constructed for a very high fanout net.
// Full references are available through the normal editor command.
const PREVIEWS: usize = 96;

impl Document {
    pub(super) fn snippet(&self, i: usize) -> String {
        let line = self.line(i);
        let start = self.lines[line];
        let end = self
            .lines
            .get(line + 1)
            .copied()
            .unwrap_or(self.source.len());
        let token = self.tokens[i].start;
        let left = self.source[start..token]
            .rsplit(';')
            .next()
            .unwrap_or_default()
            .trim_start();
        let right = self.source[token..end]
            .split_inclusive(';')
            .next()
            .unwrap_or_default();
        // Center the preview on the occurrence for long generated equations.
        let prefix = if left.len() > 36 { "… " } else { left };
        format!("{prefix}{}", right.chars().take(100).collect::<String>())
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(super) fn assignment(&self, i: usize) -> bool {
        if let Some(v) = &self.vhdl {
            return v.assignments.contains(&i);
        }
        let mut next = i + 1;
        while self.text(next) == "[" {
            next = self.after(next);
        }
        match self.text(next) {
            "=" => self.text(next + 1) != "=",
            "+" | "-" | "&" | "|" | "^" => self.text(next + 1) == "=",
            // A nonblocking assignment starts a statement. In a condition or
            // on the right of an assignment this is a comparison instead.
            "<" if self.text(next + 1) == "=" => {
                i == 0
                    || matches!(
                        self.text(i - 1),
                        ";" | "begin" | "else" | ")" | "always_comb" | "initial" | ":"
                    )
            }
            _ => false,
        }
    }

    pub(super) fn binding(&self, port: usize) -> &str {
        let Some((i, end)) = self.association(port) else {
            return "";
        };
        if i >= end || (self.vhdl.is_some() && self.text(i).eq_ignore_ascii_case("open")) {
            return "";
        }
        self.source[self.tokens[i].start..self.tokens[end - 1].end].trim()
    }

    // In a SystemVerilog .name binding the token names both the child
    // port and the same-named signal in the parent.
    pub(super) fn implicit_net(&self, i: usize) -> Option<&Decl> {
        if self.vhdl.is_some() || !matches!(self.text(i + 1), "," | ")") {
            return None;
        }
        let ty = self.connections.get(&i)?;
        if i < self.decls[self.types[ty]].name {
            return None;
        }
        self.simple_net(i)
    }

    // A direct binding can be followed from either endpoint. A net inside
    // a larger expression cannot be equated to the entire port.
    pub(super) fn direct_actual(&self, port: usize) -> Option<usize> {
        let (start, end) = self.association(port)?;
        (start + 1 == end || self.select(start).is_some_and(|(_, next)| next == end))
            .then_some(start)
    }

    pub(super) fn binding_port(&self, i: usize) -> Option<usize> {
        if self.connections.contains_key(&i) {
            return Some(i);
        }
        let port = i.checked_sub(2)?;
        (self.direct_actual(port) == Some(i)).then_some(port)
    }

    pub(super) fn simple_net(&self, port: usize) -> Option<&Decl> {
        let (i, end) = self.association(port)?;
        if end != i + 1 {
            return None;
        }
        self.local(self.scope_at[i], self.text(i))
            .map(|d| &self.decls[d])
    }
}

pub(super) fn group(rows: &mut Vec<Row>, title: &str, items: Vec<Row>) {
    if !items.is_empty() {
        section(rows, title, items.len());
        rows.extend(items);
    }
}

impl Navigator {
    fn port_map(&self, uri: &str, doc: &Document, ty: usize) -> Value {
        let inst = &doc.decls[doc.types[&ty]];
        let module = self.global(uri, doc.text(ty));
        let mut rows = vec![
            row(
                "instance",
                doc.text(inst.name),
                format!("L{}", doc.line(ty) + 1),
                Some(location(uri, doc, inst.name)),
            ),
            row(
                "module",
                doc.text(ty),
                if module.is_some() {
                    "definition"
                } else {
                    "unresolved"
                },
                module.map(Symbol::location),
            ),
        ];
        if let Some(s) = module {
            s.actions(&mut rows[1]);
        }
        let mut entries = Vec::new();
        let mut params = Vec::new();
        for port in ty..doc.instance_ends[&ty] {
            if doc.connections.get(&port) != Some(&ty) {
                continue;
            }
            let end = self.member(uri, doc.text(ty), doc.text(port));
            let kind = end.map_or("warning", |e| e.decl.kind);
            let name = doc.text(port);
            let expr = doc.binding(port);
            let target = location(uri, doc, port);
            let expr = if expr.is_empty() {
                "(open)".into()
            } else {
                expr.chars()
                    .take(120)
                    .collect::<String>()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let dest = if doc.is_param(ty, port) {
                &mut params
            } else {
                &mut entries
            };
            let width = end
                .and_then(|e| e.port_width(doc, ty))
                .map(|w| format!("{w}b"))
                .unwrap_or_default();
            let detail = if width.is_empty() {
                expr
            } else {
                format!("{width} · {expr}")
            };
            let mut item = row(kind, name, detail, Some(target));
            if let Some(s) = end {
                item.actions
                    .push(views::jump("Go to port declaration", s.location()));
                if doc.binding(port).len() <= 1024 {
                    item.actions.push(views::copy(
                        "binding",
                        doc.binding_text(name, doc.binding(port)),
                    ));
                }
            }
            if let Some(signal) = doc.simple_net(port) {
                item.actions.push(views::jump(
                    "Go to local signal",
                    location(uri, doc, signal.name),
                ));
            }
            dest.push(item);
            if entries.len() + params.len() >= 3400 {
                break;
            }
        }
        for (title, items) in [
            (
                if doc.vhdl.is_some() {
                    "Generics"
                } else {
                    "Overrides"
                },
                params,
            ),
            ("Named ports", entries),
        ] {
            if !items.is_empty() {
                section(&mut rows, title, items.len());
                rows.extend(items);
            }
        }
        if rows.len() == 2 {
            rows.push(row("info", "No named connections", "", None));
        }
        finish(rows)
    }

    pub(super) fn parents(&self, symbol: Symbol<'_>, parent: Option<(&str, usize)>) -> Vec<Row> {
        let mut result = Vec::new();
        let symbol = self.implementation(symbol);
        let Some(owner) = symbol.owner() else {
            return result;
        };
        for (uri, doc) in &self.docs {
            if parent.is_some_and(|(file, _)| file != uri) {
                continue;
            }
            for i in doc.candidates(symbol) {
                let Some(&ty) = doc.connections.get(&i) else {
                    continue;
                };
                if parent.is_some_and(|(_, instance)| instance != ty)
                    || !doc.text(ty).eq_ignore_ascii_case(owner)
                    || !self
                        .member(uri, doc.text(ty), doc.text(i))
                        .is_some_and(|s| std::ptr::eq(self.implementation(s).decl, symbol.decl))
                {
                    continue;
                }
                let inst = &doc.decls[doc.types[&ty]];
                let expr = doc.binding(i).chars().take(96).collect::<String>();
                let expr = expr.split_whitespace().collect::<Vec<_>>().join(" ");
                let label = if expr.is_empty() { "(open)" } else { &expr };
                let mut binding = row(
                    "connection",
                    format!("{} · {label}", doc.text(inst.name)),
                    filename(uri),
                    Some(location(
                        uri,
                        doc,
                        if matches!(doc.text(i + 1), "(" | "=>") && !expr.is_empty() {
                            i + 2
                        } else {
                            i
                        },
                    )),
                );
                if let Some(net) = doc.implicit_net(i) {
                    binding.location = Some(location(uri, doc, net.name));
                    binding
                        .actions
                        .push(views::jump("Go to instance wiring", location(uri, doc, i)));
                } else if let Some(net) = doc.simple_net(i) {
                    binding.actions.push(views::jump(
                        "Go to parent signal",
                        location(uri, doc, net.name),
                    ));
                }
                result.push(binding);
                if result.len() == PREVIEWS {
                    break;
                }
            }
            if result.len() == PREVIEWS {
                break;
            }
        }
        result.sort_by(|a, b| (&a.detail, &a.label).cmp(&(&b.detail, &b.label)));
        result
    }

    pub(super) fn trace(&self, uri: &str, doc: &Document, at: Option<usize>) -> Value {
        if let Some(i) = at {
            let ty = if doc.types.contains_key(&i) {
                Some(i)
            } else {
                doc.local(doc.scope_at[i], doc.text(i))
                    .and_then(|idx| doc.decls[idx].target)
            };
            if let Some(ty) = ty {
                return self.port_map(uri, doc, ty);
            }
        }
        let Some(s) = at.and_then(|i| self.resolve(uri, doc, i)) else {
            return finish(vec![
                row("info", "Place the cursor on a signal", "", None),
                row("reference", "Or select an instance for its ports", "", None),
            ]);
        };
        self.trace_symbol(s, doc, at, None)
    }

    // Outline and Uses must agree, including implicit ports, shadowed names
    // and repeated reads in the same expression. Build no excerpts for counts.
    fn local_uses<'a>(
        &'a self,
        s: Symbol<'a>,
    ) -> impl Iterator<Item = (usize, &'static str, Option<Symbol<'a>>)> {
        let source = s.doc;
        let mut last_read = None;
        source
            .hits(s.name())
            .into_iter()
            .flatten()
            .filter_map(move |&i| {
                if i == s.decl.name && source.inherited(s.decl).is_none() && !source.assignment(i) {
                    return None;
                }
                let resolved = self.resolve(s.uri, source, i);
                let peer = if source
                    .implicit_net(i)
                    .is_some_and(|net| std::ptr::eq(net, s.decl))
                {
                    resolved
                } else if resolved
                    .is_some_and(|r| std::ptr::eq(self.implementation(r).decl, s.decl))
                {
                    self.connected(s.uri, source, i)
                } else {
                    return None;
                };
                let kind = match peer.map(|p| p.decl.kind) {
                    Some("output") => "write",
                    Some("input") => "read",
                    Some(_) => "connection",
                    None if source.assignment(i) => "write",
                    None => "read",
                };
                if kind == "read" {
                    let line = source.line(i);
                    if peer.is_none() && last_read == Some(line) {
                        return None;
                    }
                    last_read = Some(line);
                }
                Some((i, kind, peer))
            })
    }

    pub(super) fn use_summary(&self, symbol: Symbol<'_>) -> String {
        let s = self.implementation(symbol);
        // Keep moving the cursor cheap even for global clocks and resets.
        if s.doc.hits(s.name()).is_some_and(|hits| hits.len() > 128) {
            return "Find reads and writes".into();
        }
        let mut counts = [0usize; 3];
        for (_, kind, _) in self.local_uses(s) {
            counts[match kind {
                "write" => 0,
                "read" => 1,
                _ => 2,
            }] += 1;
        }
        let items: Vec<_> = counts
            .into_iter()
            .zip(["write", "read", "binding"])
            .filter(|(n, _)| *n > 0)
            .map(|(n, kind)| format!("{n} {kind}{}", if n == 1 { "" } else { "s" }))
            .collect();
        if items.is_empty() {
            "No local uses".into()
        } else {
            items.join(" · ")
        }
    }

    pub(super) fn trace_symbol(
        &self,
        s: Symbol<'_>,
        doc: &Document,
        at: Option<usize>,
        parent: Option<(&str, usize)>,
    ) -> Value {
        let mut rows = s.summary(doc, at);
        let mut writes = Vec::new();
        let mut reads = Vec::new();
        let mut links = Vec::new();
        let mut clipped = false;
        if matches!(s.decl.kind, "input" | "output" | "inout" | "parameter") {
            group(&mut rows, "Parent connections", self.parents(s, parent));
        }
        let s = self.implementation(s);
        let source = s.doc;
        for (i, kind, peer) in self.local_uses(s) {
            let target = match kind {
                "write" => &mut writes,
                "read" => &mut reads,
                _ => &mut links,
            };
            // Cap each group independently so a driver after many reads is
            // still visible. Construct locations and previews only on demand.
            if target.len() >= PREVIEWS {
                clipped = true;
                continue;
            }
            let line = source.line(i);
            let label = peer.map_or_else(
                || source.snippet(i),
                |p| format!("{}.{}", p.owner().unwrap_or("local"), p.name()),
            );
            target.push(row(
                kind,
                label,
                format!("L{}", line + 1),
                Some(location(s.uri, source, i)),
            ));
        }
        group(&mut rows, "Drivers & writes", writes);
        group(&mut rows, "Readers", reads);
        group(&mut rows, "Other connections", links);
        // The write sites are already above. Reveal their enclosing guards on demand.
        let guards = rows.len();
        s.clock_rows(&mut rows);
        if let Some(heading) = rows.get_mut(guards) {
            heading.label = "Clock & conditions".into();
            heading.collapsed = true;
        }
        if clipped {
            rows.push(row("info", "More references", "Shift+F12", None));
        }
        if rows.len() == 2 {
            rows.push(row("info", "No local uses found", "", None));
        }
        finish(rows)
    }
}

// Only infer widths for simple packed nets. A parameterized or user-defined
// type needs elaboration. Literal selects are handled by binding_width.
pub(super) fn fixed_width(doc: &Document, d: &Decl) -> Option<u64> {
    doc.packed(d).map(|range| range.len())
}

impl Navigator {
    pub(super) fn checks(&self, uri: &str, doc: &Document) -> Value {
        let issue = |kind: &str, i: usize, label: String| {
            row(
                kind,
                label,
                format!("L{}", doc.line(i) + 1),
                Some(location(uri, doc, i)),
            )
        };
        let mut missing = Vec::new();
        let mut open = Vec::new();
        let mut widths = Vec::new();
        let mut duplicates = Vec::new();
        for &i in &doc.includes {
            if self.include(uri, doc.text(i)).is_none() {
                missing.push(issue("error", i, format!("Include {}", doc.text(i))));
            }
        }
        let mut ports = 0;
        let mut coverage = Vec::new();
        let mut omitted = Vec::new();
        let mut inputs = HashMap::new();
        for inst in doc.decls.iter().filter(|d| d.kind == "instance") {
            let ty = inst.target.unwrap();
            let name = doc.text(ty);
            let Some(module) = self.global(uri, name) else {
                missing.push(issue("warning", ty, format!("Module {name}")));
                continue;
            };
            let scope = module.doc.scope_at[module.decl.name];
            let mut used = HashSet::new();
            let fold = if doc.vhdl.is_some() { doc } else { module.doc };
            let mut connected = 0;
            let mut named = 0;
            for i in ty..doc.instance_ends[&ty] {
                if doc.connections.get(&i) != Some(&ty) {
                    continue;
                }
                let port = doc.text(i);
                let param = doc.is_param(ty, i);
                if !param {
                    ports += 1;
                    named += 1;
                }
                if !used.insert((param, fold.key(port))) {
                    duplicates.push(issue("error", i, format!("{name}.{port}")));
                    continue;
                }
                let decl = module
                    .doc
                    .lookup(scope, port, doc.vhdl.is_some())
                    .map(|idx| &module.doc.decls[idx]);
                let Some(d) = decl.filter(|d| {
                    if param {
                        module.doc.generic(d)
                    } else {
                        matches!(d.kind, "input" | "output" | "inout")
                    }
                }) else {
                    missing.push(issue("warning", i, format!("{name}.{port}")));
                    continue;
                };
                if param {
                    continue;
                }
                if doc.binding(i).is_empty() {
                    open.push(issue(
                        if d.kind == "output" {
                            "info"
                        } else {
                            "warning"
                        },
                        i,
                        format!("{name}.{port}"),
                    ));
                } else {
                    connected += 1;
                    if let (Some(a), Some(b)) = (
                        Symbol { decl: d, ..module }.port_width(doc, ty),
                        doc.binding_width(i),
                    ) && a != b
                    {
                        let mut r = issue("warning", i, format!("{a}b vs {b}b · {port}"));
                        r.actions.push(views::jump(
                            "Go to port",
                            location(module.uri, module.doc, d.name),
                        ));
                        widths.push(r);
                    }
                }
            }
            // Only report omissions for completed, explicitly named maps.
            // A wildcard or conditional can supply ports outside this list.
            let end = doc.instance_ends[&ty];
            if named > 0
                && !doc
                    .vhdl
                    .as_ref()
                    .is_some_and(|v| v.positional.contains(&ty))
                && doc.text(end - 1) == ")"
                && doc.text(end) == ";"
                && !(inst.name..end)
                    .any(|i| doc.text(i) == "`" || (doc.text(i) == "." && doc.text(i + 1) == "*"))
            {
                let required = inputs.entry((module.uri, scope)).or_insert_with(|| {
                    module
                        .doc
                        .decls
                        .iter()
                        .filter(|d| {
                            d.scope == scope
                                && d.kind == "input"
                                && module.doc.text(d.name + 1) != "="
                                && !module
                                    .doc
                                    .vhdl
                                    .as_ref()
                                    .is_some_and(|v| v.defaults.contains(&d.name))
                        })
                        .collect::<Vec<_>>()
                });
                for d in required.iter() {
                    let port = module.doc.text(d.name);
                    if !used.contains(&(false, fold.key(port))) && omitted.len() < 512 {
                        let mut r = issue(
                            "warning",
                            inst.name,
                            format!("{}.{port}", doc.text(inst.name)),
                        );
                        r.actions.push(views::jump(
                            "Go to missing input",
                            location(module.uri, module.doc, d.name),
                        ));
                        r.actions
                            .push(views::copy("port binding", doc.binding_text(port, port)));
                        omitted.push(r);
                    }
                }
            }
            if named > 0 && coverage.len() < 3000 {
                let mut summary = row(
                    if connected == named {
                        "instance"
                    } else {
                        "warning"
                    },
                    doc.text(inst.name),
                    format!("{connected}/{named}"),
                    Some(location(uri, doc, ty)),
                );
                summary.meter = Some((connected * 100 / named) as u8);
                coverage.push(summary);
            }
        }
        let invalid = doc.select_warnings(uri);
        let count = invalid.len()
            + missing.len()
            + open.len()
            + widths.len()
            + duplicates.len()
            + omitted.len();
        let mut rows = vec![
            row("context", "Port issues", count.to_string(), None),
            row("file", filename(uri), "", None),
            row("instance", "Instances", doc.types.len().to_string(), None),
            row("connection", "Named ports checked", ports.to_string(), None),
        ];
        if count == 0 {
            rows.push(if ports == 0 && doc.includes.is_empty() {
                row("info", "No named ports to check", "", None)
            } else {
                row("success", "No issues found", "", None)
            });
        }
        group(&mut rows, "Invalid bit selects", invalid);
        group(&mut rows, "Unresolved", missing);
        group(&mut rows, "Duplicate bindings", duplicates);
        group(&mut rows, "Width differences", widths);
        group(&mut rows, "Omitted inputs", omitted);
        group(&mut rows, "Open connections", open);
        let start = rows.len();
        group(&mut rows, "Port coverage", coverage);
        let large = rows.len() > start + 6;
        if let Some(heading) = rows.get_mut(start) {
            heading.collapsed = count > 0 || large;
        }
        finish(rows)
    }
}
