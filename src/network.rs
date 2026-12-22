//! Interactive signal graph. A vertex identifies a declaration, optional
//! packed range and concrete enclosing instances. Only the current vertex's
//! neighbours are materialised. All cached edges are document-local offsets.
use super::*;
use bits::Span;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use views::{copy, finish, jump, row, section};
use vtcode_extension_api::language::Look;
use vtcode_extension_api::language::{Navigation, Row};

const PREVIEW: usize = 12;
const MAX_GROUP: usize = 512;
const MAX_DEPTH: usize = 16;
const MAX_EDGES: usize = 60_000;

#[derive(Clone, Copy, Hash, PartialEq, Eq, Serialize, Deserialize)]
struct Frame(usize, usize); // Parent file and instantiated type token.

pub(super) struct Workspace {
    parents: HashMap<String, Vec<Frame>>,
}

impl Workspace {
    fn new(n: &Navigator) -> Self {
        let mut files: Vec<_> = n.docs.iter().collect();
        files.sort_by_key(|(uri, _)| *uri);
        let mut parents = HashMap::<String, Vec<Frame>>::new();
        for (uri, d) in files {
            let Some(&file) = n.ids.get(uri) else {
                continue;
            };
            let mut types: Vec<_> = d.types.keys().copied().collect();
            types.sort_unstable();
            for ty in types {
                parents
                    .entry(d.text(ty).to_ascii_lowercase())
                    .or_default()
                    .push(Frame(file, ty));
            }
        }
        Self { parents }
    }
    fn file<'a>(&'a self, n: &'a Navigator, id: usize) -> Option<(&'a str, &'a Document)> {
        let uri = n.names.get(id)?;
        Some((uri, n.docs.get(uri)?))
    }
}

#[derive(Clone, Copy)]
struct Binding {
    /// The port's name, or the first token of a positional connection.
    port: usize,
    ty: usize,
    position: Option<usize>,
    token: usize,
    decl: usize,
    direct: bool,
}

#[derive(Clone, Copy)]
struct Control {
    block: usize,
    dest: usize,
    src: usize,
    lhs: usize,
    token: usize,
    event: bool,
}

#[derive(Default)]
pub(super) struct Wiring {
    instances: HashMap<usize, Vec<Binding>>,
    nets: HashMap<usize, Vec<Binding>>,
    controls: Vec<Control>,
    truncated: bool,
}

impl Document {
    // Only a bare copy (including a register update) preserves individual
    // bits. Arithmetic, casts and concatenations can mix or extend them.
    fn alias_slice(&self, at: &Node, e: &flow::Edge, upstream: bool) -> Option<Span> {
        let selected = at.bits?;
        let end = |i: usize| {
            if self.select_open(i + 1) {
                self.select(i).map(|p| p.1)
            } else {
                Some(i + 1)
            }
        };
        let op = end(e.lhs)?;
        let rhs = match self.text(op) {
            "=" => op + 1,
            "<" | ":" if self.text(op + 1) == "=" => op + 2,
            _ => return None,
        };
        if rhs != e.rhs || !matches!(self.text(end(e.rhs)?), ";" | ",") {
            return None;
        }
        let (here, there) = if upstream {
            (e.lhs, e.rhs)
        } else {
            (e.rhs, e.lhs)
        };
        let operand = |token, decl: usize| {
            if self.select_open(token + 1) {
                self.slice(token)
            } else {
                self.packed(&self.decls[decl])
            }
        };
        let from = operand(here, at.decl)?;
        let to = operand(there, e.other)?;
        from.remap(from.intersection(selected)?, to)
    }

