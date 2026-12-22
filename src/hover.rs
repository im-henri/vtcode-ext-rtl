//! Keep hover work local to the selected declaration and its instance.
//! The editor draws up to ten themed rows. Plain LSP clients get the same
//! facts in declaration-first order.
use super::*;
use trace::fixed_width;

fn bits(w: u64) -> String {
    if w == 1 {
        "1 bit".into()
    } else {
        format!("{w} bits")
    }
}

fn compact(text: &str) -> String {
    let clean = text.chars().take(180).collect::<String>();
    clean.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn role(kind: &str) -> String {
    let mut name = kind.to_string();
    if let Some(first) = name.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    name
}

struct Card {
    rows: Vec<Value>,
    text: String,
}
impl Card {
    fn add(&mut self, kind: &str, label: impl AsRef<str>, detail: impl AsRef<str>) {
        let (label, detail) = (label.as_ref(), detail.as_ref());
        self.text.push('\n');
        self.text.push_str(label);
        if !detail.is_empty() {
            self.text.push_str(" · ");
            self.text.push_str(detail);
        }
        self.rows
            .push(json!({"kind":kind,"label":label,"detail":detail}));
    }
    /// A row that a click follows.
    fn link(
        &mut self,
        kind: &str,
        label: impl AsRef<str>,
        detail: impl AsRef<str>,
        location: Value,
    ) {
        self.add(kind, label, detail);
        self.rows.last_mut().unwrap()["location"] = location;
    }
    fn finish(self) -> Value {
        json!({"contents":{"kind":"plaintext","value":self.text},"vtcodeRows":self.rows})
    }
}

impl Symbol<'_> {
    // Recognize one common width idiom, and only use a positive decimal
    // value explicitly supplied by this instance. Never infer width from
    // the connected net itself: doing so would hide width disagreements.
    pub(super) fn port_width(self, parent: &Document, ty: usize) -> Option<u64> {
        if let Some(w) = fixed_width(self.doc, self.decl) {
            return Some(w);
        }
        let d = self.doc;
        let decl = self.decl;
        if !matches!(decl.kind, "input" | "output" | "inout") {
            return None;
        }
        let (begin, end) = if let Some(v) = &d.vhdl {
            (*v.declarations.get(&decl.name)? + 1, decl.end + 1)
        } else {
            (decl.prefix, decl.first_name)
        };
        let open = (begin..end.min(begin + 12)).find(|&j| d.select_open(j))?;
        let sep = d.text(open + 4);
        if open + 7 != end
            || d.text(open + 2) != "-"
            || d.text(open + 3) != "1"
            || !(sep == ":" || sep.eq_ignore_ascii_case("downto"))
            || d.text(open + 5) != "0"
            || !matches!(d.text(open + 6), "]" | ")")
        {
            return None;
        }
        let param = d.text(open + 1);
        let idx = d.local(decl.scope, param)?;
        if !d.generic(&d.decls[idx]) {
            return None;
        }
        let inst = &parent.decls[parent.types[&ty]];
        let stop = if parent.vhdl.is_some() {
            parent.instance_ends[&ty]
        } else {
            inst.name
        };
        for j in ty..stop.min(ty + 512) {
            if parent.connections.get(&j) == Some(&ty)
                && parent.is_param(ty, j)
                && d.lookup(decl.scope, parent.text(j), parent.vhdl.is_some()) == Some(idx)
            {
                let value = parent.binding(j);
                if value.len() > 20 {
                    return None;
                }
                return value
                    .replace('_', "")
                    .parse::<u64>()
                    .ok()
                    .filter(|w| *w > 0);
            }
        }
        None
    }

    pub(super) fn header(self, width: Option<u64>) -> String {
        let kind = match self.kind_name() {
            "inout" => "In/out".into(),
            "enum" => "Enum member".into(),
            other => role(other),
        };
        match width {
            Some(w) => format!("{kind} · {}", bits(w)),
            None => kind,
        }
    }

    fn note(self) -> Option<String> {
        let d = self.doc;
        let marker = if d.vhdl.is_some() { "--" } else { "//" };
        let line = d.line(self.decl.name);
        let tail = &d.source[d.tokens[self.decl.end].end
            ..d.lines
                .get(line + 1)
                .copied()
                .unwrap_or(d.source.len())
                .max(d.tokens[self.decl.end].end)];
        let trailing = tail
            .trim_start()
            .trim_start_matches([',', ';'])
            .trim_start()
            .strip_prefix(marker);
        let above = || {
            let start = d.tokens[self.decl.prefix].start;
            d.source[..start]
                .lines()
                .rev()
                .take(3)
                .find(|s| !s.trim().is_empty())?
                .trim()
                .strip_prefix(marker)
        };
        let note = compact(trailing.or_else(above)?);
        note.chars().any(|c| c.is_alphabetic()).then_some(note)
    }

    fn qualified(self) -> String {
        if let Some(owner) = self.owner() {
            format!("{owner}.{}", self.name())
        } else {
            self.name().to_owned()
        }
    }
}

