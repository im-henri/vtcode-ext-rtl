//! Follow literal packed selects. All offsets are from the rightmost (least
//! significant) bound, including connections between ascending and descending
//! declarations. Never enumerate the individual bits of a wide vector.
use super::*;
use trace::group;
use views::{copy, finish, jump, row};
use vtcode_extension_api::language::Row;

#[derive(Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, Debug)]
pub(super) struct Span(u32, u32);

impl Span {
    pub(super) fn lo(self) -> u32 {
        self.0.min(self.1)
    }
    fn hi(self) -> u32 {
        self.0.max(self.1)
    }
    pub(super) fn len(self) -> u64 {
        u64::from(self.0.abs_diff(self.1)) + 1
    }
    fn contains(self, other: Self) -> bool {
        self.lo() <= other.lo() && self.hi() >= other.hi()
    }
    pub(super) fn intersection(self, other: Self) -> Option<Self> {
        let lo = self.lo().max(other.lo());
        let hi = self.hi().min(other.hi());
        if lo > hi {
            None
        } else if self.0 < self.1 {
            Some(Self(lo, hi))
        } else {
            Some(Self(hi, lo))
        }
    }
    pub(super) fn overlaps(self, other: Self) -> bool {
        self.lo() <= other.hi() && other.lo() <= self.hi()
    }
    pub(super) fn valid(self, slice: Self) -> bool {
        self.contains(slice) && (slice.0 == slice.1 || (self.0 < self.1) == (slice.0 < slice.1))
    }
    pub(super) fn label_for(self, d: &Document) -> String {
        if d.vhdl.is_none() {
            return self.label();
        }
        if self.0 == self.1 {
            format!("({})", self.0)
        } else {
            format!(
                "({} {} {})",
                self.0,
                if self.0 > self.1 { "downto" } else { "to" },
                self.1
            )
        }
    }
    pub(super) fn label(self) -> String {
        if self.0 == self.1 {
            format!("[{}]", self.0)
        } else {
            format!("[{}:{}]", self.0, self.1)
        }
    }
    // A validated slice in the child's numbering becomes a parent slice.
    pub(super) fn remap(self, slice: Self, to: Self) -> Option<Self> {
        if self.len() != to.len() || !self.valid(slice) {
            return None;
        }
        let bit = |b: u32| {
            let offset = self.1.abs_diff(b);
            if to.0 < to.1 {
                to.1 - offset
            } else {
                to.1 + offset
            }
        };
        Some(Self(bit(slice.0), bit(slice.1)))
    }
}

fn decimal(s: &str) -> Option<u32> {
    if !s.as_bytes().first()?.is_ascii_digit() {
        return None;
    }
    if s.contains('_') {
        s.replace('_', "").parse().ok()
    } else {
        s.parse().ok()
    }
}

impl Document {
    pub(super) fn select_open(&self, i: usize) -> bool {
        self.text(i) == if self.vhdl.is_some() { "(" } else { "[" }
    }
    // Return the span and the token immediately after the brackets.
    pub(super) fn select(&self, name: usize) -> Option<(Span, usize)> {
        if !self.select_open(name + 1) {
            return None;
        }
        let a = decimal(self.text(name + 2))?;
        if self.vhdl.is_some() {
            let op = self.text(name + 3);
            return if op == ")" {
                Some((Span(a, a), name + 4))
            } else if (op.eq_ignore_ascii_case("downto") || op.eq_ignore_ascii_case("to"))
                && self.text(name + 5) == ")"
            {
                Some((Span(a, decimal(self.text(name + 4))?), name + 6))
            } else {
                None
            };
        }
        match self.text(name + 3) {
            "]" => Some((Span(a, a), name + 4)),
            ":" if self.text(name + 5) == "]" => {
                Some((Span(a, decimal(self.text(name + 4))?), name + 6))
            }
            _ => None,
        }
    }