    fn wiring(&self) -> &Wiring {
        self.wiring.get_or_init(|| {
            let mut wiring = Wiring::default();
            let mut ports: Vec<_> = self.connections.iter().collect();
            ports.sort_unstable_by_key(|(i, _)| **i);
            let mut budget = 200_000usize;
            let named = ports.into_iter().filter_map(|(&port, &ty)| {
                if self.is_param(ty, port) {
                    return None;
                }
                let (begin, end) = self.association(port)?;
                Some((port, ty, None, begin, end))
            });
            let mut placed: Vec<_> = self.actuals().positional.iter().collect();
            placed.sort_unstable_by_key(|(i, _)| **i);
            let placed = placed.into_iter().map(|(&i, a)| {
                let ty = self.instances[a.instance].ty;
                (i, ty, Some(a.position), i, a.end)
            });
            'ports: for (port, ty, position, begin, end) in named.chain(placed) {
                for token in begin..end {
                    if budget == 0 {
                        wiring.truncated = true;
                        break 'ports;
                    }
                    budget -= 1;
                    if token > begin && self.text(token - 1) == "." {
                        continue;
                    }
                    if let Some(decl) = self.local(self.scope_at[token], self.text(token))
                        && flow::net(&self.decls[decl])
                    {
                        let after = if self.select_open(token + 1) {
                            self.after(token + 1)
                        } else {
                            token + 1
                        };
                        let b = Binding {
                            port,
                            ty,
                            position,
                            token,
                            decl,
                            direct: token == begin && after == end,
                        };
                        wiring.instances.entry(ty).or_default().push(b);
                        wiring.nets.entry(decl).or_default().push(b);
                    }
                }
            }
            for (block, b) in self.clock_blocks().iter().enumerate() {
                b.controls(self, |dest, lhs, token, event| {
                    if wiring.controls.len() >= MAX_EDGES {
                        wiring.truncated = true;
                        return;
                    }
                    if let Some(src) = self.local(self.scope_at[token], self.text(token))
                        && flow::net(&self.decls[src])
                    {
                        wiring.controls.push(Control {
                            block,
                            dest,
                            src,
                            lhs,
                            token,
                            event,
                        });
                    }
                });
            }
            wiring
        })
    }

    fn slice(&self, token: usize) -> Option<Span> {
        let (_, whole, part) = self.selected(token)?;
        whole.valid(part).then_some(part)
    }
}

#[derive(Clone, Hash, PartialEq, Eq, Serialize, Deserialize)]
struct Node {
    file: usize,
    decl: usize,
    bits: Option<Span>,
    path: Vec<Frame>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Route {
    node: Node,
    expanded: bool,
}

impl Node {
    fn accepts(&self, d: &Document, token: usize) -> bool {
        self.bits.is_none_or(|part| {
            !d.select_open(token + 1) || d.slice(token).is_some_and(|s| part.overlaps(s))
        })
    }
    fn local(&self, decl: usize, bits: Option<Span>) -> Self {
        Self {
            file: self.file,
            decl,
            bits,
            path: self.path.clone(),
        }
    }
    fn symbol<'a>(&self, n: &'a Navigator, w: &'a Workspace) -> Option<Symbol<'a>> {
        let (uri, doc) = w.file(n, self.file)?;
        let decl = doc.decls.get(self.decl)?;
        if !flow::net(decl)
            || self
                .bits
                .is_some_and(|part| !doc.packed(decl).is_some_and(|whole| whole.valid(part)))
        {
            return None;
        }
        Some(Symbol { uri, doc, decl })
    }
    fn label(&self, s: Symbol<'_>) -> String {
        format!(
            "{}{}",
            s.name(),
            self.bits.map(|b| b.label_for(s.doc)).unwrap_or_default()
        )
    }
    fn width(&self, s: Symbol<'_>) -> String {
        self.bits
            .or_else(|| s.doc.packed(s.decl))
            .map(|bits| format!("{}b", bits.len()))
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Ord, PartialOrd, Eq, PartialEq, Hash)]
enum Group {
    Drivers,
    Controls,
    Loads,
    Enables,
    Bits,
}

impl Group {
    fn upstream(self) -> bool {
        matches!(self, Self::Drivers | Self::Controls | Self::Bits)
    }
    fn title(self) -> &'static str {
        match self {
            Self::Drivers => "Drivers",
            Self::Controls => "Clock & conditions",
            Self::Loads => "Loads",
            Self::Enables => "Controls",
            Self::Bits => "Bit assignments",
        }
    }
}

struct Link<'a> {
    to: Node,
    kind: &'static str,
    site: (&'a str, &'a Document, usize),
    detail: &'a str,
}

