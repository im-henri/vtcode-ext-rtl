use super::*;

// Standard LSP token types. VTCode resolves these using the active theme's
// semantic selectors and TextMate scopes. Leave lexical tokens to the grammar.
pub(super) const TYPES: &[&str] = &[
    "type",
    "namespace",
    "interface",
    "function",
    "macro",
    "variable",
    "parameter",
    "property",
    "class",
    "enumMember",
];

impl Document {
    pub(super) fn semantic_tokens(&self) -> Value {
        let mut data = Vec::with_capacity(self.tokens.len().min(45_000) * 5);
        let (mut last_line, mut last_byte) = (0, 0);
        let mut line = 0;
        for (i, t) in self.tokens.iter().enumerate() {
            let name = self.text(i);
            if !syntax::identifier(name) || self.hits(name).is_none() {
                continue;
            }
            let (ty, flags) = if self.connections.contains_key(&i) {
                (7, 0)
            } else if self.types.contains_key(&i) {
                (0, 0)
            } else if let Some(idx) = self.local(self.scope_at[i], name) {
                let d = &self.decls[idx];
                let kind = match d.kind {
                    "module" | "type" => 0,
                    "package" => 1,
                    "interface" => 2,
                    "function" | "task" => 3,
                    "macro" => 4,
                    "enum" => 9,
                    "input" => 6,
                    "output" | "inout" => 7,
                    "instance" | "architecture" | "process" => 8,
                    _ => 5,
                };
                (
                    kind,
                    usize::from(d.name == i && self.inherited(d).is_none())
                        | (usize::from(matches!(d.kind, "parameter" | "enum")) << 1),
                )
            } else if i > 0 && self.text(i - 1) == "`" {
                (4, 0)
            } else {
                continue;
            };
            while self
                .lines
                .get(line + 1)
                .is_some_and(|&offset| offset <= t.start)
            {
                line += 1;
            }
            let delta = line - last_line;
            if delta != 0 {
                last_byte = self.lines[line];
            }
            // UTF-16 offsets are measured from the preceding token on the same
            // line. Never rescan a long generated expression from its start.
            let col = self.source[last_byte..t.start].encode_utf16().count();
            data.extend([delta, col, name.encode_utf16().count(), ty, flags].map(Value::from));
            last_line = line;
            last_byte = t.start;
            // Keep the result and temporary serde allocations bounded.
            if data.len() >= 45_000 * 5 {
                break;
            }
        }
        let mut result = json!({});
        result["data"] = Value::Array(data);
        result
    }

    pub(super) fn folds(&self) -> Value {
        if let Some(v) = &self.vhdl {
            return Value::Array(
                v.folds
                    .iter()
                    .take(4096)
                    .map(|&(a, b)| json!({"startLine":a,"endLine":b}))
                    .collect(),
            );
        }
        let mut stack = Vec::new();
        let mut ranges = Vec::new();
        for i in 0..self.tokens.len() {
            let token = self.text(i);
            let close = match token {
                "module" | "macromodule" => "endmodule",
                "interface" => "endinterface",
                "function" => "endfunction",
                "task" => "endtask",
                "package" => "endpackage",
                "case" | "casez" | "casex" => "endcase",
                "generate" => "endgenerate",
                "begin" => "end",
                _ => {
                    if let Some(&(end, start)) = stack.last()
                        && end == token
                    {
                        stack.pop();
                        let stop = self.line(i);
                        if stop > start {
                            ranges.push((start, stop));
                            if ranges.len() >= 4096 {
                                break;
                            }
                        }
                    }
                    continue;
                }
            };
            stack.push((close, self.line(i)));
        }
        ranges.sort_unstable_by_key(|&(a, b)| (a, std::cmp::Reverse(b)));
        ranges.dedup_by_key(|p| p.0);
        Value::Array(
            ranges
                .into_iter()
                .map(|(a, b)| json!({"startLine":a,"endLine":b}))
                .collect(),
        )
    }
}