    pub(super) fn packed(&self, d: &Decl) -> Option<Span> {
        if !matches!(d.kind, "input" | "output" | "inout" | "signal")
            || self.text(d.name + 1) == "["
        {
            return None;
        }
        if let Some(port) = self.inherited(d) {
            return port.span;
        }
        if let Some(v) = &self.vhdl {
            let mut ty = *v.declarations.get(&d.name)? + 1;
            if matches!(
                self.text(ty).to_ascii_lowercase().as_str(),
                "in" | "out" | "inout" | "buffer" | "linkage"
            ) {
                ty += 1;
            }
            while self.text(ty + 1) == "." {
                ty += 2;
            }
            return match self.text(ty).to_ascii_lowercase().as_str() {
                "std_logic" | "std_ulogic" | "bit" | "boolean" => Some(Span(0, 0)),
                "std_logic_vector" | "std_ulogic_vector" | "bit_vector" | "signed" | "unsigned" => {
                    self.select(ty).map(|p| p.0)
                }
                _ => None,
            };
        }
        let mut i = d.prefix;
        while i < d.first_name
            && matches!(
                self.text(i),
                "input"
                    | "output"
                    | "inout"
                    | "wire"
                    | "logic"
                    | "reg"
                    | "bit"
                    | "signed"
                    | "unsigned"
                    | "var"
            )
        {
            i += 1;
        }
        if i == d.first_name {
            return Some(Span(0, 0));
        }
        if i + 5 != d.first_name || self.text(i + 2) != ":" {
            return None;
        }
        self.select(i.checked_sub(1)?).map(|p| p.0)
    }

    pub(super) fn selected(&self, i: usize) -> Option<(&Decl, Span, Span)> {
        let (part, end) = self.select(i)?;
        if self.select_open(end) || (i > 0 && self.text(i - 1) == ".") {
            return None;
        }
        let d = &self.decls[self.local(self.scope_at[i], self.text(i))?];
        if d.name == i && self.inherited(d).is_none() {
            return None;
        }
        Some((d, self.packed(d)?, part))
    }

    pub(super) fn binding_width(&self, port: usize) -> Option<u64> {
        if let Some(net) = self.simple_net(port) {
            return Some(self.packed(net)?.len());
        }
        let (name, end) = self.association(port)?;
        if end == name + 1 {
            let literal = self.text(name);
            if self.vhdl.is_some() {
                if literal.len() == 3 && literal.starts_with('\'') && literal.ends_with('\'') {
                    return Some(1);
                }
                let data = literal.strip_prefix('"')?.strip_suffix('"')?;
                if !data.is_empty()
                    && data.bytes().all(|c| {
                        matches!(
                            c.to_ascii_uppercase(),
                            b'0' | b'1' | b'U' | b'X' | b'Z' | b'W' | b'L' | b'H' | b'-'
                        )
                    })
                {
                    return Some(data.len() as u64);
                }
            } else if let Some((size, digits)) = literal.split_once('\'') {
                let digits = digits.trim_start_matches(['s', 'S']);
                if digits.len() > 1 && digits.starts_with(['b', 'B', 'o', 'O', 'd', 'D', 'h', 'H'])
                {
                    return decimal(size).filter(|&w| w > 0).map(u64::from);
                }
            }
            return None;
        }
        if self.select(name)?.1 != end {
            return None;
        }
        let (_, whole, part) = self.selected(name)?;
        whole.valid(part).then(|| part.len())
    }

    pub(super) fn select_warnings(&self, uri: &str) -> Vec<Row> {
        let mut items = Vec::new();
        for i in 1..self.tokens.len() {
            if !self.select_open(i) {
                continue;
            }
            let name = i - 1;
            if let Some((decl, whole, part)) = self.selected(name)
                && !whole.valid(part)
            {
                let mut r = row(
                    "warning",
                    format!("{}{}", self.text(name), part.label_for(self)),
                    format!("in {}", whole.label_for(self)),
                    Some(location(uri, self, name)),
                );
                r.actions
                    .push(jump("Go to declaration", location(uri, self, decl.name)));
                items.push(r);
                if items.len() == 256 {
                    break;
                }
            }
        }
        items
    }

    // Keep the first source line of each logical comment, even when a long
    // generated list continues over several physical lines.
    pub(super) fn notes(&self, i: usize) -> Vec<(usize, String)> {
        let start = self.line(i);
        let mut lines = Vec::new();
        for l in (start.saturating_sub(12)..start).rev() {
            let Some(comment) = self.source[self.lines[l]..self.lines[l + 1]]
                .trim()
                .strip_prefix(if self.vhdl.is_some() { "--" } else { "//" })
                .filter(|s| !s.trim().is_empty())
            else {
                break;
            };
            lines.push((l, comment));
        }
        let mut notes = Vec::<(usize, String)>::new();
        for (number, line) in lines.into_iter().rev() {
            let continuation = line.starts_with("  ") || line.starts_with('\t');
            let text = line
                .chars()
                .take(180)
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if continuation && let Some((_, prev)) = notes.last_mut() {
                let room = 180usize.saturating_sub(prev.chars().count() + 1);
                if room > 0 {
                    prev.push(' ');
                    prev.extend(text.chars().take(room));
                }
            } else if notes.len() < 4 {
                notes.push((number, text));
            }
        }
        notes
    }