#[derive(Default)]
struct Neighbours<'a> {
    groups: BTreeMap<Group, Vec<Link<'a>>>,
    seen: HashSet<(Group, Node)>,
    clocks: Vec<usize>,
    partial: bool,
    assignment: Option<usize>,
}

impl<'a> Neighbours<'a> {
    fn add(
        &mut self,
        group: Group,
        to: Node,
        kind: &'static str,
        site: (&'a str, &'a Document, usize),
        detail: &'a str,
    ) {
        if self
            .groups
            .get(&group)
            .is_some_and(|v| v.len() >= MAX_GROUP)
        {
            self.partial = true;
            return;
        }
        if self.seen.insert((group, to.clone())) {
            self.groups.entry(group).or_default().push(Link {
                to,
                kind,
                site,
                detail,
            });
        }
    }

    fn local(&mut self, at: &Node, s: Symbol<'a>) {
        let d = s.doc;
        let g = d.flow.get_or_init(|| flow::Graph::build(d));
        let wiring = d.wiring();
        self.partial |= g.truncated || wiring.truncated;
        for (group, map) in [(Group::Drivers, &g.incoming), (Group::Loads, &g.outgoing)] {
            let upstream = group == Group::Drivers;
            for e in map.get(&at.decl).into_iter().flatten() {
                let (here, there) = if upstream {
                    (e.lhs, e.rhs)
                } else {
                    (e.rhs, e.lhs)
                };
                if !at.accepts(d, here) {
                    continue;
                }
                let site = (s.uri, d, e.lhs);
                if upstream {
                    self.assignment.get_or_insert(e.lhs);
                    if at.bits.is_none()
                        && let Some(part) = d.slice(e.lhs)
                    {
                        self.add(
                            Group::Bits,
                            at.local(at.decl, Some(part)),
                            "number",
                            site,
                            "slice",
                        );
                        continue;
                    }
                }
                let kind = if e.nonblocking {
                    "register"
                } else if upstream {
                    "upstream"
                } else {
                    "downstream"
                };
                let bits = d.alias_slice(at, e, upstream).or_else(|| d.slice(there));
                let bits = bits.filter(|&b| Some(b) != d.packed(&d.decls[e.other]));
                self.add(group, at.local(e.other, bits), kind, site, "");
            }
        }
        // Literal assignments have no RHS identifier, but are still useful
        // source locations, particularly for reset values and constant ties.
        for &i in d.hits(s.name()).into_iter().flatten().take(24_000) {
            if d.local(d.scope_at[i], s.name()) != Some(at.decl)
                || !d.assignment(i)
                || !at.accepts(d, i)
            {
                continue;
            }
            self.assignment.get_or_insert(i);
            if at.bits.is_none()
                && let Some(part) = d.slice(i)
            {
                self.add(
                    Group::Bits,
                    at.local(at.decl, Some(part)),
                    "number",
                    (s.uri, d, i),
                    "slice",
                );
            }
        }
        if let Some(bits) = self.groups.get_mut(&Group::Bits) {
            bits.sort_by_key(|l| l.to.bits.map(Span::lo));
        }
        for c in &wiring.controls {
            let site = (s.uri, d, c.token);
            let kind = if c.event { "clock" } else { "control" };
            if c.dest == at.decl && at.accepts(d, c.lhs) {
                if self.clocks.last() != Some(&c.block) {
                    self.clocks.push(c.block);
                }
                self.add(
                    Group::Controls,
                    at.local(c.src, d.slice(c.token)),
                    kind,
                    site,
                    if c.event { "event" } else { "if" },
                );
            }
            if c.src == at.decl && at.accepts(d, c.token) {
                self.add(
                    Group::Enables,
                    at.local(c.dest, d.slice(c.lhs)),
                    kind,
                    (s.uri, d, c.lhs),
                    if c.event { "event" } else { "if" },
                );
            }
        }
    }

