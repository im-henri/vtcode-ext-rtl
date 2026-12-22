mod bits;
mod clocks;
#[cfg(test)]
mod design_tests;
mod explore;
mod features;
mod files;
mod flow;
mod hierarchy;
mod hover;
mod literals;
mod needs;
mod network;
mod syntax;
#[cfg(test)]
mod tests;
mod trace;
mod vhdl;
mod views;

use percent_encoding::percent_decode_str;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use syntax::{Decl, Document};
use vtcode_extension_api::language::{LanguageServer, Look, Update};

#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn vtcode_activate() -> i32 {
    0
}

vtcode_extension_api::language_server!(Navigator);

#[derive(Default)]
pub struct Navigator {
    docs: HashMap<String, Document>,
    files: files::Index,
    globals: HashMap<String, Vec<String>>,
    dirty: HashSet<String>,
    routes: std::cell::OnceCell<network::Workspace>,
    /// Changes when declarations that a graph step can name have moved.
    revision: u64,
    /// Numbers of files in graph steps. More sources never renumber them.
    ids: HashMap<String, usize>,
    names: Vec<String>,
    demand: needs::Demand,
    relink_vhdl: bool,
}

#[derive(Clone, Copy)]
struct Symbol<'a> {
    uri: &'a str,
    doc: &'a Document,
    decl: &'a Decl,
}

impl<'a> Symbol<'a> {
    fn dialect(self) -> &'static str {
        if self.doc.vhdl.is_some() {
            "VHDL"
        } else if self
            .uri
            .rsplit_once('.')
            .is_some_and(|(_, s)| s.eq_ignore_ascii_case("sv") || s.eq_ignore_ascii_case("svh"))
        {
            "SV"
        } else {
            "Verilog"
        }
    }
    fn name(self) -> &'a str {
        self.doc.text(self.decl.name)
    }
    fn location(self) -> Value {
        if let Some(port) = self.doc.inherited(self.decl) {
            return port.location.clone();
        }
        location(self.uri, self.doc, self.decl.name)
    }
    fn owner(self) -> Option<&'a str> {
        let decl = self.doc.scopes[self.decl.scope].owner?;
        Some(self.doc.text(self.doc.decls[decl].name))
    }
}

fn filename(uri: &str) -> String {
    percent_decode_str(uri.rsplit('/').next().unwrap_or(uri))
        .decode_utf8_lossy()
        .into_owned()
}

fn width(signature: &str) -> Option<u64> {
    let (_, range) = signature.split_once('[')?;
    let (a, b) = range.split_once(']')?.0.split_once(':')?;
    a.trim()
        .parse::<i64>()
        .ok()?
        .abs_diff(b.trim().parse::<i64>().ok()?)
        .checked_add(1)
}

fn location(uri: &str, doc: &Document, i: usize) -> Value {
    json!({"uri":uri,"range":doc.range(i)})
}

fn file_location(uri: &str) -> Value {
    let start = json!({"line":0,"character":0});
    json!({"uri":uri,"range":{"start":start,"end":start}})
}

fn affinity(a: &str, b: &str) -> usize {
    a.split('/')
        .zip(b.split('/'))
        .take_while(|(a, b)| a == b)
        .count()
}

impl Navigator {
    fn remove_globals(&mut self, uri: &str) {
        if let Some(doc) = self.docs.get(uri) {
            for name in doc.scopes[0].symbols.keys() {
                if let Some(files) = self.globals.get_mut(&name.to_ascii_lowercase()) {
                    files.retain(|file| file != uri);
                    if files.is_empty() {
                        self.globals.remove(&name.to_ascii_lowercase());
                    }
                }
            }
        }
    }

    fn parse(&mut self, uri: String, source: String) {
        self.routes.take();
        if self.docs.contains_key(&uri) {
            self.revision += 1;
        } else if !self.ids.contains_key(&uri) {
            self.ids.insert(uri.clone(), self.names.len());
            self.names.push(uri.clone());
        }
        self.relink_vhdl |= vhdl::handles(&uri);
        self.remove_globals(&uri);
        let doc = if vhdl::handles(&uri) {
            vhdl::parse(source)
        } else {
            Document::parse(source)
        };
        for name in doc.scopes[0].symbols.keys() {
            self.globals
                .entry(name.to_ascii_lowercase())
                .or_default()
                .push(uri.clone());
        }
        let entry = self.docs.entry(uri);
        if let std::collections::hash_map::Entry::Vacant(new) = &entry {
            self.files.add(new.key());
        }
        entry.insert_entry(doc);
    }

