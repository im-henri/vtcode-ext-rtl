//! From a name to every place that matters for it: where it is declared,
//! assigned, driven, connected and instantiated.
use super::*;
use syntax::Instance;
use views::row;
use vtcode_extension_api::language::{Look, Row};

/// Longer lists are cut. The full set is under references.
const TARGETS: usize = 512;

/// A signal connected by its place in the port list.
pub(super) struct Actual {
    pub instance: usize,
    pub position: usize,
    pub end: usize,
}

#[derive(Default)]
pub(super) struct Actuals {
    pub positional: HashMap<usize, Actual>,
    /// Instances with `.*` and the token of its star.
    pub wildcards: Vec<(usize, usize)>,
}

/// One place to go to.
#[derive(Clone, Copy)]
pub(super) struct Target<'a> {
    pub uri: &'a str,
    pub doc: &'a Document,
    pub at: usize,
    pub kind: &'static str,
}

impl Document {
    pub(super) fn actuals(&self) -> &Actuals {
        self.actuals.get_or_init(|| {
            let mut result = Actuals::default();
            for (index, inst) in self.instances.iter().enumerate() {
                if inst.open == 0 {
                    continue;
                }
                let last = inst.end.saturating_sub(1);
                let mut positions = Vec::new();
                let mut named = false;
                let mut i = inst.open + 1;
                let mut start = i;
                while i < last {
                    match self.text(i) {
                        "," => {
                            positions.push((start, i));
                            start = i + 1;
                        }
                        "." if i == start => {
                            named = true;
                            if self.text(i + 1) == "*" {
                                result.wildcards.push((index, i + 1));
                            }
                        }
                        _ => {}
                    }
                    i = self.after(i).max(i + 1);
                }
                positions.push((start, last));
                if named {
                    continue;
                }
                for (position, (start, end)) in positions.into_iter().enumerate() {
                    if syntax::identifier(self.text(start)) && self.chain_end(start) == end {
                        result.positional.insert(
                            start,
                            Actual {
                                instance: index,
                                position,
                                end,
                            },
                        );
                    }
                }
            }
            result
        })
    }

    /// The named port whose expression holds the net at `i`, unless the net
    /// only selects a part of another: `.q({hi, regs[i]})`.
    pub(super) fn port_around(&self, i: usize) -> Option<usize> {
        let mut j = i;
        for _ in 0..64 {
            j = j.checked_sub(1)?;
            match self.text(j) {
                "{" | "," => {}
                "(" => {
                    let port = j.checked_sub(1)?;
                    return self.connections.contains_key(&port).then_some(port);
                }
                "}" | "]" => {
                    let mut depth = 0usize;
                    loop {
                        match self.text(j) {
                            "}" | "]" | ")" => depth += 1,
                            "{" | "[" | "(" => depth -= 1,
                            ";" => return None,
                            _ => {}
                        }
                        if depth == 0 {
                            break;
                        }
                        j = j.checked_sub(1)?;
                    }
                }
                "." => {}
                s if syntax::identifier(s) => {}
                _ => return None,
            }
        }
        None
    }

    /// The instance around `token` when several share one type.
    pub(super) fn instance_at(&self, ty: usize, token: usize) -> &Decl {
        let index = if self.instance_ends.get(&ty).is_some_and(|&end| token < end) {
            self.types[&ty]
        } else {
            self.instances
                .iter()
                .find(|i| i.ty == ty && i.open <= token && token < i.end)
                .map_or(self.types[&ty], |i| i.decl)
        };
        &self.decls[index]
    }

    /// The tokens that can hold this instance's connections.
    pub(super) fn connections_of(&self, inst: &Instance) -> std::ops::Range<usize> {
        if self.types.get(&inst.ty) == Some(&inst.decl) {
            inst.ty..self.instance_ends[&inst.ty]
        } else {
            inst.open..inst.end
        }
    }

    /// The module or interface around a scope.
    pub(super) fn unit(&self, mut scope: usize) -> Option<&Decl> {
        loop {
            if let Some(owner) = self.scopes[scope].owner {
                let d = &self.decls[owner];
                if matches!(d.kind, "module" | "interface" | "package") {
                    return Some(d);
                }
            }
            if scope == 0 {
                return None;
            }
            scope = self.scopes[scope].parent;
        }
    }
}

impl<'a> Target<'a> {
    fn new(s: Symbol<'a>, kind: &'static str) -> Self {
        Self {
            uri: s.uri,
            doc: s.doc,
            at: s.decl.name,
            kind,
        }
    }