    fn children(&mut self, n: &'a Navigator, at: &Node, s: Symbol<'a>) {
        let d = s.doc;
        for b in d
            .wiring()
            .nets
            .get(&at.decl)
            .into_iter()
            .flatten()
            .take(4096)
        {
            if !at.accepts(d, b.token) {
                continue;
            }
            let ty = b.ty;
            let Some(p) = n.bound_port(s.uri, d, b) else {
                self.partial = true;
                continue;
            };
            if !matches!(p.decl.kind, "input" | "output" | "inout") {
                continue;
            }
            let p = n.implementation(p);
            let Some(file) = n.ids.get(p.uri).copied() else {
                continue;
            };
            let Some(decl) = p.doc.local(p.decl.scope, p.name()) else {
                continue;
            };
            let mut path = at.path.clone();
            let frame = Frame(at.file, ty);
            if path.len() >= MAX_DEPTH || path.contains(&frame) {
                self.partial = true;
                continue;
            }
            path.push(frame);
            let mut bits = None;
            if let Some(selected) = at.bits
                && b.direct
            {
                let binding = d.slice(b.token).or_else(|| d.packed(s.decl));
                if let (Some(from), Some(to)) = (binding, p.doc.packed(p.decl))
                    && let Some(part) = from
                        .intersection(selected)
                        .and_then(|part| from.remap(part, to))
                {
                    if part != to {
                        bits = Some(part);
                    }
                } else {
                    self.partial = true;
                    continue;
                }
            }
            let node = Node {
                file,
                decl,
                bits,
                path,
            };
            let detail = d.text(d.instance_at(ty, b.port).name);
            let site = (s.uri, d, b.port);
            if p.decl.kind != "input" && b.direct {
                self.add(Group::Drivers, node.clone(), "output", site, detail);
            }
            if p.decl.kind != "output" {
                self.add(Group::Loads, node, "input", site, detail);
            }
        }
    }

    fn parents(&mut self, n: &'a Navigator, w: &'a Workspace, at: &Node, s: Symbol<'a>) {
        if !matches!(s.decl.kind, "input" | "output" | "inout") {
            return;
        }
        let Some(owner) = s.owner() else {
            return;
        };
        n.demand.want(Look::Instances, owner);
        let frames = match at.path.last() {
            Some(frame) => std::slice::from_ref(frame),
            None => w
                .parents
                .get(&owner.to_ascii_lowercase())
                .map_or(&[][..], Vec::as_slice),
        };
        for &Frame(file, ty) in frames.iter().take(2048) {
            let Some((uri, d)) = w.file(n, file) else {
                continue;
            };
            for b in d
                .wiring()
                .instances
                .get(&ty)
                .into_iter()
                .flatten()
                .filter(|b| {
                    (b.position.is_some() || d.text(b.port).eq_ignore_ascii_case(s.name()))
                        && n.bound_port(uri, d, b)
                            .is_some_and(|p| std::ptr::eq(n.implementation(p).decl, s.decl))
                })
            {
                let mut path = at.path.clone();
                path.pop();
                let mut bits = d.slice(b.token);
                if let Some(part) = at.bits
                    && b.direct
                {
                    let mapped = s
                        .doc
                        .packed(s.decl)
                        .zip(bits.or_else(|| d.packed(&d.decls[b.decl])))
                        .and_then(|(from, to)| from.remap(part, to));
                    let Some(mapped) = mapped else {
                        self.partial = true;
                        continue;
                    };
                    bits = Some(mapped).filter(|&p| Some(p) != d.packed(&d.decls[b.decl]));
                }
                let node = Node {
                    file,
                    decl: b.decl,
                    bits,
                    path,
                };
                let detail = d.text(d.instance_at(ty, b.port).name);
                let site = (uri, d, b.token);
                if s.decl.kind != "output" {
                    self.add(Group::Drivers, node.clone(), "input", site, detail);
                }
                if s.decl.kind != "input" && b.direct {
                    self.add(Group::Loads, node, "output", site, detail);
                }
            }
        }
    }
}

struct Browser<'a> {
    n: &'a Navigator,
    w: &'a Workspace,
    trail: Vec<Route>,
    expanded: HashSet<String>,
}
impl<'a> Browser<'a> {
    fn token(&self, node: Node, expanded: bool) -> Option<Navigation> {
        let route = Route { node, expanded };
        let depth = self.trail.len() - 1;
        if let Some(index) = self.trail.iter().rposition(|r| r.node == route.node)
            && !expanded
        {
            return (depth > index).then_some(Navigation::Back(depth - index));
        }
        let text = serde_json::to_string(&(self.n.revision, route)).ok()?;
        (text.len() <= 512).then_some(Navigation::Push(text))
    }

