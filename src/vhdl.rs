//! Native VHDL front end for the shared signal graph. Keep source byte spans
//! intact; ordinary names fold for lookup, never for display or navigation.
use super::*;
use syntax::{Scope, Token, identifier};

pub(super) fn handles(uri: &str) -> bool {
    uri.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "vhd" | "vhdl" | "vho" | "vht"
        )
    })
}

#[derive(Default)]
pub(super) struct Data {
    // Bindings for an entity declared in a separate source file. Each local
    // declaration is anchored at the first use in this architecture.
    pub inherited: HashMap<usize, Port>,
    pub implementations: HashMap<usize, (String, usize)>,
    pub maps: HashMap<usize, Association>,
    pub declarations: HashMap<usize, usize>, // name -> colon
    pub enumerations: HashMap<usize, usize>,
    pub assignments: HashSet<usize>,
    pub generics: HashSet<usize>,
    pub defaults: HashSet<usize>,
    pub imports: Vec<usize>,
    pub folds: Vec<(usize, usize)>,
    pub clocked_scopes: HashSet<usize>,
    pub processes: HashMap<usize, (usize, usize)>,
    pub architectures: Vec<(usize, usize)>, // architecture name, entity name
    pub map_ranges: Vec<(usize, usize, usize, bool)>,
    pub positional: HashSet<usize>,
}

pub(super) struct Association {
    pub start: usize,
    pub end: usize,
    pub generic: bool,
}

fn lex(text: &str) -> Vec<Token> {
    let b = text.as_bytes();
    let mut tokens = Vec::with_capacity(text.len() / 6);
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let c = b[i];
        i += 1;
        match c {
            b'-' if b.get(i) == Some(&b'-') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'/' if b.get(i) == Some(&b'*') => {
                while i + 1 < b.len() && &b[i..i + 2] != b"*/" {
                    i += 1;
                }
                i = (i + 2).min(b.len());
                continue;
            }
            b'"' | b'\\' => {
                while i < b.len() && b[i] != b'\n' {
                    let byte = b[i];
                    i += 1;
                    if byte == c {
                        if b.get(i) == Some(&c) {
                            i += 1;
                        } else {
                            break;
                        }
                    }
                }
            }
            b'\'' if b.get(i + 1) == Some(&b'\'') && b[i].is_ascii() => i += 2,
            b'=' if b.get(i) == Some(&b'>') => i += 1,
            c if c.is_ascii_whitespace() => continue,
            c if c.is_ascii_alphanumeric() || c == b'_' => {
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
            }
            _ if !c.is_ascii() => {
                while !text.is_char_boundary(i) {
                    i += 1;
                }
            }
            _ => {}
        }
        tokens.push(Token { start, end: i });
    }
    tokens
}

pub(super) fn keyword(s: &str) -> bool {
    matches!(
        s,
        "library"
            | "use"
            | "all"
            | "is"
            | "of"
            | "architecture"
            | "entity"
            | "port"
            | "generic"
            | "map"
            | "process"
            | "begin"
            | "end"
            | "then"
            | "elsif"
            | "if"
            | "else"
            | "case"
            | "when"
            | "others"
            | "variable"
            | "signal"
            | "component"
            | "constant"
            | "in"
            | "out"
            | "inout"
            | "buffer"
            | "type"
            | "subtype"
            | "to"
            | "downto"
            | "not"
            | "and"
            | "or"
            | "xor"
            | "nand"
            | "nor"
            | "mod"
            | "rem"
            | "function"
            | "procedure"
            | "return"
            | "package"
            | "body"
            | "record"
            | "for"
            | "while"
            | "loop"
            | "generate"
            | "open"
            | "range"
            | "report"
            | "wait"
            | "null"
    )
}

struct Parser<'a> {
    words: Vec<&'a str>,
    pairs: Vec<usize>,
    doc: Document,
    data: Data,
}

