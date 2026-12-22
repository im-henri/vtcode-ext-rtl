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

/// One instance. Several can share a type token: `dff a(...), b(...);`.
#[derive(Clone, Copy)]
pub struct Instance {
    pub ty: usize,
    pub decl: usize,
    /// The opening parenthesis of the port list and the token after it closes.
    /// Both are zero in VHDL, whose associations are kept separately.
    pub open: usize,
    pub end: usize,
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
    pub instances: Vec<Instance>,
    /// Name token of a declaration -> its user-defined type.
    pub typed: HashMap<usize, usize>,
    /// Name token of a struct type or variable -> the scope of its fields.
    pub members: HashMap<usize, usize>,
    /// Package names of SystemVerilog imports.
    pub imports: Vec<usize>,
    /// Targets inside `{a, b} = ...` -> the operator token.
    pub concat_writes: HashMap<usize, usize>,
    pub actuals: std::cell::OnceCell<super::explore::Actuals>,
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
            | "endcase"
            | "union"
            | "packed"
            | "virtual"
            | "extern"
            | "modport"
            | "class"
            | "endclass"
            | "endprogram"
    ) || declaration(s).is_some()
        || modifier(s)
}

/// More words that start a statement or name a construct, so they are neither
/// a type nor an instance. Older sources also use them as signal names.
pub(super) fn reserved(s: &str) -> bool {
    keyword(s)
        || matches!(
            s,
            "and"
                | "nand"
                | "nor"
                | "xor"
                | "xnor"
                | "not"
                | "buf"
                | "bufif0"
                | "bufif1"
                | "notif0"
                | "notif1"
                | "nmos"
                | "pmos"
                | "cmos"
                | "tran"
                | "tranif0"
                | "tranif1"
                | "pullup"
                | "pulldown"
                | "bind"
                | "do"
                | "foreach"
                | "fork"
                | "join"
                | "join_any"
                | "join_none"
                | "wait"
                | "inside"
                | "iff"
                | "assume"
                | "restrict"
                | "expect"
                | "sequence"
                | "endsequence"
                | "endproperty"
                | "covergroup"
                | "endgroup"
                | "coverpoint"
                | "clocking"
                | "endclocking"
                | "constraint"
                | "rand"
                | "randc"
                | "local"
                | "protected"
                | "pure"
                | "new"
                | "super"
                | "extends"
                | "implements"
                | "defparam"
                | "deassign"
                | "force"
                | "release"
                | "break"
                | "continue"
                | "event"
                | "program"
                | "checker"
                | "endchecker"
                | "config"
                | "endconfig"
                | "primitive"
                | "endprimitive"
                | "table"
                | "endtable"
                | "specify"
                | "endspecify"
                | "alias"
                | "let"
                | "timeunit"
                | "timeprecision"
                | "supply0"
                | "supply1"
                | "trireg"
                | "global"
                | "strong"
                | "weak"
                | "accept_on"
                | "reject_on"
                | "unique0"
                | "ref"
                | "with"
        )
}

