//! Direct data dependencies. Cache only local declaration and token indices.
//! Resolve module boundaries against the current workspace at query time so a
//! change in a child cannot leave a parent pointing into an old document.
use super::*;
use trace::{fixed_width, group};
use views::{finish, jump, row};
use vtcode_extension_api::language::Row;

const LIMIT: usize = 80;

#[derive(Default)]
pub(super) struct Graph {
    pub(super) incoming: HashMap<usize, Vec<Edge>>,
    pub(super) outgoing: HashMap<usize, Vec<Edge>>,
    pub(super) truncated: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Edge {
    pub(super) other: usize,
    pub(super) lhs: usize,
    pub(super) rhs: usize,
    pub(super) nonblocking: bool,
}

pub(super) fn net(d: &Decl) -> bool {
    matches!(
        d.kind,
        "input" | "output" | "inout" | "signal" | "parameter"
    )
}

impl Graph {
    pub(super) fn build(doc: &Document) -> Self {
        let mut graph = Self::default();
        let mut count = 0;
        // Track the left-hand side only while inside an assignment expression.
        // Skip operators in the RHS, including equality and <= comparisons.
        let mut i = 0;
        while i < doc.tokens.len() {
            let at = i;
            i += 1;
            if !matches!(
                doc.text(i),
                ":" | "("
                    | "="
                    | "<"
                    | ">"
                    | "["
                    | "."
                    | "+"
                    | "-"
                    | "&"
                    | "|"
                    | "^"
                    | "*"
                    | "/"
                    | "%"
                    | ","
                    | "}"
            ) || !syntax::identifier(doc.text(at))
                || (at > 0 && doc.text(at - 1) == ".")
                || !doc.assignment(at)
            {
                continue;
            }
            let Some(dest) = doc.local(doc.scope_at[at], doc.text(at)) else {
                continue;
            };
            if !net(&doc.decls[dest]) {
                continue;
            }
            let joined = doc.concat_writes.contains_key(&at);
            if let Some(op) = doc.vhdl.is_none().then(|| doc.assign_op(at)).flatten() {
                i = op;
            }
            while doc.select_open(i) {
                i = doc.after(i);
            }
            let nonblocking = doc.text(i) == "<"
                && doc.text(i + 1) == "="
                && doc
                    .vhdl
                    .as_ref()
                    .is_none_or(|v| v.clocked_scopes.contains(&doc.scope_at[at]));
            i += match (doc.text(i), doc.text(i + 1)) {
                ("=", _) => 1,
                ("<", "<") | (">", ">") if doc.text(i + 2) != "=" => 4,
                ("<", "<") | (">", ">") => 3,
                _ => 2,
            };
            let mut depth = 0usize;
            while i < doc.tokens.len() {
                let name = doc.text(i);
                match name {
                    ";" | "endmodule" | "end" => break,
                    "," | ")" | "]" | "}" if depth == 0 => break,
                    "(" | "[" | "{" => depth += 1,
                    ")" | "]" | "}" => depth = depth.saturating_sub(1),
                    _ if syntax::identifier(name)
                        && doc.text(i - 1) != "."
                        && doc.text(i + 1) != "." =>
                    {
                        if let Some(src) = doc.local(doc.scope_at[i], name)
                            && net(&doc.decls[src])
                        {
                            // Individual offsets let the graph traverse slices separately.
                            let edge = Edge {
                                other: src,
                                lhs: at,
                                rhs: i,
                                nonblocking,
                            };
                            graph.incoming.entry(dest).or_default().push(edge);
                            graph.outgoing.entry(src).or_default().push(Edge {
                                other: dest,
                                ..edge
                            });
                            count += 1;
                            if count >= 60_000 {
                                graph.truncated = true;
                                return graph;
                            }
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            // Every name in `{a, b} = c` depends on the same expression.
            if joined {
                i = at + 1;
            }
        }
        graph
    }
}

fn local_rows(s: Symbol<'_>, edges: Option<&Vec<Edge>>, kind: &str) -> Vec<Row> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for edge in edges
        .into_iter()
        .flatten()
        .filter(|e| seen.insert((e.other, e.nonblocking)))
        .take(LIMIT)
    {
        let d = &s.doc.decls[edge.other];
        let width = fixed_width(s.doc, d)
            .map(|w| format!("{w}b"))
            .unwrap_or_default();
        let detail = if edge.nonblocking {
            format!("<= {width}")
        } else {
            width
        };
        let mut r = row(
            if edge.nonblocking { "register" } else { kind },
            s.doc.text(d.name),
            detail,
            Some(location(s.uri, s.doc, d.name)),
        );
        r.actions.push(jump(
            &format!("Go to assignment · L{}", s.doc.line(edge.lhs) + 1),
            location(s.uri, s.doc, edge.lhs),
        ));
        r.actions
            .push(views::copy("declaration", s.doc.signature(d)));
        result.push(r);
    }
    result
}

impl Navigator {
    fn boundaries(&self, s: Symbol<'_>, parent: Option<(&str, usize)>) -> Vec<Row> {
        let mut links = Vec::new();
        for &i in s.doc.hits(s.name()).into_iter().flatten() {
            let (port, inst) = if s
                .doc
                .implicit_net(i)
                .is_some_and(|net| std::ptr::eq(net, s.decl))
            {
                (
                    self.resolve(s.uri, s.doc, i),
                    s.doc.instance_at(s.doc.connections[&i], i),
                )
            } else if !s
                .doc
                .local(s.doc.scope_at[i], s.name())
                .is_some_and(|idx| std::ptr::eq(&s.doc.decls[idx], s.decl))
            {
                continue;
            } else if i >= 2
                && let Some(&ty) = s.doc.connections.get(&(i - 2))
            {
                (self.connected(s.uri, s.doc, i), s.doc.instance_at(ty, i))
            } else if let Some(actual) = s.doc.actuals().positional.get(&i) {
                let inst = &s.doc.instances[actual.instance];
                (self.connected(s.uri, s.doc, i), &s.doc.decls[inst.decl])
            } else {
                continue;
            };
            if let Some(port) = port {
                let mut r = row(
                    port.decl.kind,
                    format!("{}.{}", port.owner().unwrap_or("local"), port.name()),
                    if s.doc.text(i + 1) == "[" && s.doc.text(i + 3) == "]" {
                        format!("[{}]", s.doc.text(i + 2))
                    } else {
                        s.doc.text(inst.name).to_owned()
                    },
                    Some(port.location()),
                );
                r.actions
                    .push(jump("Go to instance wiring", location(s.uri, s.doc, i)));
                links.push(r);
                if links.len() >= LIMIT {
                    break;
                }
            }
        }
        for (star, inst, port) in self.wildcards(s) {
            let mut r = row(
                port.decl.kind,
                format!("{}.{}", port.owner().unwrap_or("local"), port.name()),
                s.doc.text(s.doc.decls[inst.decl].name),
                Some(port.location()),
            );
            r.actions
                .push(jump("Go to instance wiring", location(s.uri, s.doc, star)));
            links.push(r);
        }
        if matches!(s.decl.kind, "input" | "output" | "inout" | "parameter") {
            links.extend(self.parents(s, parent));
        }
        links
    }

    pub(super) fn flow(&self, uri: &str, doc: &Document, at: Option<usize>) -> Value {
        let Some(s) = at.and_then(|i| self.resolve(uri, doc, i)) else {
            return finish(vec![
                row("info", "Select a signal or port in the editor", "", None),
                row("reference", "Or select a module for its ports", "", None),
            ]);
        };
        self.flow_symbol(s, doc, at, None)
    }
    pub(super) fn flow_symbol(
        &self,
        s: Symbol<'_>,
        doc: &Document,
        at: Option<usize>,
        parent: Option<(&str, usize)>,
    ) -> Value {
        let mut rows = s.summary(doc, at);
        let s = self.implementation(s);
        if !net(s.decl) {
            if matches!(s.decl.kind, "module" | "interface") {
                let scope = s.doc.scope_at[s.decl.name];
                for (title, kind) in [
                    ("Inputs", "input"),
                    ("Outputs", "output"),
                    ("Bidirectional", "inout"),
                ] {
                    let ports = s
                        .doc
                        .decls
                        .iter()
                        .filter(|d| d.scope == scope && d.kind == kind)
                        .take(256)
                        .map(|d| {
                            row(
                                kind,
                                s.doc.text(d.name),
                                fixed_width(s.doc, d)
                                    .map(|n| format!("{n}b"))
                                    .unwrap_or_default(),
                                Some(location(s.uri, s.doc, d.name)),
                            )
                        })
                        .collect();
                    group(&mut rows, title, ports);
                }
            }
            if rows.len() == 2 {
                rows.push(row("info", "Select a signal or port", "", None));
            }
            return finish(rows);
        }
        let Some(idx) = s.doc.local(s.decl.scope, s.name()) else {
            return finish(rows);
        };
        let graph = s.doc.flow.get_or_init(|| Graph::build(s.doc));
        let incoming = graph.incoming.get(&idx);
        let outgoing = graph.outgoing.get(&idx);
        let peers = self.boundaries(s, parent);
        group(
            &mut rows,
            "Local drivers",
            local_rows(s, incoming, "upstream"),
        );
        // Put output drivers ahead of the many consumers on a high-fanout bus.
        let (drivers, rest): (Vec<_>, Vec<_>) = peers.into_iter().partition(|r| r.kind == "output");
        let (loads, other): (Vec<_>, Vec<_>) = rest.into_iter().partition(|r| r.kind == "input");
        group(&mut rows, "Driving ports", drivers);
        self.bit_map(s, &mut rows);
        group(&mut rows, "Other connections", other);
        group(
            &mut rows,
            "Local loads",
            local_rows(s, outgoing, "downstream"),
        );
        group(&mut rows, "Load ports", loads);
        if graph.truncated
            || [incoming, outgoing]
                .into_iter()
                .flatten()
                .any(|v| v.len() > LIMIT)
        {
            rows.push(row("info", "See Uses for more references", "", None));
        }
        s.clock_rows(&mut rows);
        if rows.len() == 2 {
            rows.push(row("info", "No direct dependencies", "", None));
        }
        finish(rows)
    }
}