pub(super) fn parse(source: String) -> Document {
    let tokens = lex(&source);
    let lower = source.to_ascii_lowercase();
    let words = tokens
        .iter()
        .map(|t| &lower[t.start..t.end])
        .collect::<Vec<_>>();
    let mut pairs = vec![0; words.len()];
    let mut opens = Vec::new();
    for (i, &word) in words.iter().enumerate() {
        if word == "(" {
            opens.push(i);
        }
        if word == ")"
            && let Some(open) = opens.pop()
        {
            pairs[open] = i;
        }
    }
    let mut parser = Parser {
        pairs,
        words,
        doc: Document {
            lines: std::iter::once(0)
                .chain(source.match_indices('\n').map(|(i, _)| i + 1))
                .collect(),
            scope_at: vec![0; tokens.len()],
            tokens,
            source,
            scopes: vec![Scope::default()],
            vhdl: Some(Box::default()),
            ..Default::default()
        },
        data: Data::default(),
    };
    parser.index();
    parser.doc.vhdl = Some(Box::new(parser.data));
    parser.doc
}

impl<'a> Parser<'a> {
    fn t(&self, i: usize) -> &'a str {
        self.words.get(i).copied().unwrap_or("")
    }
    fn name(&self, i: usize) -> bool {
        identifier(self.t(i)) && !keyword(self.t(i))
    }
    fn close(&self, i: usize) -> usize {
        self.pairs
            .get(i)
            .copied()
            .filter(|&v| v > i)
            .unwrap_or(self.words.len())
    }
    fn until(&self, mut i: usize, limit: usize, stops: &[&str]) -> usize {
        while i < limit && !stops.contains(&self.t(i)) {
            if self.t(i) == "(" {
                i = self.close(i);
            }
            i += 1;
        }
        i.min(limit)
    }
    fn fold(&mut self, start: usize, last: usize) {
        if last < self.words.len() && start < last {
            let pair = (self.doc.line(start), self.doc.line(last));
            if pair.0 < pair.1 {
                self.data.folds.push(pair);
            }
        }
    }
    fn unit(&mut self, kind: &'static str, keyword: usize, name: usize) -> usize {
        let owner = self.doc.add(0, kind, keyword, name, name);
        self.doc.scopes.push(Scope {
            owner: Some(owner),
            ..Default::default()
        });
        self.doc.scopes.len() - 1
    }
    fn variables(
        &mut self,
        scope: usize,
        mut i: usize,
        end: usize,
        mut kind: &'static str,
        generic: bool,
    ) {
        if matches!(self.t(i), "signal" | "constant" | "variable" | "file") {
            i += 1;
        }
        let colon = self.until(i, end, &[":"]);
        if colon >= end || !self.name(i) {
            return;
        }
        if kind == "input" {
            kind = match self.t(colon + 1) {
                "out" | "buffer" => "output",
                "inout" | "linkage" => "inout",
                _ => "input",
            };
        }
        let default = (colon + 1..end).any(|j| self.t(j) == ":" && self.t(j + 1) == "=");
        while i < colon && self.name(i) {
            self.doc.add(scope, kind, i, i, end - 1);
            self.data.declarations.insert(i, colon);
            if generic {
                self.data.generics.insert(i);
            }
            if default {
                self.data.defaults.insert(i);
            }
            if self.t(i + 1) != "," {
                break;
            }
            i += 2;
        }
    }
    fn interface(&mut self, scope: usize, i: usize) -> usize {
        let generic = self.t(i) == "generic";
        let close = self.close(i + 1);
        let mut j = i + 2;
        while j < close {
            let end = self.until(j, close, &[";"]);
            self.variables(
                scope,
                j,
                end,
                if generic { "parameter" } else { "input" },
                generic,
            );
            j = end + 1;
        }
        self.fold(i, close);
        (close + 1).min(self.words.len())
    }
    fn instance(&mut self, scope: usize, label: usize) -> Option<usize> {
        let mut ty = label + 2;
        let explicit = matches!(self.t(ty), "entity" | "component");
        if explicit {
            ty += 1;
        }
        if self.t(ty + 1) == "." {
            ty += 2;
        }
        if !self.name(ty) {
            return None;
        }
        let mut p = ty + 1;
        if explicit && self.t(p) == "(" {
            p = self.close(p) + 1;
        }
        if !(matches!(self.t(p), "port" | "generic") && self.t(p + 1) == "map"
            || explicit && self.t(p) == ";")
        {
            return None;
        }
        let idx = self.doc.add(scope, "instance", label, label, ty);
        self.doc.decls[idx].target = Some(ty);
        self.doc.types.insert(ty, idx);
        let slot = self.doc.instances.len();
        self.doc.instances.push(syntax::Instance {
            ty,
            decl: idx,
            open: 0,
            end: 0,
        });
        while matches!(self.t(p), "generic" | "port")
            && self.t(p + 1) == "map"
            && self.t(p + 2) == "("
        {
            let generic = self.t(p) == "generic";
            let close = self.close(p + 2);
            self.data.map_ranges.push((p + 2, close, ty, generic));
            let mut j = p + 3;
            while j < close {
                let end = self.until(j, close, &[","]);
                if j + 1 < end && self.name(j) && self.t(j + 1) == "=>" {
                    self.doc.connections.insert(j, ty);
                    self.data.maps.insert(
                        j,
                        Association {
                            start: j + 2,
                            end,
                            generic,
                        },
                    );
                } else if j < end {
                    self.data.positional.insert(ty);
                }
                j = end + 1;
            }
            p = (close + 1).min(self.words.len());
        }
        self.doc.instance_ends.insert(ty, p);
        self.doc.instances[slot].end = p;
        self.fold(label, p);
        Some(p)
    }

    fn index(&mut self) {
        let size = self.words.len();
        let mut scope = 0;
        let mut i = 0;
        let mut unit_start = 0;
        let mut routines = Vec::new();
        let mut process = None;
        let mut event = None;
        let mut folds = Vec::<(usize, &str)>::new();
        while i < size {
            let start = i;
            let prev = if i == 0 { "" } else { self.t(i - 1) };
            let word = self.t(i);
            let mut leave = false;
            match word {
                "entity" if self.name(i + 1) && self.t(i + 2) == "is" => {
                    scope = self.unit("module", i, i + 1);
                    unit_start = i;
                    i += 3;
                }
                "architecture" if self.name(i + 1) && self.t(i + 2) == "of" && self.name(i + 3) => {
                    let entity = self.t(i + 3);
                    scope = self
                        .doc
                        .local(0, entity)
                        .map(|d| self.doc.scope_at[self.doc.decls[d].name])
                        .unwrap_or_else(|| self.unit("module", i + 3, i + 3));
                    self.doc.add(scope, "architecture", i, i + 1, i + 3);
                    self.data.architectures.push((i + 1, i + 3));
                    unit_start = i;
                    i += 4;
                }
                "package" if self.name(i + 1) && self.t(i + 2) == "is" => {
                    scope = self.unit("package", i, i + 1);
                    unit_start = i;
                    i += 3;
                }
                "use" if self.t(i + 2) == "." && self.name(i + 3) => {
                    self.data.imports.push(i + 3);
                    i = self.until(i + 4, size, &[";"]);
                }
                "component" if self.name(i + 1) => {
                    // A component declares an interface, not a local set of
                    // signals. Bind the instance to the real design unit.
                    i += 2;
                    while i < size && !(self.t(i) == "end" && self.t(i + 1) == "component") {
                        i += 1;
                    }
                    self.fold(start, i);
                    i = self.until(i, size, &[";"]);
                }
                "port" | "generic" if self.t(i + 1) == "(" => i = self.interface(scope, i),
                "signal" | "constant" | "variable" => {
                    let end = self.until(i + 1, size, &[";"]);
                    self.variables(
                        scope,
                        i,
                        end,
                        if word == "constant" {
                            "parameter"
                        } else {
                            "signal"
                        },
                        false,
                    );
                    i = end;
                }
                "type" | "subtype" | "function" | "procedure" if self.name(i + 1) => {
                    let kind = match word {
                        "function" => "function",
                        "procedure" => "task",
                        _ => "type",
                    };
                    let head = self.doc.add(scope, kind, i, i + 1, i + 1);
                    if kind == "type" {
                        if word == "type" && self.t(i + 2) == "is" && self.t(i + 3) == "(" {
                            let end = self.close(i + 3);
                            let mut value = i + 4;
                            while value < end {
                                if self.name(value) {
                                    let index = self.doc.add(scope, "enum", value, value, value);
                                    self.data
                                        .enumerations
                                        .insert(self.doc.decls[index].name, i + 1);
                                }
                                if self.t(value + 1) != "," {
                                    break;
                                }
                                value += 2;
                            }
                            self.fold(i, end);
                            i = end + 1;
                        } else {
                            i += 2;
                        }
                    } else {
                        // A bare "end;" may close a nested function, not the architecture.
                        let stop = self.until(i + 2, size, &["is", ";"]);
                        if self.t(stop) == "is" && self.t(stop + 1) != "new" {
                            routines.push(i);
                            self.doc.scopes.push(Scope {
                                parent: scope,
                                owner: Some(head),
                                ..Default::default()
                            });
                            scope = self.doc.scopes.len() - 1;
                            if self.t(i + 2) == "(" {
                                let close = self.close(i + 2);
                                let mut j = i + 3;
                                while j < close {
                                    let end = self.until(j, close, &[";"]);
                                    self.variables(scope, j, end, "argument", false);
                                    j = end + 1;
                                }
                            }
                        }
                        i = stop + 1;
                    }
                }
                "process" => {
                    process = Some(i);
                    event = None;
                    if i >= 2 && prev == ":" && self.name(i - 2) {
                        self.doc.add(scope, "process", i - 2, i - 2, i);
                    }
                    self.doc.scopes.push(Scope {
                        parent: scope,
                        owner: self.doc.scopes[scope].owner,
                        ..Default::default()
                    });
                    scope = self.doc.scopes.len() - 1;
                    i += 1;
                }
                "rising_edge" | "falling_edge"
                    if process.is_some()
                        && self.t(i + 1) == "("
                        && self.name(i + 2)
                        && self.t(i + 3) == ")" =>
                {
                    event.get_or_insert(i);
                    i += 4;
                }
                "if" | "case" | "generate" | "loop" => {
                    if word != "if" || prev != "end" {
                        folds.push((i, word));
                    }
                    i += 1;
                }
                "end" => {
                    let what = self.t(i + 1);
                    if let Some(&routine) = routines.last()
                        && (matches!(what, "function" | "procedure" | ";")
                            || self.t(routine + 1) == what)
                    {
                        self.fold(routine, i);
                        scope = self.doc.scopes[scope].parent;
                        routines.pop();
                    } else if what == "process" {
                        if let Some(p) = process.take() {
                            scope = self.doc.scopes[scope].parent;
                            self.fold(p, i);
                            if let Some(edge) = event.take() {
                                self.data.processes.insert(edge, (p, i));
                                self.data.clocked_scopes.insert(self.doc.scope_at[edge]);
                                self.doc.edge_starts.push(edge);
                            }
                        }
                    } else if matches!(what, "if" | "loop" | "generate" | "case") {
                        if let Some(pos) = folds.iter().rposition(|(_, k)| *k == what) {
                            let (from, _) = folds.remove(pos);
                            self.fold(from, i);
                        }
                    } else if matches!(what, "entity" | "package" | "architecture" | ";")
                        || self.name(i + 1)
                    {
                        self.fold(unit_start, i);
                        leave = true;
                    }
                    i = self.until(i + 1, size, &[";"]);
                }
                _ if self.name(i) && self.t(i + 1) == ":" && self.t(i + 2) != "=" => {
                    i = self.instance(scope, i).unwrap_or(i + 1);
                }
                _ => {
                    if self.name(i)
                        && (i == 0
                            || matches!(
                                prev,
                                ";" | "begin" | "then" | "else" | "=>" | "loop" | "generate" | ":"
                            ))
                    {
                        let j = if self.t(i + 1) == "(" {
                            self.close(i + 1) + 1
                        } else {
                            i + 1
                        };
                        if matches!(self.t(j), "<" | ":") && self.t(j + 1) == "=" {
                            self.data.assignments.insert(i);
                        }
                    }
                    i += 1;
                }
            }
            i = i.max(start + 1).min(size);
            self.doc.scope_at[start..i].fill(scope);
            if leave {
                routines.clear();
                scope = 0;
                folds.clear();
            }
        }
        for (i, &name) in self.words.iter().enumerate() {
            if identifier(name) && !keyword(name) {
                let key = self.doc.key(self.doc.text(i)).into_owned();
                self.doc.uses.entry(key).or_default().push(i);
            }
        }
        self.data
            .folds
            .sort_unstable_by_key(|&(a, b)| (a, std::cmp::Reverse(b)));
        self.data.folds.dedup_by_key(|r| r.0);
    }
}