    pub(super) fn note_location(&self, uri: &str, line: usize) -> Value {
        let src = &self.source[self.lines[line]..self.lines[line + 1]];
        // Both "--" and "//" occupy two bytes.
        let text = src.trim_start()[2..].trim_start();
        let start = self.lines[line + 1] - text.len();
        let heading = text.split_once(':').map_or_else(
            || text.split_whitespace().next().unwrap_or_default(),
            |(name, _)| name,
        );
        let end = start + heading.chars().take(40).map(char::len_utf8).sum::<usize>();
        json!({"uri":uri,"range":{"start":self.position(start),"end":self.position(end)}})
    }

    fn rhs_end(&self, start: usize) -> usize {
        let limit = self.tokens.len().min(start + 2048);
        let mut depth = 0usize;
        for i in start..limit {
            match self.text(i) {
                ";" | "end" | "endmodule" => return i,
                "," if depth == 0 => return i,
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        limit
    }
}

#[derive(Clone, Copy)]
struct Driver<'a> {
    signal: Symbol<'a>,
    lhs: usize,
    rhs: usize,
    bits: Span,
    via: Option<usize>,
}

impl Driver<'_> {
    fn loc(self) -> Value {
        location(self.signal.uri, self.signal.doc, self.lhs)
    }
    fn label(self) -> String {
        let suffix = self
            .signal
            .doc
            .select(self.lhs)
            .map(|s| s.0.label_for(self.signal.doc))
            .unwrap_or_default();
        format!("{}{suffix}", self.signal.name())
    }
    fn expression(self) -> String {
        let d = self.signal.doc;
        let end = d.rhs_end(self.rhs);
        if end <= self.rhs {
            return String::new();
        }
        d.source[d.tokens[self.rhs].start..d.tokens[end - 1].end]
            .chars()
            .take(180)
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }
    fn entry(self, label: String, copy_limit: usize) -> Row {
        let d = self.signal.doc;
        let mut r = row(
            "write",
            label,
            format!("L{}", d.line(self.lhs) + 1),
            Some(self.loc()),
        );
        let end = d.rhs_end(self.rhs);
        if end > self.rhs && matches!(d.text(end), ";" | ",") {
            let expr = &d.source[d.tokens[self.rhs].start..d.tokens[end - 1].end];
            if expr.len() <= copy_limit {
                r.actions.push(copy("driver expression", expr.into()));
            }
        }
        r
    }

    fn focused(self, parent: Symbol<'_>) -> Row {
        let mut r = self.entry(self.label(), 4096);
        if let Some(i) = self.via {
            r.actions.push(jump(
                "Go to instance wiring",
                location(parent.uri, parent.doc, i),
            ));
        }
        r.actions
            .push(jump("Go to declaration", self.signal.location()));
        r
    }
}

struct Lens<'a> {
    signal: Symbol<'a>,
    whole: Span,
    part: Span,
    drivers: Vec<Driver<'a>>,
    uncertain: bool,
    budget: usize,
}

