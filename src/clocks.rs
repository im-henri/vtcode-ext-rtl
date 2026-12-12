//! Syntactic edge controls and the writes inside them. Keep indices instead of
//! rendered expressions so in-place decimal edits are visible immediately.
use super::*;
use trace::{fixed_width, group};
use views::{copy, finish, jump, row};
use vtcode_extension_api::language::Row;

#[derive(Clone, Copy)]
struct Guard {
    start: usize,
    end: usize,
    inverted: bool,
}

struct Write {
    decl: usize,
    lhs: usize,
    guards: Vec<Guard>,
}

pub(super) struct Block {
    start: usize,
    body: usize,
    writes: Vec<Write>,
}

fn excerpt(d: &Document, first: usize, end: usize) -> String {
    if first >= end || end > d.tokens.len() {
        return String::new();
    }
    d.source[d.tokens[first].start..d.tokens[end - 1].end]
        .chars()
        .take(160)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

impl Guard {
    fn label(self, d: &Document) -> String {
        let condition = excerpt(d, self.start, self.end);
        if self.inverted {
            if d.vhdl.is_some() {
                format!("not ({condition})")
            } else {
                format!("!({condition})")
            }
        } else {
            condition
        }
    }
}

impl Block {
    pub(super) fn events(&self, d: &Document) -> String {
        if d.vhdl.is_some() {
            return excerpt(d, self.start, self.start + 4);
        }
        excerpt(d, self.start + 3, self.body - 1)
    }

    // Consume a single statement. The recursive paths are bounded, including
    // incomplete editor buffers and generated chains of if/else statements.
    fn statement(
        &mut self,
        d: &Document,
        mut i: usize,
        guards: &mut Vec<Guard>,
        depth: usize,
    ) -> usize {
        if i >= d.tokens.len() || depth >= 64 || self.writes.len() >= 8192 {
            return d.tokens.len();
        }
        let next = depth + 1;
        match d.text(i) {
            "begin" => {
                i += if d.text(i + 1) == ":" { 3 } else { 1 };
                while !matches!(
                    d.text(i),
                    "" | "end" | "endmodule" | "always" | "always_ff" | "endcase"
                ) {
                    i = self.statement(d, i, guards, next).max(i + 1);
                }
                if d.text(i) == "end" {
                    i += if d.text(i + 1) == ":" { 3 } else { 1 };
                }
                i
            }
            "if" if d.text(i + 1) == "(" => {
                let body = d.after(i + 1);
                if d.text(body - 1) != ")" {
                    return body;
                }
                let mut g = Guard {
                    start: i + 2,
                    end: body - 1,
                    inverted: false,
                };
                guards.push(g);
                i = self.statement(d, body, guards, next);
                guards.pop();
                if d.text(i) == "else" {
                    g.inverted = true;
                    guards.push(g);
                    i = self.statement(d, i + 1, guards, next);
                    guards.pop();
                }
                i
            }
            "unique" | "priority" | "unique0" => self.statement(d, i + 1, guards, next),
            "case" | "casex" | "casez" => {
                i = d.after(i + 1);
                while !matches!(
                    d.text(i),
                    "" | "endcase" | "endmodule" | "end" | "always" | "always_ff"
                ) {
                    if d.text(i) == "default" {
                        i += 1;
                    } else {
                        while !matches!(d.text(i), "" | ":" | ";" | "endcase" | "end" | "endmodule")
                        {
                            i = d.after(i);
                        }
                        if d.text(i) != ":" {
                            break;
                        }
                    }
                    if d.text(i) == ":" {
                        i += 1;
                    }
                    i = self.statement(d, i, guards, next).max(i + 1);
                }
                i + usize::from(d.text(i) == "endcase")
            }
            "for" | "while" | "repeat" if d.text(i + 1) == "(" => {
                i += 2;
                let mut level = 1;
                while level > 0 && !matches!(d.text(i), "" | "endmodule" | "end") {
                    match d.text(i) {
                        "(" => level += 1,
                        ")" => level -= 1,
                        _ => {}
                    }
                    i += 1;
                }
                self.statement(d, i, guards, next)
            }
            _ => {
                if syntax::identifier(d.text(i))
                    && d.assignment(i)
                    && let Some(decl) = d.local(d.scope_at[i], d.text(i))
                    && matches!(d.decls[decl].kind, "signal" | "output" | "inout")
                {
                    self.writes.push(Write {
                        decl,
                        lhs: i,
                        guards: guards.clone(),
                    });
                }
                while !matches!(
                    d.text(i),
                    "" | ";" | "end" | "else" | "endcase" | "endmodule" | "always" | "always_ff"
                ) {
                    i += 1;
                }
                i + usize::from(d.text(i) == ";")
            }
        }
    }

    pub(super) fn header(&self, uri: &str, d: &Document) -> Row {
        let events = self.events(d);
        let mut r = row(
            "clock",
            &events,
            format!("L{}", d.line(self.start) + 1),
            Some(location(uri, d, self.start)),
        );
        if d.vhdl.is_some() {
            r.actions.push(copy("event control", events));
            let clk = d.text(self.start + 2);
            if let Some(idx) = d.local(d.scope_at[self.start], clk) {
                r.actions.push(jump(
                    &format!("Go to {clk}"),
                    location(uri, d, d.decls[idx].name),
                ));
            }
            return r;
        }
        r.actions
            .push(copy("event control", format!("@({events})")));
        for i in self.start + 3..self.body - 1 {
            if matches!(d.text(i), "posedge" | "negedge")
                && let Some(idx) = d.local(d.scope_at[i], d.text(i + 1))
            {
                r.actions.push(jump(
                    &format!("Go to {}", d.text(i + 1)),
                    location(uri, d, d.decls[idx].name),
                ));
                if r.actions.len() >= 5 {
                    break;
                }
            }
        }
        r
    }
}

impl Document {
    pub(super) fn clock_blocks(&self) -> &[Block] {
        self.clocks.get_or_init(|| {
            self.edge_starts
                .iter()
                .filter_map(|&start| {
                    if let Some(v) = &self.vhdl {
                        let &(p, end) = v.processes.get(&start)?;
                        return Some(Block::process(self, start, p, end));
                    }
                    let body = self.after(start + 2);
                    if self.text(body - 1) != ")" {
                        return None;
                    }
                    let mut block = Block {
                        start,
                        body,
                        writes: vec![],
                    };
                    block.statement(self, body, &mut Vec::new(), 0);
                    Some(block)
                })
                .collect()
        })
    }
}

impl<'a> Symbol<'a> {
    fn updates(self) -> impl Iterator<Item = (&'a Block, &'a Write)> {
        let d = self.doc;
        d.clock_blocks().iter().flat_map(move |block| {
            block
                .writes
                .iter()
                .filter(move |w| std::ptr::eq(&d.decls[w.decl], self.decl))
                .map(move |w| (block, w))
        })
    }
    pub(super) fn clock_hover(self, hover: &mut Value) {
        if !matches!(self.decl.kind, "signal" | "output" | "inout") {
            return;
        }
        if let Some((block, _)) = self.updates().next() {
            let label = block.events(self.doc);
            let text = hover["contents"]["value"].as_str().unwrap_or_default();
            hover["contents"]["value"] = json!(format!("{text}\nClocked write · {label}"));
            hover["vtcodeRows"].as_array_mut().unwrap().insert(
                2,
                json!({"kind":"clock","label":label,"detail":"clocked write"}),
            );
        }
    }
    pub(super) fn clock_rows(self, rows: &mut Vec<Row>) {
        if !matches!(self.decl.kind, "signal" | "output" | "inout") {
            return;
        }
        let d = self.doc;
        let mut start = None;
        let mut items = Vec::new();
        let mut count = 0;
        for (block, w) in self.updates().take(24) {
            count += 1;
            if start != Some(block.start) {
                items.push(block.header(self.uri, d));
                start = Some(block.start);
            }
            for &g in w.guards.iter().rev().take(4).rev() {
                let condition = g.label(d);
                let mut r = row(
                    "upstream",
                    &condition,
                    "if",
                    Some(location(self.uri, d, g.start)),
                );
                r.actions.push(copy("condition", condition));
                items.push(r);
            }
            items.push(row(
                "register",
                d.snippet(w.lhs),
                format!("L{}", d.line(w.lhs) + 1),
                Some(location(self.uri, d, w.lhs)),
            ));
        }
        if count > 0 {
            views::section(rows, "Clocked writes", count);
            rows.extend(items);
        }
    }
}

impl Navigator {
    pub(super) fn clocks(&self, uri: &str, d: &Document) -> Value {
        let blocks = d.clock_blocks();
        let registers: HashSet<_> = blocks
            .iter()
            .flat_map(|b| b.writes.iter().map(|w| w.decl))
            .collect();
        let mut rows = vec![
            row("context", filename(uri), "Clocked logic", None),
            row("clock", "Edge controls", blocks.len().to_string(), None),
            row(
                "register",
                "Written signals",
                registers.len().to_string(),
                None,
            ),
        ];
        for (i, b) in blocks.iter().enumerate() {
            if rows.len() >= 1024 {
                rows.push(row("info", "More blocks in source", "", None));
                break;
            }
            let mut items = vec![b.header(uri, d)];
            let mut seen = HashSet::new();
            for w in &b.writes {
                if !seen.insert(w.decl) {
                    continue;
                }
                let decl = &d.decls[w.decl];
                let width = fixed_width(d, decl)
                    .map(|w| format!("{w}b"))
                    .unwrap_or_default();
                let mut r = row(
                    "register",
                    d.text(w.lhs),
                    width,
                    Some(location(uri, d, w.lhs)),
                );
                r.actions
                    .push(jump("Go to declaration", location(uri, d, decl.name)));
                r.actions
                    .push(jump("Go to edge control", location(uri, d, b.start)));
                if let Some(g) = w.guards.last() {
                    r.actions
                        .push(jump("Go to condition", location(uri, d, g.start)));
                }
                r.actions.push(copy("declaration", d.signature(decl)));
                items.push(r);
                if items.len() + rows.len() >= 1024 {
                    items.push(row("info", "More signals in source", "", None));
                    break;
                }
            }
            if let Some(g) = b.writes.first().and_then(|w| w.guards.first()) {
                items.insert(
                    1,
                    row(
                        "upstream",
                        g.label(d),
                        "first if",
                        Some(location(uri, d, g.start)),
                    ),
                );
            }
            let mut title = row(
                "section",
                format!("{} · {}", i + 1, d.text(b.start)),
                seen.len().to_string(),
                None,
            );
            title.collapsed = i >= 3;
            rows.push(title);
            rows.extend(items);
        }
        // A child can be instantiated on several different clocks. Group
        // controls by the actual bound net, preserving individual instances.
        let mut groups = std::collections::BTreeMap::<_, Vec<Row>>::new();
        let mut total = 0;
        let mut instances = 0;
        let mut count = 0;
        let mut multiplicity = HashMap::new();
        for ty in d.types.keys() {
            *multiplicity.entry(d.text(*ty)).or_insert(0usize) += 1;
        }
        for inst in d.decls.iter().filter(|d| d.kind == "instance") {
            let at = inst.target.unwrap();
            let ty = d.text(at);
            let Some(module) = self.global(uri, ty) else {
                continue;
            };
            let child = module.doc;
            let scope = child.scope_at[module.decl.name];
            let mut events = std::collections::BTreeMap::new();
            for &i in child.edge_starts.iter().filter(|&&i| {
                child.scope_at[i] == scope
                    || (child.vhdl.is_some() && child.scopes[child.scope_at[i]].parent == scope)
            }) {
                // A compound control can also contain asynchronous events.
                // Keep it separate rather than guessing which is the clock.
                let event = if child.vhdl.is_some() {
                    Some((child.text(i), child.text(i + 2)))
                } else if child.text(i + 5) == ")" {
                    Some((child.text(i + 3), child.text(i + 4)))
                } else {
                    None
                };
                events.entry(event).or_insert((i, 0)).1 += 1;
            }
            if events.is_empty() {
                continue;
            }
            instances += 1;
            let mut ports = HashMap::new();
            for i in inst.name + 1..d.instance_ends[&at] {
                if d.connections.get(&i) == Some(&at)
                    && let Some(net) = d.simple_net(i)
                    && let Some(idx) = child.lookup(scope, d.text(i), d.vhdl.is_some())
                {
                    ports.insert(idx, (net, i));
                }
            }
            for (event, (first, blocks)) in events {
                let wiring = event.and_then(|(edge, port)| {
                    let &(net, i) = ports.get(&child.local(scope, port)?)?;
                    Some((edge, net.name, i))
                });
                let key = wiring.map(|(edge, name, _)| (edge, name));
                let label = if multiplicity.get(ty).is_some_and(|&n| n > 1) {
                    format!("{ty} · {}", d.text(inst.name))
                } else {
                    ty.to_string()
                };
                let mut r = row(
                    "module",
                    label,
                    format!("{blocks} block{}", if blocks == 1 { "" } else { "s" }),
                    Some(location(module.uri, child, first)),
                );
                r.actions.push(jump(
                    &format!("Go to {}", d.text(inst.name)),
                    location(uri, d, inst.name),
                ));
                if let Some((_, name, port)) = wiring {
                    r.actions
                        .push(jump("Go to clock binding", location(uri, d, port)));
                    r.actions
                        .push(jump("Go to parent signal", location(uri, d, name)));
                }
                r.actions.push(jump("Go to module", module.location()));
                groups.entry(key).or_default().push(r);
                total += blocks;
                count += 1;
                if count >= 512 {
                    break;
                }
            }
            if count >= 512 {
                break;
            }
        }
        if blocks.is_empty() {
            if groups.is_empty() {
                rows.truncate(1);
                rows.push(row("info", "No edge controls found", "", None));
            } else {
                rows[1] = row("instance", "Clocked instances", instances.to_string(), None);
                rows[2] = row("register", "Child blocks", total.to_string(), None);
            }
        }
        for (binding, mut items) in groups {
            items.sort_by(|a, b| a.label.cmp(&b.label));
            let title = if let Some((edge, name)) = binding {
                if edge.eq_ignore_ascii_case("rising_edge")
                    || edge.eq_ignore_ascii_case("falling_edge")
                {
                    format!("{edge}({}) · children", d.text(name))
                } else {
                    format!("{edge} {} · children", d.text(name))
                }
            } else {
                "Other child controls".into()
            };
            group(&mut rows, &title, items);
        }
        if count >= 512 {
            rows.push(row("info", "Child list limited", "512", None));
        }
        finish(rows)
    }
}

// Graph control edges are kept distinct from assigned data. Case labels,
// loops and arbitrary procedural expressions do not imply clock domains.
impl Block {
    pub(super) fn controls(&self, d: &Document, mut visit: impl FnMut(usize, usize, usize, bool)) {
        let mut budget = 16_384usize;
        for w in &self.writes {
            for (start, end, clock) in std::iter::once(if d.vhdl.is_some() {
                (self.start + 2, self.start + 3, true)
            } else {
                (self.start + 3, self.body - 1, true)
            })
            .chain(w.guards.iter().map(|g| (g.start, g.end, false)))
            {
                for i in start..end {
                    if budget == 0 {
                        return;
                    }
                    budget -= 1;
                    if syntax::identifier(d.text(i)) && d.text(i - 1) != "." {
                        visit(w.decl, w.lhs, i, clock);
                    }
                }
            }
        }
    }
}

impl Block {
    // Describe writes in an edge-triggered process, including reset branches.
    // The edge is shown once in the header, separate from data enables.
    fn process(d: &Document, start: usize, p: usize, end: usize) -> Self {
        let mut writes = Vec::new();
        let mut guards = Vec::<Option<Guard>>::new();
        let mut i = p + 1;
        while i < end {
            let word = d.text(i);
            if word.eq_ignore_ascii_case("end") && d.text(i + 1).eq_ignore_ascii_case("if") {
                guards.pop();
                i += 2;
                continue;
            }
            if word.eq_ignore_ascii_case("if") || word.eq_ignore_ascii_case("elsif") {
                if word.eq_ignore_ascii_case("elsif") {
                    guards.pop();
                }
                let first = i + 1;
                while i < end && !d.text(i).eq_ignore_ascii_case("then") && d.text(i) != ";" {
                    i += 1;
                }
                let edge = (first..i).contains(&start);
                guards.push((first < i && !edge).then_some(Guard {
                    start: first,
                    end: i,
                    inverted: false,
                }));
            } else if word.eq_ignore_ascii_case("else") {
                if let Some(Some(g)) = guards.last_mut() {
                    g.inverted = true;
                }
            } else if d.assignment(i)
                && let Some(decl) = d.local(d.scope_at[i], word)
            {
                writes.push(Write {
                    decl,
                    lhs: i,
                    guards: guards.iter().flatten().copied().take(12).collect(),
                });
                if writes.len() >= 8192 {
                    break;
                }
            }
            i += 1;
        }
        Self {
            start,
            body: start + 5,
            writes,
        }
    }
}