impl Navigator {
    pub(super) fn complete(&self, uri: &str, doc: &Document, line: usize, col: usize) -> Value {
        let Some(byte) = doc.byte_at(line, col) else {
            return Value::Null;
        };
        let prefix = doc.source[..byte]
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '$'))
            .next()
            .unwrap_or("");
        let start = byte - prefix.len();
        let before = doc.tokens.partition_point(|t| t.start < start);
        let macro_ref = doc.source[..start].ends_with('`');
        let mut choices = Vec::new();
        let mut seen = HashSet::new();
        let mut offer = |source: &Document, d: &Decl, rank: u8| {
            if (d.kind == "macro") != macro_ref {
                return;
            }
            let name = source.text(d.name);
            if name
                .as_bytes()
                .get(..prefix.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(prefix.as_bytes()))
                && seen.insert(name.to_owned())
            {
                let kind = match d.kind {
                    "input" | "output" | "inout" => 5,
                    "module" | "package" => 9,
                    "parameter" | "macro" => 21,
                    "task" | "function" => 3,
                    "instance" => 7,
                    "enum" => 20,
                    _ => 6,
                };
                choices.push((rank, name.to_owned(), kind, source.signature(d)));
            }
        };
        let mut associate = false;
        if let Some(v) = &doc.vhdl
            && before >= 1
            && matches!(doc.text(before - 1), "(" | ",")
            && let Some(&(_, _, ty, generic)) = v
                .map_ranges
                .iter()
                .find(|&&(open, close, _, _)| open < before && before <= close)
            && let Some(target) = self.global(uri, doc.text(ty))
        {
            associate = doc.text(before + 1) != "=>";
            let bound: HashSet<_> = doc
                .connections
                .iter()
                .filter(|&(&i, &owner)| owner == ty && i != before)
                .map(|(&i, _)| doc.key(doc.text(i)))
                .collect();
            for &idx in target.doc.scopes[target.doc.scope_at[target.decl.name]]
                .symbols
                .values()
            {
                let d = &target.doc.decls[idx];
                if (if generic {
                    target.doc.generic(d)
                } else {
                    matches!(d.kind, "input" | "output" | "inout")
                }) && !bound.contains(&doc.key(target.doc.text(d.name)))
                {
                    offer(target.doc, d, 0);
                }
            }
        } else if doc.vhdl.is_some() && before >= 2 && doc.text(before - 1) == "." {
            let library = doc.text(before - 2);
            if library.eq_ignore_ascii_case("work") {
                for s in self
                    .units()
                    .filter(|s| matches!(s.decl.kind, "module" | "package"))
                {
                    offer(s.doc, s.decl, 0);
                }
            } else if let Some(pkg) = self.global(uri, library) {
                for &idx in pkg.doc.scopes[pkg.doc.scope_at[pkg.decl.name]]
                    .symbols
                    .values()
                {
                    offer(pkg.doc, &pkg.doc.decls[idx], 0);
                }
            }
        } else if before >= 1 && doc.text(before - 1) == "." {
            let dot = before - 1;
            // Distinguish an instance member from a named port or #(...) parameter.
            let member = dot
                .checked_sub(1)
                .and_then(|i| doc.local(doc.scope_at[i], doc.text(i)))
                .and_then(|idx| doc.decls[idx].target);
            // Fields of a structure and signals of an interface.
            if member.is_none()
                && let Some(base) = dot
                    .checked_sub(1)
                    .filter(|&i| syntax::identifier(doc.text(i)) || doc.text(i) == "]")
                && let Some(base) = doc.before_member(dot + 1).or(Some(base))
                && let Some((_, owner, scope)) =
                    self.resolve(uri, doc, base).and_then(|s| self.members(s))
            {
                for &idx in owner.scopes[scope].symbols.values() {
                    offer(owner, &owner.decls[idx], 0);
                }
                return finish_choices(choices, false);
            }
            let Some(ty) = member
                .or_else(|| {
                    doc.instance_ends
                        .iter()
                        .find_map(|(&ty, &end)| (ty < dot && dot < end).then_some(ty))
                })
                .or_else(|| {
                    // While typing a parameter override there may be no instance name yet.
                    (2..dot)
                        .rev()
                        .take_while(|&i| doc.text(i) != ";")
                        .find(|&i| doc.text(i) == "(" && doc.text(i - 1) == "#")
                        .map(|i| i - 2)
                })
            else {
                return Value::Null;
            };
            let Some(target) = self.global(uri, doc.text(ty)) else {
                return Value::Null;
            };
            let params = doc
                .types
                .get(&ty)
                .is_none_or(|&idx| dot < doc.decls[idx].name);
            let bound: HashSet<_> = doc
                .connections
                .iter()
                .filter(|&(&i, &owner)| owner == ty && i != before)
                .map(|(&i, _)| target.doc.key(doc.text(i)))
                .collect();
            let scope = target.doc.scope_at[target.decl.name];
            for &idx in target.doc.scopes[scope].symbols.values() {
                let d = &target.doc.decls[idx];
                if member.is_some()
                    || (!bound.contains(&target.doc.key(target.doc.text(d.name)))
                        && if params {
                            target.doc.generic(d)
                        } else {
                            matches!(d.kind, "input" | "output" | "inout")
                        })
                {
                    offer(target.doc, d, 0);
                }
            }
        } else {
            let mut scope = doc
                .scope_at
                .get(before.saturating_sub(1))
                .copied()
                .unwrap_or(0);
            loop {
                for &idx in doc.scopes[scope].symbols.values() {
                    offer(doc, &doc.decls[idx], 0);
                }
                if scope == 0 {
                    break;
                }
                scope = doc.scopes[scope].parent;
            }
            if !prefix.is_empty() || macro_ref {
                for s in self.units() {
                    let name = s.name();
                    if name
                        .as_bytes()
                        .get(..prefix.len())
                        .is_some_and(|s| s.eq_ignore_ascii_case(prefix.as_bytes()))
                    {
                        offer(s.doc, s.decl, 1);
                    }
                }
            }
        }
        finish_choices(choices, associate)
    }
}