    fn trace_text(&self) -> Option<String> {
        let mut lines = Vec::new();
        for r in &self.trail {
            let at = &r.node;
            let s = at.symbol(self.n, self.w)?;
            let mut path = Vec::new();
            for &Frame(file, ty) in &at.path {
                let (_, parent) = self.w.file(self.n, file)?;
                path.push(parent.text(parent.decls[*parent.types.get(&ty)?].name));
            }
            if path.is_empty() {
                path.push(s.owner().unwrap_or("local"));
            }
            let line = format!(
                "{}.{}  ({}:{})",
                path.join("."),
                at.label(s),
                filename(s.uri),
                s.doc.line(s.decl.name) + 1
            );
            if lines.last() != Some(&line) {
                lines.push(line);
            }
        }
        let text = lines.join("\n");
        (lines.len() > 1 && text.len() <= 32768).then_some(text)
    }

    fn breadcrumbs(&self, rows: &mut Vec<Row>) {
        let depth = self.trail.len() - 1;
        for (i, step) in self.trail[..depth].iter().enumerate() {
            if i > 0 && i + 2 < depth {
                continue;
            }
            let Some(s) = step.node.symbol(self.n, self.w) else {
                continue;
            };
            let detail = if i == 0 {
                "root".into()
            } else {
                format!("−{}", depth - i)
            };
            let mut r = row("history", step.node.label(s), detail, Some(s.location()));
            r.navigation = Some(Navigation::Back(depth - i));
            rows.push(r);
        }
    }

    // Inline expansion keeps following the original edge direction. A path
    // stack detects feedback without suppressing a shared node on a sibling.
    fn branch(
        &self,
        rows: &mut Vec<Row>,
        link: Link<'a>,
        group: Group,
        key: String,
        stack: &mut Vec<Node>,
    ) -> Option<()> {
        let target = link.to.symbol(self.n, self.w)?;
        let nav = self.token(link.to.clone(), false);
        let previous = matches!(nav, Some(Navigation::Back(_)));
        let same = stack.last() == Some(&link.to);
        let cycle = stack.contains(&link.to);
        let depth = (stack.len() - 1) as u8;
        let kind = if previous || cycle {
            "cycle"
        } else {
            link.kind
        };
        let detail = if same {
            "self".into()
        } else if cycle {
            "loop".into()
        } else if !link.detail.is_empty() {
            if matches!(link.kind, "input" | "output")
                && (target.doc.vhdl.is_some() || link.site.1.vhdl.is_some())
            {
                format!("{} · {}", target.dialect(), link.detail)
            } else {
                link.detail.into()
            }
        } else if link.kind == "register" {
            format!("<= {}", link.to.width(target))
        } else {
            link.to.width(target)
        };
        let (uri, d, i) = link.site;
        let mut r = row(kind, link.to.label(target), detail, Some(target.location()));
        r.navigation = nav;
        r.depth = depth;
        let title = match link.kind {
            "input" | "output" => "Go to wiring",
            "clock" | "control" => "Go to condition",
            _ => "Go to assignment",
        };
        r.actions.push(jump(title, location(uri, d, i)));
        let can_expand = !cycle && !previous && depth < 6;
        if can_expand {
            r.branch = Some(key.clone());
        }
        rows.push(r);
        if !can_expand || !self.expanded.contains(&key) {
            return Some(());
        }
        let mut next = Neighbours::default();
        next.local(&link.to, target);
        next.children(self.n, &link.to, target);
        next.parents(self.n, self.w, &link.to, target);
        let total: usize = next
            .groups
            .iter()
            .filter(|(g, _)| g.upstream() == group.upstream())
            .map(|(_, v)| v.len())
            .sum();
        let mut count = 0;
        stack.push(link.to.clone());
        for (child_group, items) in next.groups {
            if child_group.upstream() != group.upstream() {
                continue;
            }
            for (index, child) in items.into_iter().take(6 - count).enumerate() {
                self.branch(
                    rows,
                    child,
                    child_group,
                    format!("{key}/{}-{index}", child_group as u8),
                    stack,
                )?;
                count += 1;
            }
        }
        stack.pop();
        if count == 0 || count < total || next.partial {
            let mut end = if count < total {
                let mut more = row("more", format!("{} more · focus", total - count), "", None);
                more.navigation = self.token(link.to, true);
                more
            } else if next.partial {
                row("info", "Partial path", "", None)
            } else {
                row(
                    "reference",
                    if group.upstream() {
                        "No further drivers"
                    } else {
                        "No further loads"
                    },
                    "",
                    None,
                )
            };
            end.depth = depth + 1;
            rows.push(end);
        }
        Some(())
    }

