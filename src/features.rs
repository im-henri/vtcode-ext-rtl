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
];

impl Document {
    pub(super) fn semantic_tokens(&self) -> Value {
        let mut data = Vec::with_capacity(self.tokens.len().min(45_000) * 5);
        let (mut last_line, mut last_byte) = (0, 0);
        let mut line = 0;
        for (i, t) in self.tokens.iter().enumerate() {
            let name = self.text(i);
            if !syntax::identifier(name) || !self.uses.contains_key(name) {
                continue;
            }
            let (ty, flags) = if self.connections.contains_key(&i) {
                (7, 0)
            } else if self.types.contains_key(&i) {
                (0, 0)
            } else if let Some(idx) = self.local(self.scope_at[i], name) {
                let d = &self.decls[idx];
                let kind = match d.kind {
                    "module" => 0,
                    "package" => 1,
                    "interface" => 2,
                    "function" | "task" => 3,
                    "macro" => 4,
                    "input" => 6,
                    "output" | "inout" => 7,
                    "instance" => 8,
                    _ => 5,
                };
                (
                    kind,
                    usize::from(d.name == i) | (usize::from(d.kind == "parameter") << 1),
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
                    _ => 6,
                };
                choices.push((rank, name.to_owned(), kind, source.signature(d)));
            }
        };
        if before >= 1 && doc.text(before - 1) == "." {
            let dot = before - 1;
            // Distinguish an instance member from a named port or #(...) parameter.
            let member = dot
                .checked_sub(1)
                .and_then(|i| doc.local(doc.scope_at[i], doc.text(i)))
                .and_then(|idx| doc.decls[idx].target);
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
                .map(|(&i, _)| doc.text(i))
                .collect();
            let scope = target.doc.scope_at[target.decl.name];
            for &idx in target.doc.scopes[scope].symbols.values() {
                let d = &target.doc.decls[idx];
                if member.is_some()
                    || (!bound.contains(target.doc.text(d.name))
                        && if params {
                            d.kind == "parameter" && target.doc.text(d.prefix) == "parameter"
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
                for name in self.globals.keys() {
                    if name
                        .as_bytes()
                        .get(..prefix.len())
                        .is_some_and(|s| s.eq_ignore_ascii_case(prefix.as_bytes()))
                        && let Some(s) = self.global(uri, name)
                    {
                        offer(s.doc, s.decl, 1);
                    }
                }
            }
        }
        choices.sort_unstable();
        let incomplete = choices.len() > 128;
        let items: Vec<_> = choices
            .into_iter()
            .take(128)
            .map(|(_, name, kind, detail)| {
                json!({
                    "label":name,"kind":kind,"detail":detail
                })
            })
            .collect();
        json!({"isIncomplete":incomplete,"items":items})
    }
}

// VTCode renders inlay hints at the end of each line. Only annotate one
// unambiguous binding per line, and only inside the requested viewport.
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
        let mut previous = None;
        for i in first..doc.tokens.len() {
            let token = doc.tokens[i];
            if token.start >= end || hints.len() >= 256 {
                break;
            }
            let Some(&ty) = doc.connections.get(&i) else {
                continue;
            };
            let line = doc.line(i);
            if let Some((prev, n)) = previous
                && prev == line
            {
                hints.truncate(n);
                continue;
            }
            previous = Some((line, hints.len()));
            let Some(port) = self.member(uri, doc.text(ty), doc.text(i)) else {
                continue;
            };
            let direction = match port.decl.kind {
                "input" => "→ in",
                "output" => "← out",
                "inout" => "↔ io",
                _ => continue,
            };
            let width = trace::fixed_width(port.doc, port.decl);
            let label = if doc.text(i + 1) == "(" && doc.text(i + 2) == ")" {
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
            hints.push(json!({"position":doc.position(token.end),"label":label,"kind":2,"paddingLeft":true}));
        }
        Value::Array(hints)
    }
}