fn finish_choices(mut choices: Vec<(u8, String, i32, String)>, associate: bool) -> Value {
    choices.sort_unstable();
    let incomplete = choices.len() > 128;
    let items: Vec<_> = choices
        .into_iter()
        .take(128)
        .map(|(_, name, kind, detail)| {
            let mut item = json!({"label":name,"kind":kind,"detail":detail});
            if associate {
                item["insertText"] = json!(format!("{name} => "));
            }
            item
        })
        .collect();
    json!({"isIncomplete":incomplete,"items":items})
}

// VTCode paints the hints for one line after its source. Compact adjacent
// ports with the same annotation, keeping their names in source order.
const MAX_PORTS_PER_LINE: usize = 32;
#[derive(Default)]
struct LineHints<'a> {
    groups: Vec<(String, Vec<&'a str>)>,
    first: usize,
    count: usize,
}
impl<'a> LineHints<'a> {
    fn push(&mut self, token: usize, name: &'a str, label: String) {
        if self.groups.is_empty() {
            self.first = token;
        }
        if let Some((last, names)) = self.groups.last_mut()
            && *last == label
        {
            names.push(name);
        } else {
            self.groups.push((label, vec![name]));
        }
    }

    fn flush(&mut self, hints: &mut Vec<Value>, doc: &Document) {
        if !self.groups.is_empty() {
            let mut label = String::new();
            for (group, names) in self.groups.drain(..) {
                if !label.is_empty() {
                    label.push_str("  │  ");
                }
                label.push_str(&group);
                if self.count > 1 {
                    label.push_str("  ");
                    label.push_str(&names.join(", "));
                }
            }
            if self.count > MAX_PORTS_PER_LINE {
                label.push_str(&format!("  … +{}", self.count - MAX_PORTS_PER_LINE));
            }
            hints.push(json!({"position":doc.position(doc.tokens[self.first].end),"label":label,"kind":2,"paddingLeft":true}));
        }
        self.count = 0;
    }
}
impl Navigator {
    pub(super) fn port_hints(&self, uri: &str, doc: &Document, range: &Value) -> Value {
        if doc.connections.is_empty() {
            return json!([]);
        }
        let offset = |key: &str| {
            let line = range[key]["line"].as_u64().unwrap_or_default() as usize;
            let col = range[key]["character"].as_u64().unwrap_or_default() as usize;
            doc.byte_at(line, col).unwrap_or(doc.source.len())
        };
        let start = offset("start");
        let end = offset("end");
        let first = doc.tokens.partition_point(|t| t.start < start);
        let mut hints = Vec::new();
        let mut batch = LineHints::default();
        let mut line = None;
        for i in first..doc.tokens.len() {
            if doc.tokens[i].start >= end {
                break;
            }
            let Some(&ty) = doc.connections.get(&i) else {
                continue;
            };
            if doc.is_param(ty, i) {
                continue;
            }
            let next = doc.line(i);
            if line != Some(next) {
                batch.flush(&mut hints, doc);
                if hints.len() >= 256 {
                    break;
                }
                line = Some(next);
            }
            batch.count += 1;
            // Keep individual responses bounded on machine-generated netlists.
            if batch.count > MAX_PORTS_PER_LINE {
                continue;
            }
            let Some(port) = self.member(uri, doc.text(ty), doc.text(i)) else {
                continue;
            };
            let direction = match port.decl.kind {
                "input" => "→ in",
                "output" => "← out",
                "inout" => "↔ io",
                _ => continue,
            };
            let width = port.port_width(doc, ty);
            let label = if doc.binding(i).is_empty() {
                format!("{direction} · open")
            } else if let Some(w) = width {
                if let Some(bound) = doc.binding_width(i).filter(|&b| b != w) {
                    format!("{direction} · {w}b vs {bound}b")
                } else {
                    format!("{direction} · {w}b")
                }
            } else {
                direction.to_owned()
            };
            batch.push(i, doc.text(i), label);
        }
        batch.flush(&mut hints, doc);
        Value::Array(hints)
    }
}

impl Document {
    pub(super) fn generic(&self, d: &Decl) -> bool {
        d.kind == "parameter"
            && self.vhdl.as_ref().map_or_else(
                || self.text(d.prefix) == "parameter",
                |v| v.generics.contains(&d.name),
            )
    }
}
impl Navigator {
    pub(super) fn units(&self) -> impl Iterator<Item = Symbol<'_>> {
        self.docs
            .iter()
            .flat_map(|(uri, doc)| {
                doc.scopes[0].symbols.values().map(move |&i| Symbol {
                    uri,
                    doc,
                    decl: &doc.decls[i],
                })
            })
            .filter(|s| !s.arch_only())
    }
}