    pub fn location(&self) -> Value {
        location(self.uri, self.doc, self.at)
    }

    pub fn row(&self) -> Row {
        let mut r = row(
            self.kind,
            self.doc.snippet(self.at),
            format!("{}:{}", filename(self.uri), self.doc.line(self.at) + 1),
            Some(self.location()),
        );
        if self.kind == "instance"
            && let Some(parent) = self.doc.unit(self.doc.scope_at[self.at])
        {
            r.label = format!("{}.{}", self.doc.text(parent.name), self.doc.text(self.at));
        }
        r
    }
}

/// Locations with the text the picker shows for them.
pub(super) fn locations(targets: &[Target<'_>]) -> Value {
    let mut budget = 256 * 1024usize;
    Value::Array(
        targets
            .iter()
            .map(|t| {
                let mut value = t.location();
                value["vtcodeKind"] = json!(t.kind);
                let line = t.doc.line(t.at);
                let start = t.doc.lines[line];
                let end = t.doc.lines.get(line + 1).copied();
                let text = t.doc.source[start..end.unwrap_or(t.doc.source.len())].trim();
                if text.len() <= budget.min(1024) {
                    budget -= text.len();
                    value["vtcodeLine"] = json!(text);
                }
                value
            })
            .collect(),
    )
}

impl Navigator {
    /// Fields of a structure, members of an instance, interface or package:
    /// the scope that `x.` or `x::` opens.
    pub(super) fn members<'a>(
        &'a self,
        mut s: Symbol<'a>,
    ) -> Option<(&'a str, &'a Document, usize)> {
        for _ in 0..8 {
            if let Some(&scope) = s.doc.members.get(&s.decl.name) {
                return Some((s.uri, s.doc, scope));
            }
            if let Some(&ty) = s.doc.typed.get(&s.decl.name) {
                let next = self.resolve(s.uri, s.doc, ty)?;
                if std::ptr::eq(next.decl, s.decl) {
                    return None;
                }
                s = next;
                continue;
            }
            if let Some(ty) = s.decl.target {
                s = self.global(s.uri, s.doc.text(ty))?;
                continue;
            }
            return matches!(s.decl.kind, "module" | "interface" | "package" | "class")
                .then(|| (s.uri, s.doc, s.doc.scope_at[s.decl.name]))
                .filter(|&(_, _, scope)| scope != 0);
        }
        None
    }

    /// Like `resolve`, but keeps every candidate when several units with the
    /// same name are equally near.
    fn resolve_all<'a>(&'a self, uri: &'a str, doc: &'a Document, i: usize) -> Vec<Symbol<'a>> {
        let unresolved = |s: &Symbol<'_>| {
            s.decl.kind == "instance" && std::ptr::eq(s.doc, doc) && s.decl.name == i
        };
        let found = self.resolve(uri, doc, i);
        if let Some(s) = found.filter(|s| !unresolved(s)) {
            return vec![s];
        }
        let native = doc.vhdl.is_some();
        let mut all = if let Some(&ty) = doc.connections.get(&i) {
            self.nearest(uri, doc.text(ty))
                .into_iter()
                .filter_map(|m| {
                    let scope = m.doc.scope_at[m.decl.name];
                    let index = m.doc.lookup(scope, doc.text(i), native)?;
                    Some(Symbol {
                        decl: &m.doc.decls[index],
                        ..m
                    })
                })
                .collect()
        } else if let Some(ty) = found.and_then(|s| s.decl.target) {
            self.nearest(uri, doc.text(ty))
        } else if i > 0 && doc.text(i - 1) == "." {
            Vec::new()
        } else {
            self.nearest(uri, doc.text(i))
        };
        if all.is_empty() {
            all.extend(found);
        }
        all
    }

    /// The ports of a module in the order of its header.
    fn ports<'a>(&self, module: Symbol<'a>) -> Vec<&'a Decl> {
        let doc = module.doc;
        let scope = doc.scope_at[module.decl.name];
        let mut ports: Vec<_> = doc
            .decls
            .iter()
            .filter(|d| d.scope == scope && matches!(d.kind, "input" | "output" | "inout"))
            .collect();
        ports.sort_by_key(|d| d.name);
        // `module m(b, a); input a, b;` names the order separately.
        let mut open = module.decl.name + 1;
        if doc.text(open) == "#" {
            open = doc.after(open + 1);
        }
        if doc.vhdl.is_none() && doc.text(open) == "(" {
            let end = doc.after(open);
            if ports.first().is_some_and(|d| d.name > end) {
                let order: HashMap<_, _> = (open..end).map(|i| (doc.text(i), i)).collect();
                ports.sort_by_key(|d| order.get(doc.text(d.name)).copied().unwrap_or(d.name));
            }
        }
        ports
    }

    pub(super) fn port_at<'a>(&self, module: Symbol<'a>, position: usize) -> Option<Symbol<'a>> {
        let decl = self.ports(module).get(position).copied()?;
        Some(Symbol { decl, ..module })
    }

    /// Child ports that a net reaches through `.*`.
    pub(super) fn wildcards<'a>(&'a self, s: Symbol<'a>) -> Vec<(usize, &'a Instance, Symbol<'a>)> {
        let doc = s.doc;
        let mut result = Vec::new();
        for &(index, star) in &doc.actuals().wildcards {
            let inst = &doc.instances[index];
            let visible = doc
                .local(doc.scope_at[inst.ty], s.name())
                .is_some_and(|d| std::ptr::eq(&doc.decls[d], s.decl));
            if visible
                && !self.is_bound(doc, inst, s.name())
                && let Some(port) = self.member(s.uri, doc.text(inst.ty), s.name())
                && matches!(port.decl.kind, "input" | "output" | "inout")
            {
                result.push((star, inst, port));
            }
        }
        result
    }

    fn is_bound(&self, doc: &Document, inst: &Instance, port: &str) -> bool {
        doc.connections_of(inst)
            .any(|i| doc.connections.get(&i) == Some(&inst.ty) && doc.text(i) == port)
    }

    /// Whether a type name can mean this module. Equal candidates all count:
    /// leaving out an instance is worse than showing one too many.
    fn may_be(&self, from: &str, name: &str, module: Symbol<'_>) -> bool {
        name.eq_ignore_ascii_case(module.name())
            && self.nearest(from, name).iter().any(|s| {
                std::ptr::eq(s.decl, module.decl)
                    || std::ptr::eq(self.implementation(*s).decl, module.decl)
            })
    }

    pub(super) fn instances<'a>(
        &'a self,
        module: Symbol<'_>,
    ) -> Vec<(&'a str, &'a Document, &'a Instance)> {
        self.demand.want(Look::Instances, module.name());
        let mut found = Vec::new();
        for (uri, doc) in &self.docs {
            let mut same = None;
            for inst in &doc.instances {
                if doc.text(inst.ty).eq_ignore_ascii_case(module.name())
                    && *same.get_or_insert_with(|| self.may_be(uri, module.name(), module))
                {
                    found.push((uri.as_str(), doc, inst));
                }
            }
        }
        found.sort_by_key(|(uri, _, inst)| (*uri, inst.ty, inst.decl));
        found
    }

    /// The entity or module that owns a port.
    fn owner_of<'a>(&'a self, s: Symbol<'a>) -> Option<Symbol<'a>> {
        let s = match s.doc.inherited(s.decl) {
            Some(port) => self.interface(port)?,
            None => s,
        };
        let owner = s.doc.scopes[s.decl.scope].owner?;
        let decl = &s.doc.decls[owner];
        if decl.kind == "architecture" || decl.kind == "module" && decl.name == decl.prefix {
            return self.global(s.uri, s.doc.text(decl.name));
        }
        Some(Symbol { decl, ..s })
    }

    /// Where parents connect this port or set this parameter, with the
    /// instance's type token.
    pub(super) fn bindings<'a>(
        &'a self,
        s: Symbol<'a>,
        parent: Option<(&str, usize)>,
    ) -> Vec<(Target<'a>, &'a Decl)> {
        let Some(owner) = self
            .owner_of(s)
            .filter(|o| matches!(o.decl.kind, "module" | "interface"))
        else {
            return Vec::new();
        };
        let kind = match s.decl.kind {
            "input" => "input",
            "output" => "output",
            "parameter" => "parameter",
            _ => "connection",
        };
        let mut position = None;
        let mut result = Vec::new();
        for (uri, doc, inst) in self.instances(owner) {
            if parent.is_some_and(|(file, ty)| file != uri || ty != inst.ty) {
                continue;
            }
            let named = doc.connections_of(inst).find(|&i| {
                doc.connections.get(&i) == Some(&inst.ty)
                    && (doc.text(i) == s.name()
                        || (doc.vhdl.is_some() || s.doc.vhdl.is_some())
                            && doc.text(i).eq_ignore_ascii_case(s.name()))
                    && doc.is_param(inst.ty, i) == (kind == "parameter")
            });
            let at = named.or_else(|| {
                if kind == "parameter" || inst.open == 0 {
                    return None;
                }
                let index = doc.instances.iter().position(|i| std::ptr::eq(i, inst))?;
                let actuals = doc.actuals();
                if let Some((_, star)) = actuals.wildcards.iter().find(|(i, _)| *i == index) {
                    return Some(*star);
                }
                let place = *position.get_or_insert_with(|| {
                    self.ports(owner)
                        .iter()
                        .position(|d| owner.doc.text(d.name) == s.name())
                });
                actuals
                    .positional
                    .iter()
                    .find(|(_, a)| a.instance == index && Some(a.position) == place)
                    .map(|(i, _)| *i)
            });
            if let Some(at) = at {
                let target = Target { uri, doc, at, kind };
                result.push((target, &doc.decls[inst.decl]));
                if result.len() >= TARGETS {
                    break;
                }
            }
        }
        result
    }

    /// Every use of something shared between files: types, packages,
    /// functions, macros, fields and enumeration values.
    fn uses<'a>(&'a self, s: Symbol<'a>) -> Vec<Target<'a>> {
        self.want_uses(s);
        let mut result = Vec::new();
        for (uri, doc) in &self.docs {
            for i in self.occurrences(uri, doc, s) {
                if uri == s.uri && i == s.decl.name {
                    continue;
                }
                result.push(Target {
                    uri,
                    doc,
                    at: i,
                    kind: if doc.types.contains_key(&i) {
                        "instance"
                    } else if doc.assignment(i) {
                        "write"
                    } else {
                        "read"
                    },
                });
                if result.len() >= TARGETS {
                    return result;
                }
            }
        }
        result
    }

    /// Have the host load the files where a symbol can be used.
    pub(super) fn want_uses(&self, s: Symbol<'_>) {
        let owner = s.doc.scopes[s.decl.scope]
            .owner
            .map(|o| s.doc.decls[o].kind);
        match s.decl.kind {
            "module" | "interface" => self.demand.want(Look::Instances, s.name()),
            "input" | "output" | "inout" => {
                if let Some(owner) = s.owner() {
                    self.demand.want(Look::Instances, owner);
                }
            }
            "parameter" if owner == Some("module") => {
                if let Some(owner) = s.owner() {
                    self.demand.want(Look::Instances, owner);
                }
            }
            "field" | "package" | "macro" | "class" | "modport" => {
                self.demand.want(Look::Uses, s.name());
            }
            _ if s.decl.scope == 0 || matches!(owner, Some("package" | "interface" | "class")) => {
                self.demand.want(Look::Uses, s.name());
            }
            _ => {}
        }
        if s.decl.kind == "interface" {
            self.demand.want(Look::Uses, s.name());
        }
    }

    /// Where a net gets its value inside its module, including the outputs
    /// of the instances it is connected to.
    fn writes<'a>(&'a self, s: Symbol<'a>) -> Vec<Target<'a>> {
        let s = self.implementation(s);
        self.local_uses(s)
            .filter(|(_, kind, _)| *kind == "write")
            .take(TARGETS)
            .map(|(at, _, peer)| Target {
                uri: s.uri,
                doc: s.doc,
                at,
                kind: if peer.is_some() { "output" } else { "write" },
            })
            .collect()
    }

    /// Every driver of a net: assignments first, then the parent for inputs.
    pub(super) fn drivers<'a>(&'a self, s: Symbol<'a>) -> Vec<Target<'a>> {
        let mut found = self.writes(s);
        if matches!(s.decl.kind, "input" | "inout") {
            found.extend(self.bindings(s, None).into_iter().map(|(t, _)| t));
        }
        found
    }

    /// Where to go from a declaration.
    pub(super) fn onward<'a>(&'a self, s: Symbol<'a>) -> Vec<Target<'a>> {
        let found = match s.decl.kind {
            "module" | "interface" => {
                let mut found: Vec<_> = self
                    .instances(s)
                    .into_iter()
                    .map(|(uri, doc, inst)| Target {
                        uri,
                        doc,
                        at: doc.decls[inst.decl].name,
                        kind: "instance",
                    })
                    .collect();
                if s.decl.kind == "interface" {
                    let seen: HashSet<_> =
                        found.iter().map(|t| (t.uri, t.doc.line(t.at))).collect();
                    found.extend(
                        self.uses(s)
                            .into_iter()
                            .filter(|t| !seen.contains(&(t.uri, t.doc.line(t.at)))),
                    );
                }
                found
            }
            "signal" | "input" | "output" | "inout" => {
                let found = self.drivers(s);
                if found.is_empty() {
                    let inner = self.implementation(s);
                    let mut reads: Vec<_> = self
                        .local_uses(inner)
                        .take(TARGETS)
                        .map(|(at, kind, _)| Target {
                            uri: inner.uri,
                            doc: inner.doc,
                            at,
                            kind,
                        })
                        .collect();
                    if s.decl.kind == "output" {
                        reads.extend(self.bindings(s, None).into_iter().map(|(t, _)| t));
                    }
                    reads
                } else {
                    found
                }
            }
            "parameter" => {
                let mut found: Vec<_> =
                    self.bindings(s, None).into_iter().map(|(t, _)| t).collect();
                found.extend(self.uses(s));
                found
            }
            _ => self.uses(s),
        };
        tidy(found)
    }

    /// Ctrl+click. A use leads to its declaration, and the declaration leads
    /// on to where the net is assigned, the input connected or the module
    /// instantiated.
    pub(super) fn definition(&self, uri: &str, doc: &Document, i: usize) -> Value {
        let (uri, doc) = self.held(uri, doc);
        let found = self.resolve_all(uri, doc, i);
        let Some(&s) = found.first() else {
            return Value::Null;
        };
        if found.len() > 1 {
            let targets: Vec<_> = found
                .into_iter()
                .map(|s| Target::new(s, s.decl.kind))
                .collect();
            return locations(&tidy(targets));
        }
        // An inherited VHDL port has its declaration in the entity.
        if s.uri != uri || s.decl.name != i || s.doc.inherited(s.decl).is_some() {
            return s.location();
        }
        let next = self.onward(s);
        match &next[..] {
            [] => s.location(),
            [one] => one.location(),
            _ => locations(&next),
        }
    }

    /// Straight to the driver from any use: the assignment of a net, what an
    /// instance's input is connected to, or the instances of a module.
    pub(super) fn implementations(&self, uri: &str, doc: &Document, i: usize) -> Value {
        let (uri, doc) = self.held(uri, doc);
        let found = self.resolve_all(uri, doc, i);
        let Some(&s) = found.first() else {
            return Value::Null;
        };
        let port = doc.connections.contains_key(&i);
        let targets = if matches!(s.decl.kind, "module" | "interface")
            && (s.uri != uri || s.decl.name != i)
        {
            // From an instance: the module, or the body of an entity.
            let mut bodies = Vec::new();
            for &s in &found {
                bodies.extend(self.bodies(s));
            }
            bodies
        } else if port && matches!(s.decl.kind, "input" | "parameter") {
            match self.connected(uri, doc, i) {
                Some(net) if s.decl.kind == "input" => {
                    let drivers = self.drivers(net);
                    if drivers.is_empty() {
                        vec![Target::new(net, net.decl.kind)]
                    } else {
                        drivers
                    }
                }
                _ => {
                    let at = doc
                        .association(i)
                        .filter(|(a, b)| a < b)
                        .map_or(i, |(a, _)| a);
                    vec![Target {
                        uri,
                        doc,
                        at,
                        kind: "connection",
                    }]
                }
            }
        } else {
            found.iter().flat_map(|&s| self.onward(s)).collect()
        };
        let targets = tidy(targets);
        match &targets[..] {
            [] => Value::Null,
            [one] => one.location(),
            _ => locations(&targets),
        }
    }

    fn held<'a>(&'a self, uri: &'a str, doc: &'a Document) -> (&'a str, &'a Document) {
        self.docs
            .get_key_value(uri)
            .map_or((uri, doc), |(u, d)| (u.as_str(), d))
    }

    /// A module, or the architectures of an entity.
    fn bodies<'a>(&'a self, s: Symbol<'a>) -> Vec<Target<'a>> {
        let mut found = Vec::new();
        if s.doc.vhdl.is_some() {
            for (uri, doc) in &self.docs {
                let Some(v) = &doc.vhdl else { continue };
                for &(name, unit) in &v.architectures {
                    if doc.text(unit).eq_ignore_ascii_case(s.name()) {
                        found.push(Target {
                            uri,
                            doc,
                            at: name,
                            kind: "architecture",
                        });
                    }
                }
            }
        }
        if found.is_empty() {
            found.push(Target::new(s, s.decl.kind));
        }
        found
    }
}

/// One entry per line, in the order of files and lines.
fn tidy(mut targets: Vec<Target<'_>>) -> Vec<Target<'_>> {
    targets.sort_by_key(|t| (t.uri, t.at));
    targets.dedup_by_key(|t| (t.uri, t.doc.line(t.at)));
    targets.truncate(TARGETS);
    targets
}