impl Navigator {
    pub(super) fn symbol_hover(&self, uri: &str, doc: &Document, i: usize, s: Symbol<'_>) -> Value {
        let formal = doc.connections.contains_key(&i);
        let binding = doc.binding_port(i);
        let ty = binding.map(|p| doc.connections[&p]);
        let width = if let Some(t) = ty
            && formal
        {
            s.port_width(doc, t)
        } else {
            fixed_width(s.doc, s.decl)
        };
        let header = s.header(width);
        let signature = s.doc.signature(s.decl);
        let mut card = Card {
            rows: vec![
                json!({"kind":s.decl.kind,"label":s.name(),"detail":header}),
                json!({"kind":"code","label":signature,"location":s.location()}),
            ],
            text: format!("{signature}\n{header}"),
        };
        if let Some(owner) = s.owner() {
            let unit = s.doc.scopes[s.decl.scope].owner.unwrap();
            let at = location(s.uri, s.doc, s.doc.decls[unit].name);
            card.link("module", owner, s.dialect(), at);
        }
        if let (Some(p), Some(t)) = (binding, ty) {
            let inst = doc.instance_at(t, i);
            let site = location(uri, doc, inst.name);
            card.link("instance", doc.text(inst.name), "Instance", site);
            let port = if formal {
                Some(s)
            } else {
                self.member(uri, doc.text(t), doc.text(p))
            };
            if let Some(port) = port {
                let peer = if formal {
                    self.connected(uri, doc, i)
                } else {
                    Some(port)
                };
                let actual = doc.binding(p);
                let bound = doc.binding_width(p);
                let expected = if formal {
                    width
                } else {
                    port.port_width(doc, t)
                };
                let (kind, relation) = match (port.decl.kind, formal) {
                    ("input", true) | ("output", false) => ("upstream", "From"),
                    ("output", true) | ("input", false) => ("downstream", "To"),
                    ("parameter", _) => ("parameter", "Override"),
                    _ => ("connection", "Linked"),
                };
                if actual.is_empty() {
                    let optional = port.decl.kind == "output"
                        || port
                            .doc
                            .vhdl
                            .as_ref()
                            .is_some_and(|v| v.defaults.contains(&port.decl.name));
                    card.add(
                        if optional { "info" } else { "warning" },
                        "Open connection",
                        "Unconnected",
                    );
                } else if let Some(other) = peer {
                    let mut name = other.qualified();
                    if formal
                        && let Some((start, _)) = doc.association(p)
                        && let Some((span, _)) = doc.select(start)
                    {
                        name.push_str(&span.label_for(doc));
                    }
                    let mut detail = format!("{relation} {}", other.kind_name());
                    if let Some(w) = if formal { bound } else { expected } {
                        detail.push_str(&format!(" · {w}b"));
                    }
                    card.link(kind, name, detail, other.location());
                } else {
                    let detail = if kind == "parameter" {
                        "Override".to_owned()
                    } else if let Some(w) = bound {
                        format!("Literal · {w}b")
                    } else {
                        "Expression".to_owned()
                    };
                    card.add(kind, compact(actual), detail);
                }
                if let (Some(a), Some(b)) = (expected, bound)
                    && a != b
                {
                    card.add(
                        "warning",
                        "Width mismatch",
                        format!("Port {a}b · bound {b}b"),
                    );
                }
            }
        } else if s.decl.kind == "module" {
            if let Some(target) = doc.types.get(&i).map(|&idx| &doc.decls[idx]).or_else(|| {
                doc.local(doc.scope_at[i], doc.text(i))
                    .map(|idx| &doc.decls[idx])
                    .filter(|d| d.kind == "instance")
            }) {
                card.add("instance", doc.text(target.name), "Instance");
            }
            let scope = s.doc.scope_at[s.decl.name];
            let mut io = [0; 3];
            for &idx in s.doc.scopes[scope].symbols.values() {
                match s.doc.decls[idx].kind {
                    "input" => io[0] += 1,
                    "output" => io[1] += 1,
                    "inout" => io[2] += 1,
                    _ => {}
                }
            }
            let [inputs, outputs, bidir] = io;
            card.add(
                "connection",
                "Ports",
                format!("{inputs} in · {outputs} out · {bidir} io"),
            );
        }
        let implementation = self.implementation(s);
        // Where a value comes from or a module is used is worth a search only
        // when the declaration itself is pointed at.
        if s.uri == uri && s.decl.name == i {
            self.origins(s, &mut card);
        } else {
            self.demand.quietly(|| self.origins(s, &mut card));
        }
        self.demand
            .quietly(|| self.usage(implementation, &mut card));
        if let Some(note) = s.note() {
            card.add("reference", note, "");
        }
        let file = filename(s.uri);
        let line = s.doc.line(s.decl.name) + 1;
        card.link(
            "file",
            format!("{file}:{line}"),
            if s.owner().is_none() {
                s.dialect()
            } else {
                "Declaration"
            },
            s.location(),
        );
        let mut hover = card.finish();
        implementation.clock_hover(&mut hover);
        hover
    }