impl Document {
    pub(super) fn key<'a>(&self, name: &'a str) -> std::borrow::Cow<'a, str> {
        if self.vhdl.is_some()
            && !name.starts_with('\\')
            && name.bytes().any(|b| b.is_ascii_uppercase())
        {
            name.to_ascii_lowercase().into()
        } else {
            name.into()
        }
    }
    pub(super) fn hits(&self, name: &str) -> Option<&Vec<usize>> {
        self.uses.get(self.key(name).as_ref())
    }
    // A Verilog instance can refer to a case-insensitive VHDL formal. Only
    // consider extra spellings on the boundary, never within Verilog nets.
    pub(super) fn candidates<'a>(&'a self, s: Symbol<'a>) -> impl Iterator<Item = usize> + 'a {
        let extra = (self.vhdl.is_none() && s.doc.vhdl.is_some()).then_some(self);
        self.hits(s.name()).into_iter().flatten().copied().chain(
            extra
                .into_iter()
                .flat_map(|d| d.connections.keys().chain(d.types.keys()))
                .copied()
                .filter(move |&i| {
                    self.text(i) != s.name() && self.text(i).eq_ignore_ascii_case(s.name())
                }),
        )
    }
    pub(super) fn lookup(&self, scope: usize, name: &str, vhdl_caller: bool) -> Option<usize> {
        let symbols = &self.scopes[scope].symbols;
        if let Some(&idx) = symbols.get(self.key(name).as_ref()) {
            return Some(idx);
        }
        if !vhdl_caller || self.vhdl.is_some() || name.starts_with('\\') {
            return None;
        }
        let mut matches = symbols.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name));
        let (_, idx) = matches.next()?;
        matches.next().is_none().then_some(*idx)
    }
    pub(super) fn association(&self, port: usize) -> Option<(usize, usize)> {
        if let Some(data) = &self.vhdl {
            let m = data.maps.get(&port)?;
            return Some((m.start, m.end));
        }
        self.connections.get(&port)?;
        if self.text(port + 1) != "(" {
            return Some((port, port + 1));
        }
        let end = self.after(port + 1).saturating_sub(1);
        (self.text(end) == ")").then_some((port + 2, end))
    }
    pub(super) fn is_param(&self, ty: usize, port: usize) -> bool {
        if let Some(v) = &self.vhdl {
            return v.maps.get(&port).is_some_and(|m| m.generic);
        }
        port < self.decls[self.types[&ty]].name
    }
    pub(super) fn binding_text(&self, port: &str, expr: &str) -> String {
        if self.vhdl.is_some() {
            format!("{port} => {}", if expr.is_empty() { "open" } else { expr })
        } else {
            format!(".{port}({expr})")
        }
    }
}
impl Symbol<'_> {
    pub(super) fn arch_only(self) -> bool {
        self.doc.vhdl.is_some() && self.decl.kind == "module" && self.decl.prefix == self.decl.name
    }
    pub(super) fn kind_name(self) -> &'static str {
        if let Some(v) = &self.doc.vhdl {
            return match self.decl.kind {
                "module" => "entity",
                "parameter" if v.generics.contains(&self.decl.name) => "generic",
                "parameter" => "constant",
                "task" => "procedure",
                other => other,
            };
        }
        self.decl.kind
    }
}

