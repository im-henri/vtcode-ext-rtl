//! Tolerant, byte-indexed Verilog navigation. Keep tokens as offsets into one
//! source string. The lexer never searches inside comments or string literals.
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug)]
pub struct Token {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug)]
pub struct Decl {
    pub name: usize,
    pub kind: &'static str,
    pub scope: usize,
    pub prefix: usize,
    pub first_name: usize,
    pub end: usize,
    pub target: Option<usize>,
}

#[derive(Default)]
pub struct Scope {
    pub parent: usize,
    pub owner: Option<usize>,
    pub symbols: HashMap<String, usize>,
}

#[derive(Default)]
pub struct Document {
    pub(super) vhdl: Option<Box<super::vhdl::Data>>,
    pub source: String,
    pub tokens: Vec<Token>,
    pub lines: Vec<usize>,
    pub decls: Vec<Decl>,
    pub scopes: Vec<Scope>,
    pub scope_at: Vec<usize>,
    pub uses: HashMap<String, Vec<usize>>,
    pub includes: Vec<usize>,
    /// Token index of a named port or #parameter -> instantiated type token.
    pub connections: HashMap<usize, usize>,
    pub types: HashMap<usize, usize>,
    pub instance_ends: HashMap<usize, usize>,
    pub wiring: std::cell::OnceCell<super::network::Wiring>,
    pub edge_starts: Vec<usize>,
    pub clocks: std::cell::OnceCell<Vec<super::clocks::Block>>,
    pub flow: std::cell::OnceCell<super::flow::Graph>,
}

fn word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')
}
pub(super) fn identifier(s: &str) -> bool {
    s.as_bytes()
        .first()
        .is_some_and(|&c| c.is_ascii_alphabetic() || matches!(c, b'_' | b'\\' | b'$'))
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
            b'/' if b.get(i) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'/' if b.get(i) == Some(&b'*') => {
                i += 1;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(b.len());
                continue;
            }
            b'"' => {
                while i < b.len() {
                    let byte = b[i];
                    i += 1;
                    if byte == b'\\' {
                        i = (i + 1).min(b.len());
                    } else if matches!(byte, b'"' | b'\n') {
                        break;
                    }
                }
            }
            b'\\' => {
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
            }
            b'0'..=b'9' | b'\'' if c != b'\'' || b.get(i).is_some_and(|v| word(*v)) => {
                while i < b.len() && (word(b[i]) || b[i] == b'\'') {
                    i += 1;
                }
            }
            _ if c.is_ascii_whitespace() => continue,
            _ if word(c) => {
                while i < b.len() && word(b[i]) {
                    i += 1;
                }
            }
            _ if !c.is_ascii() => {
                while i < b.len() && !text.is_char_boundary(i) {
                    i += 1;
                }
            }
            _ => {}
        }
        tokens.push(Token { start, end: i });
    }
    tokens
}

fn declaration(s: &str) -> Option<&'static str> {
    Some(match s {
        "input" => "input",
        "output" => "output",
        "inout" => "inout",
        "parameter" | "localparam" | "genvar" | "specparam" => "parameter",
        "wire" | "reg" | "logic" | "tri" | "bit" | "int" | "integer" | "longint" | "time"
        | "real" | "shortint" | "byte" | "string" | "var" | "uwire" | "tri0" | "tri1" | "wand"
        | "wor" => "signal",
        _ => return None,
    })
}

fn modifier(s: &str) -> bool {
    matches!(
        s,
        "automatic" | "static" | "signed" | "unsigned" | "const" | "var" | "void" | "type"
    ) || declaration(s) == Some("signal")
}

fn keyword(s: &str) -> bool {
    matches!(
        s,
        "assign"
            | "begin"
            | "end"
            | "always"
            | "always_ff"
            | "always_comb"
            | "always_latch"
            | "initial"
            | "final"
            | "posedge"
            | "negedge"
            | "if"
            | "else"
            | "case"
            | "casex"
            | "casez"
            | "endcase"
            | "return"
            | "for"
            | "while"
            | "repeat"
            | "forever"
            | "or"
            | "generate"
            | "endgenerate"
            | "default"
            | "unique"
            | "priority"
            | "assert"
            | "property"
            | "cover"
            | "disable"
            | "module"
            | "endmodule"
            | "function"
            | "endfunction"
            | "task"
            | "endtask"
            | "interface"
            | "endinterface"
            | "package"
            | "endpackage"
            | "typedef"
            | "struct"
            | "enum"
            | "import"
            | "export"
    ) || declaration(s).is_some()
        || modifier(s)
}