impl<'a> Lens<'a> {
    fn new(signal: Symbol<'a>, whole: Span, part: Span) -> Self {
        Self {
            signal,
            whole,
            part,
            drivers: Vec::new(),
            uncertain: false,
            budget: 24_000,
        }
    }
    fn scan(
        &mut self,
        n: &'a Navigator,
        s: Symbol<'a>,
        bus: Span,
        target: Span,
        via: Option<usize>,
    ) {
        let d = s.doc;
        for &i in d.hits(s.name()).into_iter().flatten() {
            if self.drivers.len() >= 512 || self.budget == 0 {
                self.uncertain = true;
                return;
            }
            self.budget -= 1;
            if !d
                .local(d.scope_at[i], s.name())
                .is_some_and(|idx| std::ptr::eq(&d.decls[idx], s.decl))
            {
                continue;
            }
            let implicit = d.implicit_net(i).is_some();
            if (d.connections.contains_key(&i) || (i > 0 && d.text(i - 1) == ".")) && !implicit {
                continue;
            }
            let (part, op) = if d.select_open(i + 1) {
                let Some(sel) = d.select(i) else {
                    if d.assignment(i) {
                        self.uncertain = true;
                    }
                    continue;
                };
                sel
            } else {
                (bus, i + 1)
            };
            let Some(bits) = bus.remap(part, target) else {
                continue;
            };
            if !bits.overlaps(self.part) {
                continue;
            }
            if d.assignment(i) {
                self.drivers.push(Driver {
                    signal: s,
                    lhs: i,
                    rhs: op + if d.text(op) == "=" { 1 } else { 2 },
                    bits,
                    via,
                });
                continue;
            }
            // Only simple whole-net and literal-select port bindings have
            // an unambiguous bit mapping. Resolve one module boundary.
            let port = if implicit {
                i
            } else if i >= 2 && d.association(i - 2) == Some((i, op)) {
                i - 2
            } else {
                continue;
            };
            let Some(peer) = n.resolve(s.uri, d, port) else {
                self.uncertain = true;
                continue;
            };
            match peer.decl.kind {
                "output" if via.is_none() => {
                    if let Some(child) =
                        peer.doc.packed(peer.decl).filter(|b| b.len() == bits.len())
                    {
                        self.scan(n, peer, child, bits, Some(i));
                    } else {
                        self.uncertain = true;
                    }
                }
                "output" | "inout" => self.uncertain = true,
                _ => {}
            }
        }
    }
    fn exact(&self) -> Option<Driver<'a>> {
        match self.drivers.as_slice() {
            [d] if !self.uncertain && d.bits.contains(self.part) => Some(*d),
            _ => None,
        }
    }
    fn name(&self) -> String {
        format!(
            "{}{}",
            self.signal.name(),
            self.part.label_for(self.signal.doc)
        )
    }
    fn hover(&self, n: &Navigator, i: usize) -> Value {
        let s = self.signal;
        let mut hover = n.symbol_hover(s.uri, s.doc, i, s);
        let mut extra = Vec::new();
        if !self.whole.valid(self.part) {
            extra.push((
                "warning",
                format!(
                    "Invalid select {} for {}",
                    self.part.label_for(self.signal.doc),
                    self.whole.label_for(self.signal.doc)
                ),
            ));
        } else {
            extra.push((
                "number",
                format!(
                    "{} · {} of {} bits",
                    self.name(),
                    self.part.len(),
                    self.whole.len()
                ),
            ));
            if let Some(hit) = self.exact() {
                if !std::ptr::eq(hit.signal.decl, s.decl) {
                    hit.signal.clock_hover(&mut hover);
                }
                let doc = hit.signal.doc;
                extra.push((
                    "write",
                    format!(
                        "{} · {}:{}",
                        hit.label(),
                        filename(hit.signal.uri),
                        doc.line(hit.lhs) + 1
                    ),
                ));
                for (_, note) in doc.notes(hit.lhs) {
                    extra.push(("reference", note));
                }
                extra.push(("code", hit.expression()));
            } else if !self.drivers.is_empty() || self.uncertain {
                extra.push((
                    "info",
                    format!(
                        "{} matching writes · see Drivers & loads",
                        self.drivers.len()
                    ),
                ));
            }
        }
        let mut text = hover["contents"]["value"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        for (index, (kind, label)) in extra.into_iter().enumerate() {
            text.push('\n');
            text.push_str(&label);
            hover["vtcodeRows"]
                .as_array_mut()
                .unwrap()
                .insert(index + 1, json!({"kind":kind,"label":label}));
        }
        hover["contents"]["value"] = json!(text);
        hover
    }

    // A reference on the index is narrower than one on the bus name.
    // Include whole-net uses, overlapping selects and directly mapped writes.
    fn occurrences(&self) -> impl Iterator<Item = (usize, Span, usize)> {
        let s = self.signal;
        let d = s.doc;
        d.hits(s.name())
            .into_iter()
            .flatten()
            .take(24_000)
            .filter_map(move |&i| {
                if !d
                    .local(d.scope_at[i], s.name())
                    .is_some_and(|idx| std::ptr::eq(&d.decls[idx], s.decl))
                    || ((d.connections.contains_key(&i) || (i > 0 && d.text(i - 1) == "."))
                        && d.implicit_net(i).is_none())
                {
                    return None;
                }
                let (span, end) = if d.select_open(i + 1) {
                    d.select(i)?
                } else {
                    (self.whole, i + 1)
                };
                self.part.overlaps(span).then_some((i, span, end))
            })
    }

    fn references(&self, highlights: bool, include_decl: bool) -> Value {
        let s = self.signal;
        let mut refs = Vec::new();
        if !highlights {
            for hit in &self.drivers {
                if hit.via.is_some() && (include_decl || hit.lhs != hit.signal.decl.name) {
                    refs.push(hit.loc());
                }
            }
        }
        for (i, _, end) in self.occurrences() {
            if i == s.decl.name && !include_decl {
                continue;
            }
            let mut range = s.doc.range(i);
            if end > i + 1 {
                range["end"] = s.doc.position(s.doc.tokens[end - 1].end);
            }
            refs.push(if highlights {
                json!({"range":range})
            } else {
                json!({"uri":s.uri,"range":range})
            });
            if refs.len() >= 4096 {
                break;
            }
        }
        Value::Array(refs)
    }

    fn rows(&self, n: &Navigator, view: &str) -> Value {
        let s = self.signal;
        let mut title = row(
            "focus",
            self.name(),
            format!("{} of {} bits", self.part.len(), self.whole.len()),
            Some(s.location()),
        );
        title.actions.push(copy("select", self.name()));
        s.actions(&mut title);
        if let Some(hit) = self.exact() {
            title.actions.insert(0, jump("Go to driver", hit.loc()));
        }
        let mut rows = vec![title];
        if !self.whole.valid(self.part) {
            rows.push(row(
                "warning",
                format!("Invalid for {}", self.whole.label_for(self.signal.doc)),
                "declaration",
                Some(s.location()),
            ));
            return finish(rows);
        }
        let mut sources = Vec::new();
        let mut notes = Vec::new();
        let mut writes = Vec::new();
        let mut seen = HashSet::new();
        for &hit in self.drivers.iter().take(64) {
            let d = hit.signal.doc;
            let mut driver = hit.focused(s);
            if self.drivers.len() == 1 && driver.label == rows[0].label {
                driver.label = format!("Driver · {}", filename(hit.signal.uri));
            }
            writes.push(driver);
            if self.drivers.len() == 1 {
                for (line, note) in d.notes(hit.lhs) {
                    let mut r = row(
                        "reference",
                        &note,
                        "",
                        Some(d.note_location(hit.signal.uri, line)),
                    );
                    r.actions.push(copy("comment", note));
                    notes.push(r);
                }
                let expression = hit.expression();
                if !expression.is_empty() {
                    writes.push(row(
                        "code",
                        expression,
                        "",
                        Some(location(hit.signal.uri, d, hit.rhs)),
                    ));
                }
            }
            if view == "flow" {
                for j in hit.rhs..d.rhs_end(hit.rhs) {
                    if sources.len() >= 64 {
                        break;
                    }
                    if syntax::identifier(d.text(j))
                        && let Some(src) = d.local(d.scope_at[j], d.text(j))
                    {
                        let select = d.select(j).map(|p| p.0);
                        if !seen.insert((hit.signal.uri, src, select)) {
                            continue;
                        }
                        let decl = &d.decls[src];
                        let mut r = row(
                            "upstream",
                            format!(
                                "{}{}",
                                d.text(j),
                                select.map(Span::label).unwrap_or_default()
                            ),
                            decl.kind,
                            Some(location(hit.signal.uri, d, decl.name)),
                        );
                        r.actions
                            .push(jump("Go to expression", location(hit.signal.uri, d, j)));
                        sources.push(r);
                    }
                }
            }
        }
        if self.drivers.len() == 1 {
            rows.extend(writes);
        } else {
            group(&mut rows, "Matching writes", writes);
        }
        if self.uncertain || self.drivers.len() > 64 {
            rows.push(row("info", "Partial driver list", "", None));
        } else if self.drivers.is_empty() {
            rows.push(row("info", "No matching write found", "", None));
        }
        if !notes.is_empty() {
            let mut section = row("section", "Driver notes", notes.len().to_string(), None);
            section.collapsed = notes.len() > 1;
            rows.push(section);
            rows.extend(notes);
        }
        group(&mut rows, "Driver inputs", sources);
        if view == "flow" || view == "trace" {
            let mut readers = Vec::new();
            let d = s.doc;
            for (i, span, _) in self.occurrences() {
                if i == s.decl.name || d.assignment(i) {
                    continue;
                }
                let peer = if d
                    .implicit_net(i)
                    .is_some_and(|net| std::ptr::eq(net, s.decl))
                {
                    n.resolve(s.uri, d, i)
                } else {
                    n.connected(s.uri, d, i)
                };
                if peer.is_some_and(|p| p.decl.kind == "output") {
                    continue;
                }
                let label = peer.map_or_else(
                    || d.snippet(i),
                    |p| format!("{}.{}", p.owner().unwrap_or("local"), p.name()),
                );
                let mut r = row(
                    if peer.is_some() { "input" } else { "read" },
                    label,
                    format!("L{}", d.line(i) + 1),
                    Some(location(s.uri, d, i)),
                );
                if let Some(p) = peer {
                    r.actions.push(jump("Go to port", p.location()));
                }
                if span == self.whole && self.whole != self.part {
                    r.detail.push_str(" · all");
                }
                readers.push(r);
                if readers.len() >= 96 {
                    break;
                }
            }
            group(&mut rows, "Matching readers", readers);
        }
        finish(rows)
    }
}