    fn include<'a>(&'a self, uri: &str, quoted: &str) -> Option<&'a str> {
        let name = quoted
            .strip_prefix('"')?
            .strip_suffix('"')?
            .replace('\\', "/");
        if name.is_empty() || name.starts_with('/') {
            return None;
        }
        let path = percent_decode_str(uri).decode_utf8_lossy();
        let mut parts: Vec<_> = path.split('/').collect();
        parts.pop();
        for part in name.split('/') {
            match part {
                "." | "" => {}
                ".." => {
                    parts.pop()?;
                }
                part => parts.push(part),
            }
        }
        let full = parts.join("/");
        let suffix = format!("/{name}");
        self.docs
            .keys()
            .filter_map(|file| {
                let decoded = percent_decode_str(file).decode_utf8_lossy();
                if decoded == full {
                    Some((usize::MAX, file.as_str()))
                } else if decoded.ends_with(&suffix) {
                    Some((affinity(uri, file), file.as_str()))
                } else {
                    None
                }
            })
            .max()
            .map(|(_, uri)| uri)
    }

    fn global<'a>(&'a self, from: &str, name: &str) -> Option<Symbol<'a>> {
        // Without a project list, sibling builds can export the same unit.
        // Picking one of them would invent port widths.
        match self.nearest(from, name)[..] {
            [symbol] => Some(symbol),
            _ => None,
        }
    }

    /// The best definitions of a unit or macro, all equally near.
    fn nearest<'a>(&'a self, from: &str, name: &str) -> Vec<Symbol<'a>> {
        let source = self.docs.get(from);
        let native = source.is_some_and(|d| d.vhdl.is_some());
        if source.is_none_or(|d| d.lookup(0, name, native).is_none()) {
            self.demand.want(Look::Definitions, name);
        }
        let Some(candidates) = self.globals.get(&name.to_ascii_lowercase()) else {
            return Vec::new();
        };
        // Explicit includes take precedence over coincidental same-name macros.
        let included = if candidates.len() > 1 {
            source.and_then(|doc| {
                doc.includes
                    .iter()
                    .filter_map(|&i| self.include(from, doc.text(i)))
                    .find(|target| candidates.iter().any(|uri| uri == target))
            })
        } else {
            None
        };
        let mut best = Vec::new();
        let mut score = None;
        for uri in candidates {
            let doc = &self.docs[uri];
            let Some(index) = doc.lookup(0, name, native) else {
                continue;
            };
            let decl = &doc.decls[index];
            let symbol = Symbol { uri, doc, decl };
            let rank = (
                included == Some(symbol.uri),
                !symbol.arch_only(),
                affinity(from, uri),
                native == doc.vhdl.is_some(),
            );
            if score > Some(rank) {
                continue;
            }
            if score < Some(rank) {
                best.clear();
                score = Some(rank);
            }
            best.push(symbol);
        }
        best
    }

    fn member<'a>(&'a self, from: &str, ty: &str, name: &str) -> Option<Symbol<'a>> {
        let owner = self.global(from, ty)?;
        let doc = owner.doc;
        let scope = doc.scope_at[owner.decl.name];
        let decl = &doc.decls[doc.lookup(
            scope,
            name,
            self.docs.get(from).is_some_and(|d| d.vhdl.is_some()),
        )?];
        Some(Symbol {
            uri: owner.uri,
            doc,
            decl,
        })
    }

    fn resolve<'a>(&'a self, uri: &'a str, doc: &'a Document, i: usize) -> Option<Symbol<'a>> {
        let name = doc.text(i);
        if let Some(&ty) = doc.connections.get(&i) {
            return self.member(uri, doc.text(ty), name);
        }
        if doc.types.contains_key(&i) {
            return self.global(uri, name);
        }
        if i >= 2 && doc.text(i - 1) == "." {
            if doc.vhdl.is_some() {
                if doc.text(i - 2).eq_ignore_ascii_case("work")
                    || doc.vhdl.as_ref()?.imports.contains(&i)
                {
                    return self.global(uri, name);
                }
                return self.member(uri, doc.text(i - 2), name);
            }
            let base = self.resolve(uri, doc, doc.before_member(i)?)?;
            let (uri, doc, scope) = self.members(base)?;
            let decl = &doc.decls[doc.lookup(scope, name, false)?];
            return Some(Symbol { uri, doc, decl });
        }
        if i >= 3 && doc.text(i - 1) == ":" && doc.text(i - 2) == ":" {
            return self.member(uri, doc.text(i - 3), name);
        }
        if let Some(idx) = doc.local(doc.scope_at[i], name) {
            let decl = &doc.decls[idx];
            if let Some(port) = doc.inherited(decl) {
                return self.interface(port);
            }
            if doc.vhdl.is_some() && decl.kind == "module" && decl.prefix == decl.name {
                return self.global(uri, name);
            }
            if decl.name == i
                && let Some(target) = decl.target
            {
                return self
                    .global(uri, doc.text(target))
                    .or(Some(Symbol { uri, doc, decl }));
            }
            return Some(Symbol { uri, doc, decl });
        }
        for &pkg in &doc.imports {
            if let Some(member) = self.member(uri, doc.text(pkg), name) {
                return Some(member);
            }
        }
        if let Some(v) = &doc.vhdl {
            if let Some(&owner) = doc.scopes[doc.scope_at[i]].owner.as_ref() {
                let d = &doc.decls[owner];
                if d.kind == "module"
                    && d.name == d.prefix
                    && let Some(s) = self.member(uri, doc.text(d.name), name)
                {
                    return Some(s);
                }
            }
            for &pkg in &v.imports {
                if let Some(member) = self.member(uri, doc.text(pkg), name) {
                    return Some(member);
                }
            }
        }
        self.global(uri, name)
    }

    // A named port and the expression in its parentheses have different
    // scopes, even when both tokens have the same spelling.
    fn connected<'a>(&'a self, uri: &'a str, doc: &'a Document, i: usize) -> Option<Symbol<'a>> {
        if let Some(decl) = doc.implicit_net(i) {
            return Some(Symbol { uri, doc, decl });
        }
        if let Some(actual) = doc.actuals().positional.get(&i) {
            let ty = doc.instances[actual.instance].ty;
            return self.port_at(self.global(uri, doc.text(ty))?, actual.position);
        }
        let other = if doc.connections.contains_key(&i) {
            doc.direct_actual(i).filter(|&token| token != i)?
        } else {
            doc.binding_port(i)?
        };
        self.resolve(uri, doc, other)
    }

    /// Tokens of `doc` that mean `symbol`.
    fn occurrences<'a>(
        &'a self,
        uri: &'a str,
        doc: &'a Document,
        symbol: Symbol<'a>,
    ) -> impl Iterator<Item = usize> + 'a {
        let owner = symbol.owner();
        let unit = matches!(symbol.decl.kind, "module" | "interface");
        doc.candidates(symbol).filter(move |&i| {
            if uri == symbol.uri
                && doc
                    .implicit_net(i)
                    .is_some_and(|net| std::ptr::eq(net, symbol.decl))
            {
                return true;
            }
            // `.clk` of some other module is by far the most common namesake.
            if let Some(&ty) = doc.connections.get(&i)
                && !owner.is_some_and(|o| o.eq_ignore_ascii_case(doc.text(ty)))
            {
                return false;
            }
            if unit && doc.types.contains_key(&i) {
                return self
                    .nearest(uri, doc.text(i))
                    .iter()
                    .any(|s| std::ptr::eq(s.decl, symbol.decl));
            }
            self.resolve(uri, doc, i)
                .is_some_and(|r| std::ptr::eq(r.decl, symbol.decl))
        })
    }

    fn references(&self, symbol: Symbol<'_>, only: Option<&str>, include_decl: bool) -> Value {
        if let Some(only) = only {
            let Some(doc) = self.docs.get(only) else {
                return Value::Null;
            };
            return Value::Array(
                self.occurrences(only, doc, symbol)
                    .filter(|&i| include_decl || only != symbol.uri || i != symbol.decl.name)
                    .take(4096)
                    .map(|i| json!({"range":doc.range(i)}))
                    .collect(),
            );
        }
        self.want_uses(symbol);
        let mut found = Vec::new();
        'files: for (uri, doc) in &self.docs {
            for i in self.occurrences(uri, doc, symbol) {
                let declared = uri == symbol.uri && i == symbol.decl.name;
                if declared && !include_decl {
                    continue;
                }
                let kind = if declared {
                    symbol.decl.kind
                } else if doc.types.contains_key(&i) {
                    "instance"
                } else if doc.connections.contains_key(&i) {
                    "connection"
                } else if doc.assignment(i) {
                    "write"
                } else {
                    "read"
                };
                found.push(explore::Target {
                    uri,
                    doc,
                    at: i,
                    kind,
                });
                if found.len() >= 4096 {
                    break 'files;
                }
            }
        }
        if matches!(symbol.decl.kind, "input" | "output" | "inout") {
            // Positional and `.*` connections do not spell the port.
            found.extend(
                self.bindings(symbol, None)
                    .into_iter()
                    .map(|(t, _)| t)
                    .filter(|t| !t.doc.connections.contains_key(&t.at)),
            );
        }
        // This file first, then the rest in order.
        found.sort_by_key(|t| (t.uri != symbol.uri, t.uri, t.at));
        found.dedup_by_key(|t| (t.uri, t.at));
        explore::locations(&found)
    }

    fn query(&self, method: &str, params: &Value) -> Value {
        let uri = params["textDocument"]["uri"].as_str();
        if matches!(method, "vtcode/sidebar" | "vtcode/inspect") && params["view"] == "files" {
            return self.active_files(uri.unwrap_or_default(), method, params);
        }
        let Some(uri) = uri else {
            return Value::Null;
        };
        let Some(doc) = self.docs.get(uri) else {
            return Value::Null;
        };
        if method == "textDocument/inlayHint" {
            return self.port_hints(uri, doc, &params["range"]);
        }
        if method == "textDocument/semanticTokens/full" {
            return doc.semantic_tokens();
        }
        if method == "textDocument/foldingRange" {
            return doc.folds();
        }
        if method == "textDocument/documentLink" {
            if let Some(v) = &doc.vhdl {
                return Value::Array(v.imports.iter().filter_map(|&i|{
                    let s=self.global(uri,doc.text(i)).filter(|s|s.decl.kind=="package")?;
                    Some(json!({"range":doc.range(i),"target":s.uri,"tooltip":format!("Open package {}",s.name())}))
                }).collect());
            }
            return Value::Array(doc.includes.iter().filter_map(|&i| {
                let target=self.include(uri,doc.text(i))?;
                Some(json!({"range":doc.range(i),"target":target,"tooltip":format!("Open {}",filename(target))}))
            }).collect());
        }
        if method == "vtcode/sidebar" {
            return match params["view"].as_str() {
                Some("hierarchy") => self.unit_list(),
                Some("checks") => self.checks(uri, doc),
                Some("clocks") => self.clocks(uri, doc),
                Some("trace" | "flow" | "graph") => Value::Null,
                _ => self.outline(uri, doc),
            };
        }
        let line = params["position"]["line"].as_u64().unwrap_or_default() as usize;
        let col = params["position"]["character"].as_u64().unwrap_or_default() as usize;
        if method == "textDocument/completion" {
            return self.complete(uri, doc, line, col);
        }
        let token = doc.token_at(line, col);
        let view = params["view"].as_str().unwrap_or_default();
        // An explicit graph step takes precedence over a select under the
        // original editor cursor, including when inspecting an individual bit.
        if method == "vtcode/inspect"
            && matches!(view, "trace" | "flow")
            && params["trail"].as_array().is_some_and(|p| !p.is_empty())
        {
            return self.network(uri, doc, token, params);
        }
        if (matches!(
            method,
            "textDocument/hover"
                | "textDocument/definition"
                | "textDocument/references"
                | "textDocument/documentHighlight"
        ) || (method == "vtcode/inspect" && matches!(view, "flow" | "trace" | "design" | "")))
            && let Some(i) = token
            && let Some(value) = self.select_query(uri, doc, i, method, params)
        {
            return value;
        }
        if method == "vtcode/inspect" {
            match params["view"].as_str() {
                Some("graph") => return self.network(uri, doc, token, params),
                Some("trace") => return self.trace(uri, doc, token),
                Some("flow") => return self.flow(uri, doc, token),
                Some("hierarchy") => return self.hierarchy(uri, doc, token, params),
                Some("checks" | "clocks") => return Value::Null,
                _ => {}
            }
        }
        let Some(i) = token else {
            return Value::Null;
        };
        if matches!(method, "textDocument/hover" | "vtcode/inspect")
            && let Some(value) = literals::describe(doc.text(i), method)
        {
            return value;
        }
        if doc.includes.contains(&i)
            && let Some(target) = self.include(uri, doc.text(i))
        {
            return match method {
                "textDocument/definition" | "textDocument/implementation" => file_location(target),
                "textDocument/hover" => {
                    json!({"contents":format!("Include · {}\n{target}",filename(target)),
                        "vtcodeRows":[{"kind":"file","label":filename(target),"detail":"include"},
                            {"kind":"reference","label":target}]})
                }
                _ => Value::Null,
            };
        }
        match method {
            "textDocument/definition" => return self.definition(uri, doc, i),
            "textDocument/implementation" => return self.implementations(uri, doc, i),
            _ => {}
        }
        let Some(symbol) = self.resolve(uri, doc, i) else {
            return Value::Null;
        };
        match method {
            "textDocument/declaration" => symbol.location(),
            "textDocument/hover" => self.symbol_hover(uri, doc, i, symbol),
            "vtcode/inspect" => self.inspect(symbol, uri, doc, i),
            "textDocument/references" => self.references(
                symbol,
                None,
                params["context"]["includeDeclaration"]
                    .as_bool()
                    .unwrap_or(true),
            ),
            "textDocument/documentHighlight" => self.references(symbol, Some(uri), true),
            _ => Value::Null,
        }
    }
}