    fn render(&self) -> Option<Value> {
        let current = self.trail.last()?;
        let at = &current.node;
        let s = at.symbol(self.n, self.w)?;
        let mut links = Neighbours::default();
        links.local(at, s);
        links.children(self.n, at, s);
        links.parents(self.n, self.w, at, s);
        let mut rows = Vec::new();
        self.breadcrumbs(&mut rows);
        let mut focus = row("focus", at.label(s), at.width(s), Some(s.location()));
        s.actions(&mut focus);
        let mut path = Vec::new();
        for &Frame(file, ty) in &at.path {
            let (_, parent) = self.w.file(self.n, file)?;
            path.push(parent.text(parent.decls[*parent.types.get(&ty)?].name));
        }
        let owner = s.owner().unwrap_or("local");
        let instance = path.last().copied().unwrap_or(owner);
        if path.is_empty() {
            path.push(owner);
        }
        let full = format!("{}.{}", path.join("."), at.label(s));
        focus.actions.push(copy("signal path", full));
        if let Some(text) = self.trace_text() {
            focus.actions.push(copy("trace history", text));
        }
        if let Some(lhs) = links.assignment {
            focus
                .actions
                .insert(0, jump("Go to assignment", location(s.uri, s.doc, lhs)));
        }
        rows.push(focus);
        let module = s.doc.scopes[s.decl.scope]
            .owner
            .map(|m| location(s.uri, s.doc, s.doc.decls[m].name));
        let mut owner_row = row(
            "module",
            instance,
            format!("{} · {}", s.dialect(), s.kind_name()),
            module,
        );
        if let Some(&Frame(file, ty)) = at.path.last() {
            let (uri, parent) = self.w.file(self.n, file)?;
            owner_row.kind = "instance".into();
            owner_row.location = Some(location(
                uri,
                parent,
                parent.decls[*parent.types.get(&ty)?].name,
            ));
            owner_row
                .actions
                .push(jump("Go to port declaration", s.location()));
        }
        rows.push(owner_row);
        for &idx in links.clocks.iter().take(2) {
            rows.push(s.doc.clock_blocks()[idx].header(s.uri, s.doc));
        }
        if let Some(lhs) = links.assignment {
            let mut site = row(
                "code",
                s.doc.snippet(lhs),
                format!("L{}", s.doc.line(lhs) + 1),
                Some(location(s.uri, s.doc, lhs)),
            );
            site.actions.push(jump("Go to declaration", s.location()));
            rows.push(site);
            if at.bits.is_some() {
                let notes = s.doc.notes(lhs);
                if let Some((number, note)) = notes
                    .iter()
                    .find(|(_, line)| {
                        line.split_once(": ")
                            .is_some_and(|(key, _)| !key.ends_with(|c: char| c.is_ascii_digit()))
                    })
                    .or_else(|| notes.first())
                {
                    rows.push(row(
                        "reference",
                        note,
                        "",
                        Some(s.doc.note_location(s.uri, *number)),
                    ));
                }
            }
        }
        if links.groups.is_empty() {
            rows.push(row("info", "End of indexed path", "", None));
        }
        let mut stack = vec![at.clone()];
        let mut budget = if current.expanded { 768 } else { PREVIEW * 5 };
        for (group, items) in links.groups {
            let limit = budget.min(if current.expanded { MAX_GROUP } else { PREVIEW });
            let total = items.len();
            section(&mut rows, group.title(), total);
            for (index, link) in items.into_iter().take(limit).enumerate() {
                let key = format!("{}:{}-{index}", self.n.revision, group as u8);
                self.branch(&mut rows, link, group, key, &mut stack)?;
                budget -= 1;
            }
            if total > limit {
                if current.expanded {
                    links.partial = true;
                } else {
                    let mut r = row("more", format!("Show all {total}"), "expand", None);
                    r.navigation = self.token(at.clone(), true);
                    rows.push(r);
                }
            }
        }
        if links.partial {
            rows.push(row("info", "Partial graph", "index limits", None));
        }
        Some(finish(rows))
    }
}