impl Navigator {
    pub(super) fn bit_rows(&self, s: Symbol<'_>, part: Span, view: &str) -> Option<Value> {
        let whole = s.doc.packed(s.decl)?;
        let mut lens = Lens::new(s, whole, part);
        lens.scan(self, s, whole, whole, None);
        Some(lens.rows(self, view))
    }

    pub(super) fn select_query(
        &self,
        uri: &str,
        d: &Document,
        at: usize,
        method: &str,
        params: &Value,
    ) -> Option<Value> {
        for i in (at.saturating_sub(5)..=at).rev() {
            if !d.select_open(i + 1) || !syntax::identifier(d.text(i)) {
                continue;
            }
            let Some((decl, whole, part)) = d.selected(i) else {
                continue;
            };
            if at >= d.select(i)?.1 {
                continue;
            }
            let s = Symbol { uri, doc: d, decl };
            if method == "textDocument/definition" && i == at {
                return Some(s.location());
            }
            let highlights = method == "textDocument/documentHighlight";
            let refs = method == "textDocument/references";
            if i == at && (refs || highlights) {
                return None;
            }
            let mut lens = Lens::new(s, whole, part);
            if !highlights && whole.valid(part) {
                lens.scan(self, s, whole, whole, None);
            }
            return Some(match method {
                "textDocument/definition" => lens
                    .exact()
                    .filter(|hit| hit.signal.uri != uri || hit.lhs != i)
                    .map_or_else(|| s.location(), Driver::loc),
                "textDocument/hover" => lens.hover(self, i),
                _ if highlights || refs => lens.references(
                    highlights,
                    params["context"]["includeDeclaration"]
                        .as_bool()
                        .unwrap_or(true),
                ),
                _ => lens.rows(self, params["view"].as_str().unwrap_or_default()),
            });
        }
        None
    }