impl Document {
    pub fn parse(source: String) -> Self {
        let lines = std::iter::once(0)
            .chain(source.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let tokens = lex(&source);
        let mut d = Self {
            lines,
            scope_at: vec![0; tokens.len()],
            tokens,
            source,
            scopes: vec![Scope::default()],
            ..Default::default()
        };
        d.index();
        d
    }

    pub fn text(&self, i: usize) -> &str {
        self.tokens
            .get(i)
            .map_or("", |t| &self.source[t.start..t.end])
    }

    pub fn line(&self, i: usize) -> usize {
        self.lines
            .partition_point(|&offset| offset <= self.tokens[i].start)
            - 1
    }

    pub fn position(&self, byte: usize) -> Value {
        let line = self.lines.partition_point(|&offset| offset <= byte) - 1;
        json!({"line":line,"character":self.source[self.lines[line]..byte].encode_utf16().count()})
    }

    pub fn range(&self, i: usize) -> Value {
        let token = self.tokens[i];
        json!({"start":self.position(token.start),"end":self.position(token.end)})
    }

    pub fn byte_at(&self, line: usize, column: usize) -> Option<usize> {
        let start = *self.lines.get(line)?;
        let end = self
            .lines
            .get(line + 1)
            .copied()
            .unwrap_or(self.source.len());
        let mut units = 0;
        let mut byte = start;
        for c in self.source[start..end].chars() {
            if units >= column {
                break;
            }
            byte += c.len_utf8();
            units += c.len_utf16();
        }
        Some(byte)
    }

    pub fn token_at(&self, line: usize, column: usize) -> Option<usize> {
        let byte = self.byte_at(line, column)?;
        let idx = self
            .tokens
            .partition_point(|t| t.start <= byte)
            .checked_sub(1)?;
        if self.tokens[idx].end < byte {
            return None;
        }
        if self.text(idx) == "`" && idx + 1 < self.tokens.len() {
            return Some(idx + 1);
        }
        if idx > 0
            && self.tokens[idx].start == byte
            && !identifier(self.text(idx))
            && !self.text(idx).starts_with('"')
            && self.tokens[idx - 1].end == byte
            && identifier(self.text(idx - 1))
        {
            return Some(idx - 1);
        }
        Some(idx)
    }

    pub fn local(&self, mut scope: usize, name: &str) -> Option<usize> {
        let name = self.key(name);
        loop {
            let item = &self.scopes[scope];
            if let Some(&decl) = item.symbols.get(name.as_ref()) {
                return Some(decl);
            }
            if scope == 0 {
                return None;
            }
            scope = item.parent;
        }
    }

    pub fn signature(&self, decl: &Decl) -> String {
        if let Some(&ty) = self
            .vhdl
            .as_ref()
            .and_then(|v| v.enumerations.get(&decl.name))
        {
            return format!("{} : {}", self.text(decl.name), self.text(ty));
        }
        if let Some(port) = self.inherited(decl) {
            return port.signature.clone();
        }
        let start = self.tokens[decl.prefix].start;
        let end = self.tokens[decl.end].end;
        if let Some(&colon) = self
            .vhdl
            .as_ref()
            .and_then(|v| v.declarations.get(&decl.name))
        {
            let tail = self.source[self.tokens[colon].start..end]
                .chars()
                .take(180)
                .collect::<String>();
            return format!(
                "{} {}",
                self.text(decl.name),
                tail.split_whitespace().collect::<Vec<_>>().join(" ")
            );
        }
        // Preserve the type but skip prior declarators and their initializers.
        let prefix = &self.source[start..self.tokens[decl.first_name].start];
        let value = &self.source[self.tokens[decl.name].start..end];
        prefix
            .chars()
            .chain(value.chars())
            .take(200)
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(super) fn add(
        &mut self,
        scope: usize,
        kind: &'static str,
        prefix: usize,
        name: usize,
        end: usize,
    ) -> usize {
        let index = self.decls.len();
        let key = self.key(self.text(name)).into_owned();
        self.scopes[scope].symbols.insert(key, index);
        self.decls.push(Decl {
            name,
            kind,
            scope,
            prefix,
            first_name: name,
            end,
            target: None,
        });
        index
    }

    // Skip one balanced expression, tolerating an unfinished editor buffer.
    pub fn after(&self, i: usize) -> usize {
        let open = self.text(i);
        let close = match open {
            "(" => ")",
            "[" => "]",
            "{" => "}",
            _ => return i + 1,
        };
        let mut depth = 1usize;
        for j in i + 1..self.tokens.len() {
            let s = self.text(j);
            if s == open {
                depth += 1;
            } else if s == close {
                depth -= 1;
                if depth == 0 {
                    return j + 1;
                }
            } else if s == ";" {
                return j;
            }
        }
        self.tokens.len()
    }

    fn name_after(&self, mut i: usize) -> usize {
        loop {
            if modifier(self.text(i)) {
                i += 1;
            } else if self.text(i) == "[" {
                i = self.after(i);
            } else {
                return i;
            }
        }
    }

    fn variables(&mut self, scope: usize, start: usize, kind: &'static str) -> usize {
        let mut i = self.name_after(start + 1);
        // User-defined port type (e.g. input bus_t data).
        if identifier(self.text(i)) && identifier(self.text(i + 1)) && !keyword(self.text(i + 1)) {
            i += 1;
        }
        let first = i;
        while identifier(self.text(i)) && !keyword(self.text(i)) {
            let name = i;
            i += 1;
            while self.text(i) == "[" {
                i = self.after(i);
            }
            let mut end = i - 1;
            if self.text(i) == "=" {
                i += 1;
                while !matches!(self.text(i), "" | ";" | "," | ")") {
                    if self.text(i) == "`"
                        && matches!(self.text(i + 1), "endif" | "else" | "ifdef" | "ifndef")
                    {
                        break;
                    }
                    i = self.after(i);
                }
                if kind == "parameter" {
                    end = i - 1;
                }
            }
            let idx = self.add(scope, kind, start, name, end);
            self.decls[idx].first_name = first;
            if self.text(i) != "," || keyword(self.text(i + 1)) {
                break;
            }
            i += 1;
        }
        i.max(start + 1)
    }

    fn instance(&mut self, scope: usize, start: usize) -> Option<usize> {
        let mut i = start + 1;
        if self.text(i) == "#" && self.text(i + 1) == "(" {
            i = self.after(i + 1);
        }
        if !identifier(self.text(i)) || keyword(self.text(i)) {
            return None;
        }
        let name = i;
        i += 1;
        while self.text(i) == "[" {
            i = self.after(i);
        }
        if self.text(i) != "(" {
            return None;
        }
        let end = self.after(i);
        let decl = self.add(scope, "instance", start, name, name);
        self.decls[decl].target = Some(start);
        self.types.insert(start, decl);
        self.instance_ends.insert(start, end);
        let mut depth = 0usize;
        for j in start + 1..end {
            match self.text(j) {
                "(" => depth += 1,
                ")" => depth = depth.saturating_sub(1),
                "." if depth == 1 && identifier(self.text(j + 1)) => {
                    self.connections.insert(j + 1, start);
                }
                _ => {}
            }
        }
        Some(end)
    }

    fn index(&mut self) {
        let mut scope = 0;
        let mut i = 0;
        while i < self.tokens.len() {
            let start = i;
            let s = self.text(i);
            match s {
                "`" if self.text(i + 1) == "include" && self.text(i + 2).starts_with('"') => {
                    self.includes.push(i + 2);
                    i += 3;
                }
                "`" if self.text(i + 1) == "define" && identifier(self.text(i + 2)) => {
                    let line = self.line(i);
                    i += 3;
                    while i < self.tokens.len() && self.line(i) == line {
                        i += 1;
                    }
                    self.add(0, "macro", start, start + 2, i - 1);
                }
                "`" if matches!(self.text(i + 1), "ifdef" | "ifndef" | "elsif" | "undef") => {
                    i += 3;
                }
                "module" | "macromodule" | "interface" | "package" | "function" | "task" => {
                    let kind = match s {
                        "function" => "function",
                        "task" => "task",
                        "interface" => "interface",
                        "package" => "package",
                        _ => "module",
                    };
                    let mut name = self.name_after(i + 1);
                    if identifier(self.text(name + 1)) && !keyword(self.text(name + 1)) {
                        name += 1;
                    }
                    if identifier(self.text(name)) {
                        let decl = self.add(scope, kind, i, name, name);
                        self.scopes.push(Scope {
                            owner: Some(decl),
                            parent: scope,
                            ..Default::default()
                        });
                        scope = self.scopes.len() - 1;
                        i = name + 1;
                    } else {
                        i += 1;
                    }
                }
                "endmodule" | "endfunction" | "endtask" | "endinterface" | "endpackage" => {
                    scope = self.scopes[scope].parent;
                    i += 1;
                }
                "always" | "always_ff"
                    if self.text(i + 1) == "@"
                        && self.text(i + 2) == "("
                        && matches!(self.text(i + 3), "posedge" | "negedge") =>
                {
                    self.edge_starts.push(i);
                    i += 1;
                }
                _ if declaration(s).is_some() => {
                    i = self.variables(scope, i, declaration(s).unwrap());
                }
                _ if identifier(s)
                    && !keyword(s)
                    && (identifier(self.text(i + 1)) || self.text(i + 1) == "#") =>
                {
                    i = self.instance(scope, i).unwrap_or(i + 1);
                }
                _ => i += 1,
            }
            i = i.min(self.tokens.len());
            self.scope_at[start..i].fill(scope);
        }
        for (i, t) in self.tokens.iter().enumerate() {
            let s = &self.source[t.start..t.end];
            if !identifier(s) || keyword(s) {
                continue;
            }
            if let Some(ids) = self.uses.get_mut(s) {
                ids.push(i);
            } else {
                self.uses.insert(s.to_owned(), vec![i]);
            }
        }
    }
}