impl Navigator {
    fn bound_port<'a>(&'a self, uri: &str, d: &Document, b: &Binding) -> Option<Symbol<'a>> {
        match b.position {
            Some(position) => self.port_at(self.global(uri, d.text(b.ty))?, position),
            None => self.member(uri, d.text(b.ty), d.text(b.port)),
        }
    }
    fn network_start(&self, uri: &str, d: &Document, at: usize) -> Option<Node> {
        let mut token = at;
        let mut bits = None;
        for i in (at.saturating_sub(5)..=at).rev() {
            if let Some((_, end)) = d.select(i)
                && at < end
                && let Some(part) = d.slice(i)
            {
                token = i;
                bits = Some(part);
                break;
            }
        }
        let s = self.implementation(self.resolve(uri, d, token)?);
        if !flow::net(s.decl) {
            return None;
        }
        let file = *self.ids.get(s.uri)?;
        let decl = s.doc.local(s.decl.scope, s.name())?;
        let path = if let Some(&ty) = d.connections.get(&token) {
            vec![Frame(*self.ids.get(uri)?, ty)]
        } else {
            Vec::new()
        };
        Some(Node {
            file,
            decl,
            bits,
            path,
        })
    }
    pub(super) fn network(
        &self,
        uri: &str,
        d: &Document,
        at: Option<usize>,
        params: &Value,
    ) -> Value {
        let w = self.routes.get_or_init(|| Workspace::new(self));
        let Some(node) = at.and_then(|i| self.network_start(uri, d, i)) else {
            return finish(vec![
                row("info", "Select a signal in the editor", "", None),
                row("reference", "Follow a path across modules", "", None),
            ]);
        };
        let mut browser = Browser {
            n: self,
            w,
            expanded: params["expanded"]
                .as_array()
                .into_iter()
                .flatten()
                .take(64)
                .filter_map(|v| v.as_str().filter(|s| s.len() <= 128).map(str::to_owned))
                .collect(),
            trail: vec![Route {
                node,
                expanded: false,
            }],
        };
        let tokens = params["trail"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let stale = || {
            let mut r = row("history", "Reload from cursor", "", None);
            r.navigation = Some(Navigation::Back(tokens.len()));
            finish(vec![row("warning", "Signal path changed", "", None), r])
        };
        for token in tokens {
            let Some((revision, step)) = token
                .as_str()
                .filter(|s| s.len() <= 512)
                .and_then(|s| serde_json::from_str::<(u64, Route)>(s).ok())
            else {
                return stale();
            };
            if revision != self.revision
                || step.node.path.len() > MAX_DEPTH
                || browser.trail.len() > 64
            {
                return stale();
            }
            browser.trail.push(step);
        }
        if let Some(view @ ("flow" | "trace")) = params["view"].as_str() {
            let node = &browser.trail.last().unwrap().node;
            let Some(s) = node.symbol(self, w) else {
                return stale();
            };
            if let Some(part) = node.bits {
                return self.bit_rows(s, part, view).unwrap_or_else(stale);
            }
            // A port reached through u_left must not list u_right's wiring.
            let parent = match node.path.last() {
                Some(&Frame(file, ty)) => {
                    let Some((uri, doc)) = w.file(self, file) else {
                        return stale();
                    };
                    if !doc.types.contains_key(&ty) {
                        return stale();
                    }
                    Some((uri, ty))
                }
                None => None,
            };
            let s = s
                .doc
                .inherited(s.decl)
                .and_then(|p| self.interface(p))
                .unwrap_or(s);
            return if view == "flow" {
                self.flow_symbol(s, s.doc, None, parent)
            } else {
                self.trace_symbol(s, s.doc, None, parent)
            };
        }
        browser.render().unwrap_or_else(stale)
    }
}