    pub(super) fn bit_map(&self, s: Symbol<'_>, rows: &mut Vec<Row>) {
        let Some(bus) = s.doc.packed(s.decl).filter(|b| b.len() > 1) else {
            return;
        };
        let mut lens = Lens::new(s, bus, bus);
        lens.scan(self, s, bus, bus, None);
        if !lens.drivers.iter().any(|d| d.bits != bus) {
            return;
        }
        lens.drivers.sort_by_key(|d| d.bits.lo());
        let mut heading = row(
            "section",
            "Bit assignments",
            lens.drivers.len().to_string(),
            None,
        );
        heading.collapsed = lens.drivers.len() > 6;
        rows.push(heading);
        // Keep bulk copy payloads within 256 KiB. A focused driver row
        // still offers up to 4 KiB, even on a very wide bus.
        let copy_limit = (256 * 1024 / lens.drivers.len()).min(4096);
        for hit in lens.drivers {
            let notes = hit.signal.doc.notes(hit.lhs);
            // Prefer a descriptive field over a numbered heading. The
            // focused view also shows the other lines and wiring actions.
            let caption = notes
                .iter()
                .filter_map(|(_, line)| line.split_once(": "))
                .find(|(key, _)| !key.ends_with(|c: char| c.is_ascii_digit()))
                .map(|(_, value)| value)
                .or_else(|| notes.last().map(|(_, text)| text.as_str()))
                .map(str::to_owned)
                .unwrap_or_else(|| hit.expression());
            rows.push(hit.entry(
                format!("{} {caption}", hit.bits.label_for(s.doc)),
                copy_limit,
            ));
        }
        if lens.uncertain {
            rows.push(row("info", "Partial driver list", "", None));
        }
    }
}