// Keep the graph's fast per-document indices even when an architecture and
// its interface are separate files. Only materialize ports used in the body.
// The declaration and its source coordinates always belong to the entity.
pub(super) struct Port {
    pub location: Value,
    pub signature: String,
    pub span: Option<bits::Span>,
    uri: String,
    decl: usize,
}

impl Document {
    pub(super) fn inherited(&self, d: &Decl) -> Option<&Port> {
        self.vhdl.as_ref()?.inherited.get(&d.name)
    }
}
impl Navigator {
    pub(super) fn interface<'a>(&'a self, port: &Port) -> Option<Symbol<'a>> {
        let (uri, doc) = self.docs.get_key_value(&port.uri)?;
        Some(Symbol {
            uri,
            doc,
            decl: doc.decls.get(port.decl)?,
        })
    }
    pub(super) fn implementation<'a>(&'a self, s: Symbol<'a>) -> Symbol<'a> {
        if let Some((uri, idx)) = s
            .doc
            .vhdl
            .as_ref()
            .and_then(|v| v.implementations.get(&s.decl.name))
            && let Some((uri, doc)) = self.docs.get_key_value(uri)
            && let Some(decl) = doc.decls.get(*idx)
        {
            return Symbol { uri, doc, decl };
        }
        s
    }
    pub(super) fn link_architectures(&mut self) {
        let before = self.inherited_ports();
        let mut bodies = Vec::new();
        for (uri, d) in &mut self.docs {
            let Some(v) = &mut d.vhdl else { continue };
            v.implementations.clear();
            if !v.inherited.is_empty() {
                let count = d.decls.len() - v.inherited.len();
                d.decls.truncate(count);
                for scope in &mut d.scopes {
                    scope.symbols.retain(|_, i| *i < count);
                }
                v.inherited.clear();
                d.flow.take();
                d.clocks.take();
                d.wiring.take();
            }
            for &(_, token) in &v.architectures {
                let scope = d.scope_at[token];
                if d.scopes[scope]
                    .owner
                    .is_some_and(|idx| d.decls[idx].prefix == token)
                {
                    bodies.push((uri.clone(), scope, token));
                }
            }
        }
        let mut links = Vec::new();
        for (uri, scope, token) in bodies {
            let d = &self.docs[&uri];
            let Some(entity) = self.global(&uri, d.text(token)) else {
                continue;
            };
            if entity.arch_only() || entity.doc.vhdl.is_none() || entity.decl.kind != "module" {
                continue;
            }
            let unit = entity.doc.scope_at[entity.decl.name];
            for &idx in entity.doc.scopes[unit].symbols.values() {
                let decl = &entity.doc.decls[idx];
                let name = entity.doc.text(decl.name);
                if !matches!(decl.kind, "input" | "output" | "inout" | "parameter")
                    || d.local(scope, name).is_some()
                {
                    continue;
                }
                let Some(&use_at) = d.hits(name).into_iter().flatten().find(|&&i| {
                    let mut current = d.scope_at[i];
                    while current != 0 && current != scope {
                        current = d.scopes[current].parent;
                    }
                    current == scope
                        && !d.connections.contains_key(&i)
                        && d.local(d.scope_at[i], name).is_none()
                }) else {
                    continue;
                };
                let port = Port {
                    location: location(entity.uri, entity.doc, decl.name),
                    signature: entity.doc.signature(decl),
                    span: entity.doc.packed(decl),
                    uri: entity.uri.into(),
                    decl: idx,
                };
                links.push((uri.clone(), scope, use_at, decl.name, decl.kind, port));
            }
        }
        // The same sources always give the same declaration numbers.
        links.sort_by(|a, b| (&a.0, a.1, a.2, a.3).cmp(&(&b.0, b.1, b.2, b.3)));
        // Multiple architectures require elaboration to select an implementation.
        // Bind uses to declarations in each body, leave ambiguous graph edges out.
        let mut seen = HashSet::new();
        for (uri, scope, at, name, kind, port) in links {
            let body = self.docs.get_mut(&uri).unwrap();
            let index = body.add(scope, kind, at, at, at);
            body.flow.take();
            body.clocks.take();
            body.wiring.take();
            let owner = port.uri.clone();
            body.vhdl.as_mut().unwrap().inherited.insert(at, port);
            let impls = &mut self
                .docs
                .get_mut(&owner)
                .unwrap()
                .vhdl
                .as_mut()
                .unwrap()
                .implementations;
            if seen.insert((owner, name)) {
                impls.insert(name, (uri, index));
            } else {
                impls.remove(&name);
            }
        }
        // Graph steps name declarations by number.
        let after = self.inherited_ports();
        if before
            .iter()
            .any(|(uri, ports)| after.get(uri) != Some(ports))
        {
            self.revision += 1;
        }
    }

    fn inherited_ports(&self) -> HashMap<String, Vec<usize>> {
        self.docs
            .iter()
            .filter_map(|(uri, d)| {
                let ports = &d.vhdl.as_ref()?.inherited;
                let mut ports: Vec<_> = ports.keys().copied().collect();
                ports.sort_unstable();
                (!ports.is_empty()).then(|| (uri.clone(), ports))
            })
            .collect()
    }
}