fn port_kind(kind: &str) -> bool {
    matches!(kind, "input" | "output" | "inout")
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
        // `output q; reg [3:0] q;` stays an output.
        if kind == "signal"
            && self.vhdl.is_none()
            && let Some(&port) = self.scopes[scope].symbols.get(&key)
            && port_kind(self.decls[port].kind)
        {
            return port;
        }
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

    fn name_at(&self, i: usize) -> bool {
        identifier(self.text(i)) && !reserved(self.text(i))
    }

    /// `T name`, `pkg::T name`, `T #(...) name`, `bus.master name` and
    /// `T [3:0] name`: the type and name tokens.
    fn typed(&self, i: usize) -> Option<(usize, usize)> {
        if !self.name_at(i) {
            return None;
        }
        let mut ty = i;
        let mut next = i + 1;
        loop {
            if self.text(next) == "#" && self.text(next + 1) == "(" {
                next = self.after(next + 1);
            }
            if self.text(next) == ":" && self.text(next + 1) == ":" && self.name_at(next + 2) {
                ty = next + 2;
                next += 3;
            } else {
                break;
            }
        }
        if self.text(next) == "." && self.name_at(next + 1) {
            next += 2;
        }
        while self.text(next) == "[" {
            next = self.after(next);
        }
        self.name_at(next).then_some((ty, next))
    }

    fn variables(&mut self, scope: usize, start: usize, kind: &'static str) -> usize {
        let first = self.name_after(start + 1);
        // User-defined port type (e.g. input bus_t data).
        let (ty, first) = match self.typed(first) {
            Some((ty, name)) => (Some(ty), name),
            None => (None, first),
        };
        self.declarators(scope, start, first, kind, ty)
            .max(start + 1)
    }

    /// `a, b[3:0] = 1, c` from `first`, declared by the text from `start`.
    fn declarators(
        &mut self,
        scope: usize,
        start: usize,
        first: usize,
        kind: &'static str,
        ty: Option<usize>,
    ) -> usize {
        let mut i = first;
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
            if self.decls[idx].name == name {
                self.decls[idx].first_name = first;
            }
            if let Some(ty) = ty {
                self.typed.insert(name, ty);
            }
            // `input a, bus_t b` starts another type after the comma.
            if self.text(i) != "," || keyword(self.text(i + 1)) || self.typed(i + 1).is_some() {
                break;
            }
            i += 1;
        }
        i
    }

    /// The closing brace of a type's body, which holds semicolons.
    fn body_end(&self, open: usize) -> usize {
        let mut depth = 0usize;
        for i in open..self.tokens.len() {
            match self.text(i) {
                "{" => depth += 1,
                "}" => {
                    depth -= 1;
                    if depth == 0 {
                        return i;
                    }
                }
                "endmodule" | "endpackage" | "endinterface" | "endclass" => return i,
                _ => {}
            }
        }
        self.tokens.len()
    }

    /// An enumeration or structure at `i`, with the names after its body.
    /// Fields get a scope of their own: `valid` of a struct is no net.
    fn aggregate(
        &mut self,
        scope: usize,
        start: usize,
        mut i: usize,
        kind: &'static str,
        inner: &mut Vec<(usize, usize, usize)>,
    ) -> usize {
        let enumeration = self.text(i) == "enum";
        while !matches!(self.text(i), "" | "{" | ";") {
            i += 1;
        }
        if self.text(i) != "{" {
            return i;
        }
        let end = self.body_end(i);
        let mut fields = None;
        if enumeration {
            let mut j = i + 1;
            while j < end {
                if identifier(self.text(j)) {
                    let name = j;
                    while j < end && self.text(j) != "," {
                        j = self.after(j).max(j + 1);
                    }
                    let last = j.min(end) - 1;
                    self.add(scope, "enum", name, name, last);
                }
                j += 1;
            }
        } else {
            self.scopes.push(Scope {
                parent: scope,
                ..Default::default()
            });
            let body = self.scopes.len() - 1;
            fields = Some(body);
            inner.push((i + 1, end, body));
            let mut j = i + 1;
            while j < end {
                let s = self.text(j);
                let next = if matches!(s, "struct" | "union" | "enum") {
                    self.aggregate(body, j, j, "field", inner)
                } else if declaration(s).is_some() || modifier(s) {
                    self.variables(body, j, "field")
                } else if let Some((ty, name)) = self.typed(j) {
                    self.declarators(body, j, name, "field", Some(ty))
                } else {
                    j + 1
                };
                j = next.max(j + 1);
            }
        }
        if end >= self.tokens.len() || self.text(end) != "}" {
            return end;
        }
        let first = self.name_after(end + 1);
        let known = self.decls.len();
        let after = self.declarators(scope, start, first, kind, None);
        for decl in known..self.decls.len() {
            let name = self.decls[decl].name;
            if let Some(body) = fields {
                self.members.insert(name, body);
                if decl == known {
                    self.scopes[body].owner = Some(decl);
                }
            }
        }
        after.max(end + 1)
    }

    fn instance(&mut self, scope: usize, start: usize) -> Option<usize> {
        let mut i = start + 1;
        if self.text(i) == "#" {
            i = if self.text(i + 1) == "(" {
                self.after(i + 1)
            } else {
                i + 2
            };
        }
        let mut result = None;
        loop {
            if !self.name_at(i) {
                break;
            }
            let name = i;
            i += 1;
            while self.text(i) == "[" {
                i = self.after(i);
            }
            if self.text(i) != "(" {
                break;
            }
            let open = i;
            let end = self.after(open);
            let decl = self.add(scope, "instance", start, name, name);
            self.decls[decl].target = Some(start);
            let from = if result.is_none() {
                self.types.insert(start, decl);
                self.instance_ends.insert(start, end);
                start + 1
            } else {
                open
            };
            self.instances.push(Instance {
                ty: start,
                decl,
                open,
                end,
            });
            let mut depth = 0usize;
            for j in from..end {
                match self.text(j) {
                    "(" => depth += 1,
                    ")" => depth = depth.saturating_sub(1),
                    "." if depth == 1
                        && identifier(self.text(j + 1))
                        // Not the member in `(bus.data, clk)`.
                        && !(self.tokens[j - 1].end == self.tokens[j].start
                            && (identifier(self.text(j - 1)) || self.text(j - 1) == "]")) =>
                    {
                        self.connections.insert(j + 1, start);
                    }
                    _ => {}
                }
            }
            result = Some(end);
            if self.text(end) != "," {
                break;
            }
            i = end + 1;
        }
        result
    }

    /// Leave the innermost open unit of this kind. A missing `endfunction`
    /// must not swallow the rest of the file.
    fn leave(&self, scope: usize, kinds: &[&str]) -> usize {
        let mut at = scope;
        while at != 0 {
            let owner = self.scopes[at].owner;
            if owner.is_some_and(|d| kinds.contains(&self.decls[d].kind)) {
                return self.scopes[at].parent;
            }
            at = self.scopes[at].parent;
        }
        scope
    }

    fn until(&self, mut i: usize, stop: &str) -> usize {
        while i < self.tokens.len() && self.text(i) != stop {
            i += 1;
        }
        i
    }

    /// Whether a declaration or statement can begin at `i`.
    fn fresh(&self, i: usize) -> bool {
        i == 0
            || matches!(
                self.text(i - 1),
                ";" | "(" | "," | ")" | "}" | "begin" | "end" | "else" | "generate"
                    | "endgenerate" | "endcase" | "endfunction" | "endtask" | "endmodule"
                    | "endclass" | "endpackage" | "endinterface" | "endif" | "const" | "static"
                    | "automatic" | "rand" | "randc" | "local" | "protected" | "virtual" | "var"
                    | "interface" | "ref"
            )
            || self.text(i - 1).starts_with('"')
            // `begin : name` and `ifdef NAME.
            || i >= 3 && matches!(self.text(i - 2), ":") && identifier(self.text(i - 1))
            || i >= 3 && matches!(self.text(i - 2), "ifdef" | "ifndef" | "elsif")
    }

    fn index(&mut self) {
        let mut scope = 0;
        let mut i = 0;
        // The port list of the module being declared, and the direction that
        // ports without one inherit.
        let mut header = 0;
        let mut direction = None;
        let mut prototype = false;
        let mut inner = Vec::new();
        while i < self.tokens.len() {
            let start = i;
            let s = self.text(i);
            match s {
                "`" if self.text(i + 1) == "include" && self.text(i + 2).starts_with('"') => {
                    self.includes.push(i + 2);
                    i += 3;
                }
                "`" if self.text(i + 1) == "define" && identifier(self.text(i + 2)) => {
                    let mut line = self.line(i);
                    i += 3;
                    while i < self.tokens.len() && self.line(i) <= line {
                        // A backslash continues the macro on the next line.
                        if self.text(i) == "\\" {
                            line = self.line(i) + 1;
                        }
                        i += 1;
                    }
                    self.add(0, "macro", start, start + 2, i - 1);
                }
                "`" if matches!(self.text(i + 1), "ifdef" | "ifndef" | "elsif" | "undef") => {
                    i += 3;
                }
                "begin" | "end" | "fork" | "join" | "endmodule" | "endfunction" | "endtask"
                | "endinterface" | "endpackage" | "endclass" | "endprogram" => {
                    scope = match s {
                        "endmodule" => self.leave(scope, &["module"]),
                        "endprogram" => self.leave(scope, &["module"]),
                        "endfunction" => self.leave(scope, &["function"]),
                        "endtask" => self.leave(scope, &["task"]),
                        "endinterface" => self.leave(scope, &["interface"]),
                        "endpackage" => self.leave(scope, &["package"]),
                        "endclass" => self.leave(scope, &["class"]),
                        _ => scope,
                    };
                    i += 1;
                    if self.text(i) == ":" && identifier(self.text(i + 1)) {
                        i += 2;
                    }
                }
                "extern" | "pure" if self.fresh(i) => {
                    prototype = true;
                    i += 1;
                }
                "import" if self.text(i + 1).starts_with('"') => {
                    // A foreign function has no body.
                    let end = self.until(i, ";");
                    let open = (i..end).find(|&j| self.text(j) == "(").unwrap_or(end);
                    if open > i + 2 && identifier(self.text(open - 1)) {
                        self.add(scope, "function", i, open - 1, end.max(1) - 1);
                    }
                    i = end;
                }
                "import" => {
                    i += 1;
                    while !matches!(self.text(i), "" | ";" | "(" | "#") {
                        if identifier(self.text(i))
                            && self.text(i + 1) == ":"
                            && self.text(i + 2) == ":"
                        {
                            self.imports.push(i);
                            i += 3;
                        }
                        i += 1;
                    }
                }
                "export" => i = self.until(i, ";"),
                "modport" => {
                    if identifier(self.text(i + 1)) {
                        self.add(scope, "modport", i, i + 1, i + 1);
                    }
                    i = self.until(i, ";");
                }
                "clocking" if self.text(i + 2) != ";" => i = self.until(i, "endclocking"),
                "covergroup" => i = self.until(i, "endgroup"),
                "typedef" => {
                    let mut j = i + 1;
                    if matches!(self.text(j), "enum" | "struct" | "union") {
                        i = self.aggregate(scope, i, j, "type", &mut inner);
                    } else {
                        let end = self.until(j, ";");
                        if matches!(self.text(j), "class" | "interface") {
                            j += 1;
                        }
                        j = self.name_after(j);
                        let (ty, name) = match self.typed(j) {
                            Some((ty, name)) => (Some(ty), name),
                            None => (None, j),
                        };
                        if name < end && identifier(self.text(name)) {
                            self.declarators(scope, i, name, "type", ty);
                        }
                        i = end;
                    }
                }
                "enum" | "struct" | "union" => {
                    i = self.aggregate(scope, i, i, "signal", &mut inner);
                }
                "module" | "macromodule" | "interface" | "package" | "function" | "task"
                | "class" | "program"
                    if !(s == "interface" && i > 0 && self.text(i - 1) == "virtual")
                        && (s != "program" || self.fresh(i)) =>
                {
                    let kind = match s {
                        "function" => "function",
                        "task" => "task",
                        "interface" => "interface",
                        "package" => "package",
                        "class" => "class",
                        _ => "module",
                    };
                    // `function automatic pkg::type_t [3:0] name (`.
                    let name = if matches!(kind, "function" | "task") {
                        let end = (i + 1..self.tokens.len())
                            .take(64)
                            .find(|&j| matches!(self.text(j), "(" | ";"));
                        end.map_or(i + 1, |j| j - 1)
                    } else {
                        self.name_after(i + 1)
                    };
                    if identifier(self.text(name)) && !keyword(self.text(name)) {
                        // Units do not nest. Conditional headers would.
                        if matches!(kind, "module" | "package") {
                            scope = 0;
                        }
                        let decl = self.add(scope, kind, i, name, name);
                        if prototype {
                            i = self.until(name, ";");
                        } else {
                            self.scopes.push(Scope {
                                owner: Some(decl),
                                parent: scope,
                                ..Default::default()
                            });
                            scope = self.scopes.len() - 1;
                            i = name + 1;
                            direction = None;
                            // Ports end at the first semicolon.
                            header = self.until(i, ";");
                        }
                    } else {
                        i += 1;
                    }
                    prototype = false;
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
                    let kind = declaration(s).unwrap();
                    if port_kind(kind) {
                        direction = Some(kind);
                    }
                    // `output enum logic {A} x` names its type in place.
                    let body = self.name_after(i + 1);
                    if matches!(self.text(body), "enum" | "struct" | "union") {
                        i = self.aggregate(scope, i, body, kind, &mut inner);
                    } else {
                        i = self.variables(scope, i, kind);
                    }
                }
                _ if self.name_at(i) && (i == 0 || self.text(i - 1) != ".") => {
                    let direct = identifier(self.text(i + 1)) || self.text(i + 1) == "#";
                    let label = i >= 2 && self.text(i - 1) == ":" && self.text(i - 2) != "end";
                    let found = if direct && !(label && self.text(i + 1) != "#") {
                        self.instance(scope, i)
                    } else {
                        None
                    };
                    i = found
                        .or_else(|| {
                            let (ty, name) = self.typed(i)?;
                            if !self.fresh(i)
                                || !matches!(self.text(name + 1), ";" | "," | "=" | "[" | ")")
                            {
                                return None;
                            }
                            let kind = if i < header {
                                let bus = self.text(ty + 1) == ".";
                                direction.filter(|_| !bus).unwrap_or("inout")
                            } else {
                                "signal"
                            };
                            Some(self.declarators(scope, i, name, kind, Some(ty)))
                        })
                        .unwrap_or(i + 1);
                }
                _ => i += 1,
            }
            i = i.max(start + 1).min(self.tokens.len());
            self.scope_at[start..i].fill(scope);
        }
        for (start, end, scope) in inner {
            self.scope_at[start..end].fill(scope);
        }
        self.find_concat_writes();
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

    /// `{carry, sum} = a + b` writes both names.
    fn find_concat_writes(&mut self) {
        let mut i = 0;
        while i < self.tokens.len() {
            if self.text(i) != "{" || !(self.statement(i) || self.text(i - 1) == "assign") {
                i += 1;
                continue;
            }
            let end = self.after(i);
            if let Some(op) = self.operator(end) {
                let mut j = i + 1;
                while j < end {
                    if self.text(j) == "[" {
                        j = self.after(j);
                        continue;
                    }
                    if identifier(self.text(j)) && self.text(j - 1) != "." {
                        self.concat_writes.insert(j, op);
                    }
                    j += 1;
                }
            }
            i = end.max(i + 1);
        }
    }

    /// An assignment operator at `i`. `<=` is one only in a statement.
    fn operator(&self, i: usize) -> Option<usize> {
        let joined = |a: usize, b: usize| {
            self.tokens
                .get(a)
                .zip(self.tokens.get(b))
                .is_some_and(|(a, b)| a.end == b.start)
        };
        let next = self.text(i + 1);
        match self.text(i) {
            "=" => next != "=",
            "+" | "-" if next == self.text(i) => {
                joined(i, i + 1) && matches!(self.text(i + 2), ";" | ")")
            }
            "+" | "-" | "&" | "|" | "^" | "*" | "/" | "%" => next == "=" && joined(i, i + 1),
            "<" if next == "=" => true,
            "<" | ">" if next == self.text(i) => {
                let last = if self.text(i + 2) == next {
                    i + 3
                } else {
                    i + 2
                };
                self.text(last) == "=" && self.text(last + 1) != "="
            }
            _ => false,
        }
        .then_some(i)
    }

    /// Whether a statement begins at `i`, not an operand of an expression.
    fn statement(&self, i: usize) -> bool {
        if i == 0 {
            return true;
        }
        match self.text(i - 1) {
            ";" | "begin" | "end" | "else" | ")" | "endcase" | "fork" | "always_comb"
            | "always_latch" | "always" | "initial" | "final" | "do" | "forever" | "endif" => true,
            "*" => i >= 2 && self.text(i - 2) == "@",
            // A case label, unlike the last part of `a ? b : c <= d`.
            ":" => {
                (i.saturating_sub(48)..i - 1)
                    .rev()
                    .map(|j| self.text(j))
                    .find(|s| {
                        matches!(
                            *s,
                            ";" | "begin" | "end" | "?" | "case" | "casez" | "inside"
                        )
                    })
                    != Some("?")
            }
            previous => {
                i >= 3
                    && (self.text(i - 2) == ":" && matches!(self.text(i - 3), "begin" | "fork")
                        || self.text(i - 2) == ":" && self.text(i - 3) == "end"
                        || matches!(self.text(i - 2), "ifdef" | "ifndef" | "elsif"))
                    || i >= 2 && self.text(i - 2) == "#" && !identifier(previous)
            }
        }
    }

    /// The operator that assigns to the name at `i`, also through a member
    /// or select (`req.data[3] <= x`) or a concatenation.
    pub fn assign_op(&self, i: usize) -> Option<usize> {
        let base = self.base(i);
        if let Some(&op) = self.concat_writes.get(&base) {
            return Some(op);
        }
        let op = self.operator(self.chain_end(i))?;
        if self.text(op) == "<" && self.text(op + 1) == "=" && !self.statement(base) {
            return None;
        }
        Some(op)
    }

    /// The end of `a.b[1].c` that starts at `i`.
    pub fn chain_end(&self, i: usize) -> usize {
        let mut next = i + 1;
        loop {
            if self.text(next) == "[" {
                next = self.after(next);
            } else if self.text(next) == "." && identifier(self.text(next + 1)) {
                next += 2;
            } else {
                return next;
            }
        }
    }

    /// The first name of `a.b[1].c` for any name in it.
    pub fn base(&self, mut i: usize) -> usize {
        while let Some(p) = self.before_member(i) {
            i = p;
        }
        i
    }

    /// `a` for the `b` of `a.b` or `a[1].b`.
    pub fn before_member(&self, i: usize) -> Option<usize> {
        if i < 2 || self.text(i - 1) != "." {
            return None;
        }
        let mut p = i - 2;
        while self.text(p) == "]" {
            let mut depth = 0usize;
            loop {
                match self.text(p) {
                    "]" => depth += 1,
                    "[" => depth -= 1,
                    ";" => return None,
                    _ => {}
                }
                p = p.checked_sub(1)?;
                if depth == 0 {
                    break;
                }
            }
        }
        identifier(self.text(p)).then_some(p)
    }
}