    /// The assignments of a net, the parents of an input, the instances of a
    /// module: one click away.
    fn origins(&self, s: Symbol<'_>, card: &mut Card) {
        const SHOWN: usize = 2;
        let (found, what) = match s.decl.kind {
            "module" | "interface" => (self.onward(s), "instances"),
            "signal" | "input" | "output" | "inout" => {
                // Global clocks and resets have too many uses to sort here.
                let inner = self.implementation(s);
                if inner.doc.hits(s.name()).is_some_and(|h| h.len() > 512) {
                    return;
                }
                (self.drivers(s), "drivers")
            }
            _ => return,
        };
        for target in found.iter().take(SHOWN) {
            let mut r = target.row();
            let kind = match (target.kind, s.decl.kind) {
                ("instance", _) => "instance",
                ("input", _) => "upstream",
                _ => "write",
            };
            if kind == "upstream" {
                r.label = compact(&r.label);
            }
            card.link(kind, r.label, r.detail, target.location());
        }
        if found.len() > SHOWN {
            card.add(
                "more",
                format!("{} more {what}", found.len() - SHOWN),
                "Ctrl+F12",
            );
        }
    }

    fn usage(&self, s: Symbol<'_>, card: &mut Card) {
        if !matches!(s.decl.kind, "input" | "output" | "inout" | "signal") {
            return;
        }
        let d = s.doc;
        let Some(hits) = d.hits(s.name()) else {
            return;
        };
        // Avoid unbounded work on shared clocks and machine-generated buses.
        // Count only this declaration, ignoring same-spelled child formals.
        if hits.len() > 512 {
            return;
        }
        let mut reads = 0;
        let mut writes = 0;
        let mut loads = 0;
        let mut drivers = 0;
        let mut other = 0;
        for &i in hits {
            if (i == s.decl.name && d.inherited(s.decl).is_none() && !d.assignment(i))
                || !d
                    .local(d.scope_at[i], s.name())
                    .is_some_and(|idx| std::ptr::eq(&d.decls[idx], s.decl))
            {
                continue;
            }
            if d.connections.contains_key(&i) && d.implicit_net(i).is_none() {
                continue;
            }
            if let Some(port) = d.binding_port(i) {
                match self
                    .member(s.uri, d.text(d.connections[&port]), d.text(port))
                    .map(|p| p.decl.kind)
                {
                    Some("input") => loads += 1,
                    Some("output") => drivers += 1,
                    _ => other += 1,
                }
            } else if i > 0 && d.text(i - 1) == "." {
                continue;
            } else if d.assignment(i) {
                writes += 1;
            } else {
                reads += 1;
            }
        }
        let count = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
        let mut uses = Vec::new();
        if writes > 0 {
            uses.push(count(writes, "write"));
        }
        if reads > 0 {
            uses.push(count(reads, "read"));
        }
        if other > 0 {
            uses.push(count(other, "binding"));
        }
        if loads + drivers > 0 {
            let mut labels = Vec::new();
            if loads > 0 {
                labels.push(format!("Feeds {}", count(loads, "input")));
            }
            if drivers > 0 {
                labels.push(format!("Driven by {}", count(drivers, "output")));
            }
            card.add(
                if drivers == 0 {
                    "downstream"
                } else if loads == 0 {
                    "upstream"
                } else {
                    "connection"
                },
                labels.join(" · "),
                uses.join(" · "),
            );
        } else if !uses.is_empty() {
            card.add("reference", "Local uses", uses.join(" · "));
        }
    }
}