impl LanguageServer for Navigator {
    fn update(&mut self, update: Update, text: &str) {
        if let Some(doc) = self.docs.get_mut(&update.uri) {
            if update.range.is_none() && doc.source == text {
                return;
            }
            if let Some([a, b]) = update.range {
                // A fixed-width decimal edit (bus bounds, constants) changes no
                // token positions or bindings. Signatures read the live source.
                let numeric = a < b
                    && b - a == text.len()
                    && text.bytes().all(|c| c.is_ascii_digit())
                    && doc.source[a..b].bytes().all(|c| c.is_ascii_digit());
                let inline = numeric && !self.dirty.contains(&update.uri) && {
                    let idx = doc.tokens.partition_point(|t| t.end <= a);
                    doc.tokens.get(idx).is_some_and(|t| {
                        t.start <= a
                            && t.end >= b
                            && doc.source.as_bytes()[t.start].is_ascii_digit()
                    })
                };
                update.apply(&mut doc.source, text);
                self.revision += 1;
                self.relink_vhdl |= doc.vhdl.is_some();
                if !inline {
                    self.dirty.insert(update.uri);
                }
                return;
            }
        }
        self.dirty.remove(&update.uri);
        self.parse(update.uri, text.to_owned());
    }

    fn request(&mut self, method: &str, params: &Value) -> Value {
        match method {
            "initialize" => {
                self.demand.offer(params);
                return json!({"capabilities":{
                    "textDocumentSync":2, "hoverProvider":true, "definitionProvider":true,
                    "declarationProvider":true, "implementationProvider":true, "referencesProvider":true, "documentHighlightProvider":true,
                    "documentLinkProvider":{}, "workspaceSymbolProvider":true,
                    "foldingRangeProvider":true, "inlayHintProvider":true, "completionProvider":{"triggerCharacters":["."]},
                    "semanticTokensProvider":{"legend":{"tokenTypes":features::TYPES,
                        "tokenModifiers":["declaration","readonly"]},"full":true}
                }});
            }
            "textDocument/didClose" => {
                if let Some(uri) = params["textDocument"]["uri"].as_str() {
                    self.dirty.remove(uri);
                    self.routes.take();
                    self.revision += 1;
                    self.relink_vhdl |= vhdl::handles(uri);
                    self.remove_globals(uri);
                    if self.docs.remove(uri).is_some() {
                        self.files.remove(uri);
                    }
                }
                return Value::Null;
            }
            "vtcode/searched" => {
                self.demand.searched(params);
                return Value::Null;
            }
            "initialized" | "textDocument/didSave" => return Value::Null,
            _ => {}
        }
        // Several edits may arrive before the first question. Parse once.
        if !self.dirty.is_empty() {
            for uri in std::mem::take(&mut self.dirty) {
                let text = std::mem::take(&mut self.docs.get_mut(&uri).unwrap().source);
                self.parse(uri, text);
            }
        }
        if std::mem::take(&mut self.relink_vhdl) {
            self.link_architectures();
        }
        self.demand.begin(params["vtcodeFinal"] == true);
        if method == "workspace/symbol" {
            let query = params["query"].as_str().unwrap_or_default();
            if query.len() > 2 {
                self.demand.want(Look::Text, query);
            }
            return match self.demand.take() {
                Some(more) => more,
                None => self.symbols(query),
            };
        }
        let mut result = self.query(method, params);
        if let Some(more) = self.demand.take() {
            return more;
        }
        if matches!(method, "vtcode/inspect" | "vtcode/sidebar")
            && let Some(rows) = result.as_array_mut()
        {
            self.source_lines(
                rows,
                params["textDocument"]["uri"].as_str().unwrap_or_default(),
            );
        }
        result
    }
}
