mod bits;
mod clocks;
mod features;
mod files;
mod flow;
mod hover;
mod literals;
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
use vtcode_extension_api::language::{LanguageServer, Update};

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
    revision: u64,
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
        self.revision += 1;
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
        let candidates = self.globals.get(&name.to_ascii_lowercase())?;
        // Explicit includes take precedence over coincidental same-name macros.
        let included = if candidates.len() > 1 {
            self.docs.get(from).and_then(|doc| {
                doc.includes
                    .iter()
                    .filter_map(|&i| self.include(from, doc.text(i)))
                    .find(|target| candidates.iter().any(|uri| uri == target))
            })
        } else {
            None
        };
        let native = self.docs.get(from).is_some_and(|d| d.vhdl.is_some());
        let mut best = None;
        let mut ambiguous = false;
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
            match best {
                Some((score, _)) if rank < score => continue,
                Some((score, _)) if rank == score => {
                    // Without a project list, sibling builds can export the same
                    // unit. A lexical path tie-break would invent port widths.
                    ambiguous = true;
                }
                _ => {
                    best = Some((rank, symbol));
                    ambiguous = false;
                }
            }
        }
        best.filter(|_| !ambiguous).map(|(_, symbol)| symbol)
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
            let prev = doc.local(doc.scope_at[i], doc.text(i - 2))?;
            let ty = doc.decls[prev].target?;
            return self.member(uri, doc.text(ty), name);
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
        let other = if doc.connections.contains_key(&i) {
            doc.direct_actual(i).filter(|&token| token != i)?
        } else {
            doc.binding_port(i)?
        };
        self.resolve(uri, doc, other)
    }

    fn references(&self, symbol: Symbol<'_>, only: Option<&str>, include_decl: bool) -> Value {
        let mut refs = Vec::new();
        for (uri, doc) in &self.docs {
            if only.is_some_and(|target| target != uri) {
                continue;
            }
            for i in doc.candidates(symbol) {
                if !include_decl && uri == symbol.uri && i == symbol.decl.name {
                    continue;
                }
                if self
                    .resolve(uri, doc, i)
                    .is_some_and(|r| std::ptr::eq(r.decl, symbol.decl))
                    || (uri == symbol.uri
                        && doc
                            .implicit_net(i)
                            .is_some_and(|net| std::ptr::eq(net, symbol.decl)))
                {
                    refs.push(if only.is_some() {
                        json!({"range":doc.range(i)})
                    } else {
                        location(uri, doc, i)
                    });
                    if refs.len() >= 4096 {
                        return Value::Array(refs);
                    }
                }
            }
        }
        Value::Array(refs)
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
                Some("hierarchy") => self.hierarchy(uri, doc),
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
                Some("checks" | "hierarchy" | "clocks") => return Value::Null,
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
                "textDocument/definition" => file_location(target),
                "textDocument/hover" => {
                    json!({"contents":format!("Include · {}\n{target}",filename(target)),
                        "vtcodeRows":[{"kind":"file","label":filename(target),"detail":"include"},
                            {"kind":"reference","label":target}]})
                }
                _ => Value::Null,
            };
        }
        let Some(symbol) = self.resolve(uri, doc, i) else {
            return Value::Null;
        };
        match method {
            "textDocument/definition" | "textDocument/declaration" => symbol.location(),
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
                return json!({"capabilities":{
                    "textDocumentSync":2, "hoverProvider":true, "definitionProvider":true,
                    "declarationProvider":true, "referencesProvider":true, "documentHighlightProvider":true,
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
        if method == "workspace/symbol" {
            return self.symbols(params["query"].as_str().unwrap_or_default());
        }
        let mut result = self.query(method, params);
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
