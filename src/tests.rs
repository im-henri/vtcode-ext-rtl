use super::*;

const TOP: &str = "file:///ws/core/top.sv";
const CHILD: &str = "file:///ws/core/rtl/alu.sv";
const HEADER: &str = "file:///ws/core/defs%20and%20constants.vh";
const SOURCE: &str = r#"`include "defs and constants.vh"
module top(input logic clk, reset);
  wire [31:0] data, sum;
  alu #(.WIDTH(32)) u_alu(.clk(clk), .in_data(data), .out_data(sum));
  assign data = `VALUE;
  // assign sum = nope;
  initial $display("data");
endmodule"#;

fn add(n: &mut Navigator, uri: &str, src: &str) {
    n.update(
        Update {
            uri: uri.into(),
            version: None,
            range: None,
            ..Default::default()
        },
        src,
    );
}

fn fixture() -> Navigator {
    let mut n = Navigator::default();
    add(&mut n, TOP, SOURCE);
    add(
        &mut n,
        CHILD,
        "module alu #(parameter WIDTH=8) (\n input logic clk,\n input [WIDTH-1:0] in_data,\n output logic [WIDTH-1:0] out_data);\n assign out_data=in_data;\nendmodule",
    );
    add(&mut n, "file:///ws/other/alu.sv", "module alu; endmodule");
    add(&mut n, HEADER, "`define VALUE 42");
    n
}

fn at(n: &mut Navigator, uri: &str, needle: &str, method: &str) -> Value {
    let text = &n.docs[uri].source;
    let offset = text
        .find(needle)
        .unwrap_or_else(|| panic!("missing {needle}"));
    let line = text[..offset].matches('\n').count();
    let col = text[..offset]
        .rsplit('\n')
        .next()
        .unwrap()
        .encode_utf16()
        .count();
    n.request(
        method,
        &json!({"textDocument":{"uri":uri},"position":{"line":line,"character":col}}),
    )
}

fn def(n: &mut Navigator, needle: &str) -> Value {
    at(n, TOP, needle, "textDocument/definition")
}

#[test]
fn distinguishes_child_ports_parent_signals_and_parameter_overrides() {
    let mut n = fixture();
    for (needle, uri, line) in [
        ("alu #", CHILD, 0),
        ("u_alu", CHILD, 0),
        ("WIDTH", CHILD, 0),
        ("clk(clk", CHILD, 1),
        ("clk),", TOP, 1),
        ("in_data", CHILD, 2),
        ("data),", TOP, 2),
        ("out_data", CHILD, 3),
        ("sum)", TOP, 2),
        ("VALUE", HEADER, 0),
    ] {
        let target = def(&mut n, needle);
        assert_eq!(target["uri"], uri, "{needle}");
        assert_eq!(target["range"]["start"]["line"], line, "{needle}");
    }
    let hover = at(&mut n, TOP, "data),", "textDocument/hover");
    let text = hover["contents"]["value"].as_str().unwrap();
    assert!(
        text.contains("32 bits") && text.contains("wire [31:0] data") && text.contains("top.sv:3")
    );
}

#[test]
fn resolves_quoted_relative_includes_and_file_links() {
    let mut n = fixture();
    assert_eq!(def(&mut n, "constants.vh")["uri"], HEADER);
    let links = at(&mut n, TOP, "include", "textDocument/documentLink");
    assert_eq!(links[0]["target"], HEADER);
    add(&mut n, CHILD, "`include \"../defs and constants.vh\"");
    assert_eq!(
        at(&mut n, CHILD, "defs", "textDocument/definition")["uri"],
        HEADER
    );
}

#[test]
fn references_ignore_comments_strings_and_unrelated_cores() {
    let mut n = fixture();
    let refs = at(&mut n, TOP, "data),", "textDocument/references");
    assert_eq!(refs.as_array().unwrap().len(), 3);
    let ports = at(&mut n, TOP, "in_data", "textDocument/references");
    assert_eq!(ports.as_array().unwrap().len(), 3);
    let highlights = at(&mut n, TOP, "in_data", "textDocument/documentHighlight");
    assert_eq!(highlights.as_array().unwrap().len(), 1);
    assert!(def(&mut n, "nope").is_null());
    assert!(def(&mut n, "data\"").is_null());
}

#[test]
fn editor_deltas_are_lazy_and_utf16_positions_are_exact() {
    let mut n = Navigator::default();
    let src = "module m; /* 😀 */ wire [15:0] old;\r\nassign old = 1;\r\nendmodule";
    add(&mut n, TOP, src);
    let col = src[..src.find("old").unwrap()].encode_utf16().count();
    assert_eq!(def(&mut n, "old =")["range"]["start"]["character"], col);
    for (v, at) in [src.find("old").unwrap(), src.rfind("old").unwrap()]
        .into_iter()
        .enumerate()
    {
        n.update(
            Update {
                uri: TOP.into(),
                version: Some(v as i32),
                range: Some([at, at + 3]),
                ..Default::default()
            },
            "new",
        );
    }
    assert_eq!(n.dirty.len(), 1);
    assert_eq!(def(&mut n, "new =")["range"]["start"]["character"], col);
    assert!(n.dirty.is_empty());
    assert!(!n.docs[TOP].uses.contains_key("old"));
    n.request(
        "textDocument/didClose",
        &json!({"textDocument":{"uri":TOP}}),
    );
    assert!(n.docs.is_empty() && n.globals.is_empty());
}

#[test]
fn scoped_names_and_hierarchical_signal_references() {
    let mut n = fixture();
    add(
        &mut n,
        TOP,
        "module first; wire x; endmodule\nmodule second; logic x; alu a();\nassign x = a.out_data;\nendmodule",
    );
    assert_eq!(def(&mut n, "x =")["range"]["start"]["line"], 1);
    assert_eq!(def(&mut n, "out_data")["uri"], CHILD);
}

#[test]
fn incomplete_buffers_do_not_break_indexing() {
    let mut n = Navigator::default();
    for end in 0..=SOURCE.len() {
        add(&mut n, TOP, &SOURCE[..end]);
        n.request("vtcode/sidebar", &json!({"textDocument":{"uri":TOP}}));
    }
}

#[test]
fn sidebar_summary_has_one_declaration_link_and_keeps_each_use_separate() {
    let mut n = fixture();
    let rows = at(&mut n, TOP, "data, sum", "vtcode/inspect");
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2]["openView"], "trace");
    assert_eq!(rows[2]["label"], "1 write · 1 read");
    assert!(rows[2].get("location").is_none());
    assert_eq!(rows[0]["label"], "top.sv");
    assert_eq!(rows[0]["detail"], "L3");
    assert!(rows[0].get("location").is_none());
    assert_eq!(rows[1]["kind"], "focus");
    assert_eq!(rows[1]["label"], "data");
    assert_eq!(rows[1]["detail"], "Signal · 32 bits");
    assert_eq!(rows[1]["location"]["uri"], TOP);
    assert!(
        rows[1]["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["title"] == "declaration")
    );
    let uses = trace_at(&n, TOP, "data, sum");
    for (kind, line) in [("write", 4), ("read", 3)] {
        assert!(
            uses.iter()
                .any(|r| r["kind"] == kind && r["location"]["range"]["start"]["line"] == line)
        );
    }
    for rows in [trace_at(&n, TOP, "in_data"), flow_at(&n, TOP, "in_data")] {
        assert_eq!(rows[1]["detail"], "Input · 32 bits");
        assert_eq!(rows[1]["location"]["uri"], CHILD);
    }
}

#[test]
fn outline_counts_read_sites_once_and_limits_high_fanout_work() {
    let mut n = Navigator::default();
    add(
        &mut n,
        TOP,
        "module demo(input a, output y); assign y = a ^ a; endmodule",
    );
    let rows = at(&mut n, TOP, "a,", "vtcode/inspect");
    assert_eq!(rows[2]["label"], "1 read");
    add(
        &mut n,
        TOP,
        &format!(
            "module demo(input a, output y); assign y = {}a; endmodule",
            "a ^ ".repeat(600)
        ),
    );
    let rows = at(&mut n, TOP, "a,", "vtcode/inspect");
    assert_eq!(rows[2]["label"], "Find reads and writes");
    assert_eq!(rows[2]["openView"], "trace");
}

#[test]
fn outline_and_hierarchy_are_actionable() {
    let mut n = fixture();
    for (view, name, uri) in [("design", "u_alu", TOP), ("hierarchy", "alu", CHILD)] {
        let rows = n.request(
            "vtcode/sidebar",
            &json!({"view":view,"textDocument":{"uri":TOP}}),
        );
        let row = rows
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["label"] == name)
            .unwrap();
        assert_eq!(row["location"]["uri"], uri);
    }
    let rows = at(&mut n, TOP, "in_data", "vtcode/inspect");
    assert_eq!(rows[1]["label"], "in_data");
    assert_eq!(rows[1]["location"]["uri"], CHILD);
}

#[test]
#[ignore = "set VTCODE_CPS_ROOT to a local tree of generated SystemVerilog"]
fn generated_designs() {
    fn walk(n: &mut Navigator, dir: &std::path::Path) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                if entry.file_name() != "rtl-samples" {
                    walk(n, &path);
                }
            } else if path.extension().is_some_and(|ext| ext == "sv") {
                add(
                    n,
                    &format!("file:///{}", path.to_string_lossy().replace('\\', "/")),
                    &std::fs::read_to_string(path).unwrap(),
                );
            }
        }
    }
    let mut n = Navigator::default();
    let now = std::time::Instant::now();
    walk(
        &mut n,
        &std::path::PathBuf::from(std::env::var_os("VTCODE_CPS_ROOT").unwrap()),
    );
    println!("{} files in {:?}", n.docs.len(), now.elapsed());
    let mut total = 0;
    let mut found = 0;
    let mut modules = 0;
    let mut misses = HashMap::<(&str, &str), usize>::new();
    let mut top = 0;
    let mut edge_count = 0;
    let mut invalid_count = 0;
    for (uri, doc) in &n.docs {
        edge_count += doc.edge_starts.len();
        if !doc.edge_starts.is_empty() {
            let clocks = n.clocks(uri, doc);
            assert_eq!(
                clocks[1]["detail"],
                doc.edge_starts.len().to_string(),
                "{uri}"
            );
            assert!(clocks.to_string().len() < 2 * 1024 * 1024);
        }
        let invalid = doc.select_warnings(uri);
        if !invalid.is_empty() {
            println!(
                "{} invalid selects in {}. First is {}",
                invalid.len(),
                filename(uri),
                invalid[0].label
            );
        }
        invalid_count += invalid.len();
        modules += doc.decls.iter().filter(|d| d.kind == "module").count();
        let is_top =
            filename(uri).starts_with("TOP_") && doc.source.contains("Decoder inst_Decoder");
        if is_top {
            top += 1;
            let overview = flow_at(&n, uri, "cps_actions;");
            let size = serde_json::to_vec(&overview).unwrap().len();
            let width = doc
                .decls
                .iter()
                .find(|d| doc.text(d.name) == "cps_actions")
                .and_then(|d| trace::fixed_width(doc, d))
                .unwrap() as usize;
            println!(
                "{}: {width} action bits, {size} bytes for Flow",
                filename(uri)
            );
            assert!(size < 2 * 1024 * 1024);
            let section = overview
                .iter()
                .position(|r| r["label"] == "Bit assignments")
                .unwrap();
            assert_eq!(overview[section]["detail"], width.to_string());
            let mut query = graph_params(&n, uri, "cps_actions;");
            let graph = advance(&n, &mut query, "cps_actions_o");
            assert!(graph.iter().any(|r| r["label"] == "Bit assignments"
                && r["detail"].as_str().and_then(|s| s.parse::<usize>().ok()) == Some(width)));
            assert!(graph.len() < 70);
            let graph_bytes = serde_json::to_vec(&graph).unwrap().len();
            assert!(graph_bytes < 64 * 1024);
            let all = advance(&n, &mut query, &format!("Show all {width}"));
            assert!(serde_json::to_vec(&all).unwrap().len() < 2 * 1024 * 1024);
            assert!(
                all.iter()
                    .any(|r| r["label"] == format!("cps_actions_o[{}]", width - 1))
            );
            println!(
                "{}: {graph_bytes} bytes for graph preview, {} rows after expansion",
                filename(uri),
                all.len()
            );
            for bit in 0..width {
                let row = &overview[section + 1 + bit];
                assert!(
                    row["label"]
                        .as_str()
                        .unwrap()
                        .starts_with(&format!("[{bit}] ")),
                    "{uri} {bit}"
                );
                let target = row["location"]["uri"].as_str().unwrap();
                assert!(target.starts_with(uri.rsplit_once('/').unwrap().0));
                assert!(target.ends_with("/control/Decoder.sv"));
            }
            let mut selected = HashSet::new();
            for &i in &doc.uses["cps_actions"] {
                if doc.text(i + 1) == "["
                    && doc.text(i + 3) == "]"
                    && let Ok(bit) = doc.text(i + 2).parse::<usize>()
                    && selected.insert(bit)
                {
                    let target = n.query(
                        "textDocument/definition",
                        &json!({"textDocument":{"uri":uri},
                        "position":doc.position(doc.tokens[i+2].start)}),
                    );
                    assert_eq!(
                        target,
                        overview[section + 1 + bit]["location"],
                        "{uri} [{bit}]"
                    );
                }
            }
            println!(
                "{}: verified {} distinct select jumps",
                filename(uri),
                selected.len()
            );
            let wiring = trace_at(&n, uri, "Decoder inst_Decoder");
            assert!(
                wiring
                    .iter()
                    .any(|r| r["kind"] == "input" && r["label"] == "clock")
            );
            let checks = n.checks(uri, doc);
            let issues = &checks[0]["detail"];
            println!("{}: {} issues in connection checks", filename(uri), issues);
            assert!(
                checks
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["label"] == "inst_Decoder" && r["meter"] == 100)
            );
            if filename(uri) == "TOP_basecore_RV.sv" {
                let signal = trace_at(&n, uri, "cps_actions;");
                let flow = flow_at(&n, uri, "cps_actions;");
                assert!(flow.iter().any(|r| r["label"] == "fu_alu1_arg1"));
                assert!(flow.iter().any(|r| r["label"] == "Decoder.cps_actions_o"));
                let clocks = n.clocks(uri, doc);
                assert!(
                    clocks
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|r| r["label"] == "Decoder")
                );
                assert!(flow.iter().any(|r| r["label"] == "[3] andi@stage2"));
                let focused = flow_at(&n, uri, "cps_actions[3]");
                assert!(focused.iter().any(|r| r["label"] == "cps_is_andi_s2"));
                let target = &focused[0]["actions"][0]["action"]["location"];
                let path = target["uri"].as_str().unwrap();
                assert!(path.ends_with("/basecore_RV/control/Decoder.sv"));
                let line = target["range"]["start"]["line"].as_u64().unwrap() as usize;
                assert!(
                    n.docs[path]
                        .source
                        .lines()
                        .nth(line)
                        .unwrap()
                        .contains("assign cps_actions_o[3]")
                );
                let edge = flow.iter().find(|r| r["label"] == "fu_alu1_arg1").unwrap();
                let start = edge["actions"][0]["action"]["location"]["range"]["start"]["line"]
                    .as_u64()
                    .unwrap() as usize;
                assert!(
                    doc.source
                        .lines()
                        .nth(start)
                        .unwrap()
                        .contains("assign fu_alu1_arg1")
                );
                assert!(
                    signal
                        .iter()
                        .any(|r| r["kind"] == "write" && r["label"] == "Decoder.cps_actions_o")
                );
                assert!(signal.iter().any(|r| r["kind"] == "read"
                    && r["label"].as_str().unwrap().contains("fu_alu1_arg1")));
            }
        }
        for (&i, &ty) in &doc.connections {
            total += 1;
            if let Some(resolved) = n.resolve(uri, doc, i) {
                found += 1;
                if is_top {
                    assert!(
                        resolved.uri.starts_with(uri.rsplit_once('/').unwrap().0),
                        "{uri} -> {}",
                        resolved.uri
                    );
                }
            } else {
                *misses.entry((doc.text(ty), doc.text(i))).or_default() += 1;
            }
        }
    }
    println!(
        "{modules} modules, {found}/{total} named connections resolved; {} distinct misses",
        misses.len()
    );
    println!("{:?}", misses.iter().take(12).collect::<Vec<_>>());
    println!("{edge_count} edge controls, {invalid_count} invalid selects");
    assert!(top >= 3);
    assert!(found * 100 >= total * 98 && total > 1000);
}

#[test]
fn workspace_search_and_comma_declarations() {
    let mut n = fixture();
    let result = n.request("workspace/symbol", &json!({"query":"SUM"}));
    assert_eq!(result[0]["name"], "sum");
    assert_eq!(result[0]["location"]["uri"], TOP);
    let hover = at(&mut n, TOP, "sum)", "textDocument/hover");
    assert!(
        hover["contents"]["value"]
            .as_str()
            .unwrap()
            .starts_with("wire [31:0] sum")
    );
}

#[test]
fn connected_signal_is_a_jump_in_both_directions() {
    let mut n = fixture();
    for (needle, destination, peer) in [
        ("in_data", TOP, "top.data"),
        ("data),", CHILD, "alu.in_data"),
    ] {
        let rows = at(&mut n, TOP, needle, "vtcode/inspect");
        let target = rows
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["detail"] == "connected")
            .unwrap();
        assert_eq!(target["label"], peer);
        assert_eq!(target["location"]["uri"], destination);
        let hover = at(&mut n, TOP, needle, "textDocument/hover");
        assert!(hover["contents"]["value"].as_str().unwrap().contains(peer));
    }
}

fn trace_at(n: &Navigator, uri: &str, needle: &str) -> Vec<Value> {
    let doc = &n.docs[uri];
    let pos = doc.position(doc.source.find(needle).unwrap());
    n.query(
        "vtcode/inspect",
        &json!({"view":"trace","textDocument":{"uri":uri},"position":pos}),
    )
    .as_array()
    .unwrap()
    .clone()
}

#[test]
fn trace_follows_directions_and_cross_file_connections() {
    let n = fixture();
    let data = trace_at(&n, TOP, "data, sum");
    assert!(
        data.iter().any(
            |r| r["kind"] == "write" && r["label"].as_str().unwrap().starts_with("assign data")
        )
    );
    assert!(
        data.iter()
            .any(|r| r["kind"] == "read" && r["label"] == "alu.in_data")
    );
    let sum = trace_at(&n, TOP, "sum;");
    assert!(
        sum.iter()
            .any(|r| r["kind"] == "write" && r["label"] == "alu.out_data")
    );
    let parents = trace_at(&n, CHILD, "in_data");
    assert!(
        parents
            .iter()
            .any(|r| r["label"] == "u_alu · data" && r["location"]["uri"] == TOP)
    );
    let ports = trace_at(&n, TOP, "u_alu");
    assert!(
        ports
            .iter()
            .any(|r| r["label"] == "Named ports" && r["detail"] == "3")
    );
    assert!(
        ports
            .iter()
            .any(|r| r["kind"] == "output" && r["label"] == "out_data")
    );
    let output = ports.iter().find(|r| r["label"] == "out_data").unwrap();
    assert_eq!(output["detail"], "32b · sum");
    assert_eq!(output["location"]["range"]["start"]["line"], 3);
    assert!(
        output["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["title"] == "Go to local signal"
                && a["action"]["location"]["range"]["start"]["line"] == 2)
    );
    assert!(!ports.iter().any(|r| r["label"] == "sum"));
}

#[test]
fn writes_include_bit_selects_and_exclude_comparisons() {
    let mut n = Navigator::default();
    add(
        &mut n,
        TOP,
        "module t;\nreg [7:0] q;\nalways begin\n if(q <= 3) q[2] <= 0;\n if(q == 0) q = 2;\nend\nendmodule",
    );
    let rows = trace_at(&n, TOP, "q;");
    for kind in ["write", "read"] {
        assert_eq!(
            rows.iter().filter(|r| r["kind"] == kind).count(),
            2,
            "{rows:?}"
        );
    }
    let ranges = n.docs[TOP].folds();
    assert_eq!(
        ranges,
        json!([{"startLine":0,"endLine":6},{"startLine":2,"endLine":5}])
    );
}

#[test]
fn connection_checks_only_compare_known_net_widths() {
    let mut n = fixture();
    add(
        &mut n,
        TOP,
        "module t; wire [3:0] a; alu u(.in_data(a), .clk(a), .clk(a[1]), .out_data(), .typo(a)); missing u2(); endmodule",
    );
    let rows = n.checks(TOP, &n.docs[TOP]);
    let rows = rows.as_array().unwrap();
    for label in [
        "Width differences",
        "Duplicate bindings",
        "Open connections",
        "Unresolved",
    ] {
        let r = rows.iter().find(|r| r["label"] == label).unwrap();
        assert_eq!(r["detail"], if label == "Unresolved" { "2" } else { "1" });
    }
    assert!(
        rows.iter()
            .filter(|r| matches!(r["kind"].as_str(), Some("warning" | "error" | "info")))
            .all(|r| r["location"]["uri"] == TOP)
    );
}

#[test]
fn completion_filters_bound_ports_and_respects_scopes() {
    let mut n = fixture();
    for (text, expected) in [
        ("module t; alu u(.clk(a), .", vec!["in_data", "out_data"]),
        ("module t; alu u(.clk(a), .out", vec!["out_data"]),
        ("module t; alu #(.W", vec!["WIDTH"]),
        ("module t; logic value; assign value = val", vec!["value"]),
    ] {
        add(&mut n, TOP, text);
        let result = n.complete(TOP, &n.docs[TOP], 0, text.len());
        let names: Vec<_> = result["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["label"].as_str().unwrap())
            .collect();
        assert_eq!(names, expected, "{text}");
    }
}

#[test]
fn semantic_tokens_use_standard_roles_and_utf16_deltas() {
    let mut n = fixture();
    add(
        &mut n,
        TOP,
        "module t;\n/* 😀 */ logic count; assign count = 0;\nendmodule",
    );
    let tokens = n.docs[TOP].semantic_tokens();
    let data = tokens["data"].as_array().unwrap();
    assert_eq!(data.len(), 15);
    assert_eq!(data[0..5], *json!([0, 7, 1, 0, 1]).as_array().unwrap());
    assert_eq!(data[5..10], *json!([1, 15, 5, 5, 1]).as_array().unwrap());
    assert_eq!(data[10..15], *json!([0, 14, 5, 5, 0]).as_array().unwrap());
    let hover = at(&mut n, TOP, "count;", "textDocument/hover");
    assert_eq!(hover["vtcodeRows"][0]["kind"], "signal");
}

fn flow_at(n: &Navigator, uri: &str, needle: &str) -> Vec<Value> {
    let doc = &n.docs[uri];
    let position = doc.position(doc.source.find(needle).unwrap());
    n.query(
        "vtcode/inspect",
        &json!({"view":"flow","textDocument":{"uri":uri},"position":position}),
    )
    .as_array()
    .unwrap()
    .clone()
}

#[test]
fn flow_is_lazy_scope_local_and_refreshes_after_edits() {
    let mut n = Navigator::default();
    let src = "module example(input logic a,b,sel, output logic y); logic tmp, q; assign tmp = sel ? a : b; always @(posedge sel) q <= tmp; assign y = tmp | tmp; endmodule\nmodule other; logic tmp, z; assign z = tmp; endmodule";
    add(&mut n, TOP, src);
    assert!(n.docs[TOP].flow.get().is_none());
    let rows = flow_at(&n, TOP, "tmp,");
    assert!(n.docs[TOP].flow.get().is_some());
    for name in ["sel", "a", "b", "y", "q"] {
        let edges: Vec<_> = rows.iter().filter(|r| r["label"] == name).collect();
        assert_eq!(edges.len(), 1, "{rows:?}");
        assert_eq!(edges[0]["actions"][0]["action"]["location"]["uri"], TOP);
    }
    assert!(rows.iter().all(|r| r["label"] != "z"));
    assert!(
        rows.iter()
            .any(|r| r["label"] == "q" && r["kind"] == "register")
    );
    let start = src.find("sel ?").unwrap();
    n.update(
        Update {
            uri: TOP.into(),
            version: Some(2),
            range: Some([start, start + 11]),
            ..Default::default()
        },
        "b",
    );
    let _ = def(&mut n, "tmp,");
    assert!(n.docs[TOP].flow.get().is_none());
    let updated = flow_at(&n, TOP, "tmp,");
    assert!(updated.iter().all(|r| r["label"] != "a"));
    assert!(updated.iter().any(|r| r["label"] == "b"));
}

#[test]
fn flow_crosses_instance_ports_with_working_return_targets() {
    let n = fixture();
    let local = flow_at(&n, TOP, "data, sum");
    assert!(
        local
            .iter()
            .any(|r| r["label"] == "alu.in_data" && r["location"]["uri"] == CHILD)
    );
    let remote = flow_at(&n, CHILD, "in_data");
    assert!(
        remote
            .iter()
            .any(|r| r["label"] == "out_data" && r["kind"] == "downstream")
    );
    let home = remote.iter().find(|r| r["location"]["uri"] == TOP).unwrap();
    assert_eq!(
        home["actions"][0]["action"]["location"]["range"]["start"]["line"],
        2
    );
    let at = &home["location"]["range"]["start"];
    let result = n.query(
        "textDocument/definition",
        &json!({"textDocument":{"uri":TOP},"position":at}),
    );
    assert_eq!(result["uri"], TOP);
    assert_eq!(result["range"]["start"]["line"], 2);
}

#[test]
fn module_template_is_ordered_and_keeps_only_the_interface() {
    let mut n = fixture();
    let items = at(&mut n, TOP, "u_alu", "vtcode/inspect");
    let template = items[1]["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["title"] == "instance template")
        .unwrap();
    assert_eq!(
        template["action"]["copy"],
        "alu #(\n    .WIDTH(WIDTH)\n) u_alu (\n    .clk(clk),\n    .in_data(in_data),\n    .out_data(out_data)\n);"
    );
}

#[test]
fn literal_inspection_handles_width_sign_unknowns_and_truncation() {
    let mut n = Navigator::default();
    add(
        &mut n,
        TOP,
        "module t; assign a=8'shF_F; assign b=4'h12; assign c=8'bxx00_zz11; endmodule",
    );
    let items = at(&mut n, TOP, "8'sh", "vtcode/inspect");
    assert_eq!(items[1]["label"], "-1");
    assert_eq!(items[2]["label"], "255");
    assert_eq!(items[4]["actions"][0]["action"]["copy"], "11111111");
    let hover = at(&mut n, TOP, "4'h12", "textDocument/hover");
    assert!(
        hover["contents"]
            .as_str()
            .unwrap()
            .contains("High bits truncated")
    );
    let unknown = at(&mut n, TOP, "8'bxx", "textDocument/hover");
    assert!(
        unknown["contents"]
            .as_str()
            .unwrap()
            .contains("High impedance")
    );
    assert!(literals::describe("256'h1", "vtcode/inspect").is_none());
    assert!(literals::describe("0'sd5", "textDocument/hover").is_none());
}

#[test]
fn hints_group_named_bindings_in_the_requested_viewport() {
    let mut n = Navigator::default();
    add(
        &mut n,
        CHILD,
        "module alu(input clk, input [7:0] a, output [7:0] y); endmodule",
    );
    add(
        &mut n,
        TOP,
        "module t;\n alu u(\n .clk(clk),\n .a(data),\n .y());\n alu v(.clk(clk), .a(data), .y());\nendmodule",
    );
    let hints=n.query("textDocument/inlayHint",&json!({"textDocument":{"uri":TOP},"range":{"start":{"line":3,"character":0},"end":{"line":6,"character":0}}}));
    assert_eq!(hints.as_array().unwrap().len(), 3);
    assert_eq!(
        hints[2]["label"],
        "→ in · 1b  clk  │  → in · 8b  a  │  ← out · open  y"
    );
    assert_eq!(hints[0]["label"], "→ in · 8b");
    assert_eq!(hints[0]["position"]["line"], 3);
    assert_eq!(hints[1]["label"], "← out · open");
}

#[test]
fn omitted_inputs_skip_wildcards_and_unfinished_instances() {
    let mut n = fixture();
    for (instance, expected) in [
        ("alu u(.clk(clk));", true),
        ("alu u(.clk(clk), .*);", false),
        ("alu u(.clk(clk),", false),
        ("alu u(clk,x,y);", false),
    ] {
        add(&mut n, TOP, &format!("module top; {instance} endmodule"));
        let checks = n.checks(TOP, &n.docs[TOP]);
        let issue = checks
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["label"] == "u.in_data");
        assert_eq!(issue.is_some(), expected, "{instance}");
        if let Some(item) = issue {
            assert_eq!(item["actions"][0]["action"]["location"]["uri"], CHILD);
            assert_eq!(item["actions"][1]["action"]["copy"], ".in_data(in_data)");
        }
    }
}

#[test]
fn implicit_named_ports_have_a_local_and_a_remote_endpoint() {
    let mut n = fixture();
    add(&mut n, TOP, "module top(input clk); alu u(.clk); endmodule");
    assert_eq!(def(&mut n, "clk); endmodule")["uri"], CHILD);
    let hover = at(&mut n, TOP, "clk); endmodule", "textDocument/hover");
    assert!(
        hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("top.clk")
    );
    let refs = at(&mut n, TOP, "clk); alu", "textDocument/references");
    assert_eq!(refs.as_array().unwrap().len(), 2);
    assert!(
        flow_at(&n, TOP, "clk); alu")
            .iter()
            .any(|r| r["label"] == "alu.clk")
    );
    assert!(
        trace_at(&n, TOP, "clk); alu")
            .iter()
            .any(|r| r["kind"] == "read" && r["label"] == "alu.clk")
    );
}

#[test]
fn follow_literal_selects_through_reversed_and_offset_bindings() {
    let mut n = Navigator::default();
    let src = "module top; wire [15:8] bus; alu u(.data(bus[13:10])); wire y; assign y = bus[11]; wire z; assign z = bus[12]; endmodule";
    add(&mut n, TOP, src);
    let child = "module alu(output [0:3] data, input enable);\n// bit two\nassign data[2]=enable;\nassign data[1]=0;\nendmodule";
    add(&mut n, CHILD, child);
    assert_eq!(def(&mut n, "bus[11]")["uri"], TOP);
    let target = def(&mut n, "11]");
    assert_eq!(target["uri"], CHILD);
    assert_eq!(target["range"]["start"]["line"], 2);
    let hover = at(&mut n, TOP, "11]", "textDocument/hover");
    assert!(
        hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("bit two")
    );
    let rows = flow_at(&n, TOP, "bus[11]");
    assert!(rows.iter().any(|r| r["label"] == "enable"));
    assert!(
        rows.iter()
            .all(|r| !r["label"].as_str().unwrap().contains("bus[12]"))
    );
    assert_eq!(rows[0]["actions"][0]["action"]["location"], target);
    let offset = child.find("2]").unwrap();
    n.update(
        Update {
            uri: CHILD.into(),
            version: Some(2),
            range: Some([offset, offset + 1]),
            ..Default::default()
        },
        "0",
    );
    assert_eq!(def(&mut n, "11]")["uri"], TOP);
    assert_eq!(def(&mut n, "12]")["uri"], CHILD);
}

#[test]
fn partial_or_multiple_drivers_do_not_steal_definition() {
    let mut n = Navigator::default();
    add(
        &mut n,
        TOP,
        "module t; wire [7:0] bus;\nassign bus[3:0]=4'd1;\nassign bus[1]=1'b0;\nwire [7:0] y = bus[7:0]; wire a=bus[1]; wire b=bus[2]; endmodule",
    );
    for needle in ["7:0]; wire a", "1]; wire b"] {
        assert_eq!(def(&mut n, needle)["range"]["start"]["line"], 0);
    }
    assert_eq!(def(&mut n, "2];")["range"]["start"]["line"], 1);
    let rows = trace_at(&n, TOP, "bus[1]; wire b");
    assert_eq!(rows.iter().filter(|r| r["kind"] == "write").count(), 2);
}

#[test]
fn invalid_selects_skip_arrays_and_dynamic_indices() {
    let mut n = Navigator::default();
    add(
        &mut n,
        TOP,
        "module t; wire [0:7] bus; wire [3:0] arr[0:31]; wire [N:0] unknown; assign a=bus[8] | bus[5:3] | bus[3:5] | arr[7] | unknown[42] | bus[idx]; endmodule",
    );
    let rows = n.checks(TOP, &n.docs[TOP]);
    let warnings: Vec<_> = rows
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == "warning")
        .map(|r| r["label"].as_str().unwrap())
        .collect();
    assert_eq!(warnings, ["bus[8]", "bus[5:3]"]);
    let hover = at(&mut n, TOP, "bus[8]", "textDocument/hover");
    assert_eq!(hover["vtcodeRows"][1]["kind"], "warning");
}

#[test]
fn clocked_writes_track_branch_conditions_and_scope() {
    let mut n = Navigator::default();
    let src = "module m(input clk, rst_n, en, d, output logic q); logic plain;
always_ff @(posedge clk or negedge rst_n) begin : ff
 if(!rst_n) q <= 0;
 else if(en) begin
   if (d <= q) q <= d;
 end
end
always_comb plain = q;
endmodule
module other(input clk, output reg q); always @(negedge clk) q <= 1; endmodule";
    add(&mut n, TOP, src);
    let doc = &n.docs[TOP];
    assert!(doc.clocks.get().is_none());
    let clocks = n.query(
        "vtcode/sidebar",
        &json!({"view":"clocks","textDocument":{"uri":TOP}}),
    );
    assert!(doc.clocks.get().is_some());
    assert_eq!(clocks[1]["detail"], "2");
    assert_eq!(clocks[2]["detail"], "2");
    assert_eq!(clocks[4]["actions"][2]["title"], "Go to rst_n");
    assert!(!clocks.to_string().contains("plain"));
    let trace = trace_at(&n, TOP, "q); logic");
    assert_eq!(trace.iter().filter(|r| r["kind"] == "register").count(), 2);
    for label in [
        "posedge clk or negedge rst_n",
        "!rst_n",
        "!(!rst_n)",
        "en",
        "d <= q",
    ] {
        assert!(
            trace.iter().any(|r| r["label"] == label),
            "{label}: {trace:?}"
        );
    }
    assert!(trace.iter().all(|r| r["label"] != "negedge clk"));
    let hover = at(&mut n, TOP, "q); logic", "textDocument/hover");
    assert!(
        hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("posedge clk")
    );
    let hover = at(&mut n, TOP, "plain;", "textDocument/hover");
    assert!(!hover.to_string().contains("posedge"));
    add(
        &mut n,
        TOP,
        &src.replace("always_ff @(posedge clk or negedge rst_n)", "always_comb"),
    );
    assert!(n.docs[TOP].clocks.get().is_none());
    assert!(
        !trace_at(&n, TOP, "q); logic")
            .iter()
            .any(|r| r["kind"] == "clock")
    );
}

#[test]
fn clock_child_navigation_and_case_loops_handle_partial_source() {
    let mut n = Navigator::default();
    add(&mut n, TOP, "module t; alu a(); alu b(); endmodule");
    add(
        &mut n,
        CHILD,
        "module alu(input clk, state); reg [3:0] q; reg v;
always @(posedge clk) begin
  case (state)
  1: for (int i=0;i<4;i=i+1) q[i]<=1;
  default: v<=0;
  endcase
end
endmodule
module other; always_ff @(posedge clk) begin if (",
    );
    let child = n.clocks(TOP, &n.docs[TOP]);
    assert_eq!(child[4]["label"], "alu · a");
    assert_eq!(child[5]["label"], "alu · b");
    assert_eq!(child[4]["location"]["uri"], CHILD);
    assert_eq!(child[4]["location"]["range"]["start"]["line"], 1);
    assert_eq!(child.as_array().unwrap().len(), 6);
    assert!(n.docs[CHILD].clocks.get().is_none());
    let rows = n.clocks(CHILD, &n.docs[CHILD]);
    assert_eq!(rows[2]["detail"], "2", "{rows}");
}

#[test]
fn bit_index_references_are_narrower_than_bus_references() {
    let mut n = Navigator::default();
    add(
        &mut n,
        TOP,
        "module t; wire [7:0] bus;
alu u(.y(bus));
wire x = bus[2];
wire [2:0] y = bus[4:2];
wire z = bus[5];
endmodule",
    );
    add(
        &mut n,
        CHILD,
        "module alu(output [7:0] y);
 assign y[2]=0;
 assign y[5]=1;
endmodule",
    );
    let refs = at(&mut n, TOP, "2];", "textDocument/references");
    assert_eq!(refs.as_array().unwrap().len(), 5);
    assert_eq!(refs[0]["uri"], CHILD);
    assert_eq!(refs[0]["range"]["start"]["line"], 1);
    let doc = &n.docs[TOP];
    let refs = n.query(
        "textDocument/references",
        &json!({"position":doc.position(doc.source.find("2];").unwrap()),
        "context":{"includeDeclaration":false},"textDocument":{"uri":TOP}}),
    );
    assert_eq!(refs.as_array().unwrap().len(), 4);
    let hl = at(&mut n, TOP, "2];", "textDocument/documentHighlight");
    assert_eq!(hl.as_array().unwrap().len(), 4);
    assert_eq!(hl[2]["range"]["end"]["character"], 15);
    assert_eq!(hl[3]["range"]["start"]["line"], 3);
    let full = at(&mut n, TOP, "bus[2]", "textDocument/documentHighlight");
    assert_eq!(full.as_array().unwrap().len(), 5);
}

#[test]
fn port_checks_and_hints_compare_only_known_select_widths() {
    let mut n = Navigator::default();
    add(
        &mut n,
        TOP,
        "module t; wire [15:0] bus;
alu u(
 .a(bus[3:0]),
 .b(bus[10:3]),
 .c(bus[3:0] + 1),
 .d(bus[N:0]));
endmodule",
    );
    add(&mut n, CHILD, "module alu(input [7:0] a,b,c,d); endmodule");
    let hints=n.query("textDocument/inlayHint",&json!({"textDocument":{"uri":TOP},"range":{"start":{"line":0,"character":0},"end":{"line":6,"character":0}}}));
    assert_eq!(hints[0]["label"], "→ in · 8b vs 4b");
    for i in 1..4 {
        assert_eq!(hints[i]["label"], "→ in · 8b");
    }
    let checks = n.checks(TOP, &n.docs[TOP]);
    assert_eq!(checks[0]["detail"], "1");
    assert_eq!(checks[5]["actions"][0]["action"]["location"]["uri"], CHILD);
}

#[test]
fn clock_bindings_distinguish_repeated_instances_and_compound_events() {
    let mut n = Navigator::default();
    add(
        &mut n,
        TOP,
        "module t(input sys, aux); alu u(.clk(sys)); alu v(.clk(aux)); endmodule",
    );
    add(
        &mut n,
        CHILD,
        "module alu(input clk); reg q; always @(posedge clk) q<=0; endmodule",
    );
    let clocks = n.clocks(TOP, &n.docs[TOP]);
    let titles: Vec<_> = clocks
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == "section")
        .map(|r| r["label"].as_str().unwrap())
        .collect();
    assert!(
        titles.contains(&"posedge sys · children") && titles.contains(&"posedge aux · children")
    );
    assert_eq!(clocks[4]["actions"][1]["action"]["location"]["uri"], TOP);
    add(
        &mut n,
        CHILD,
        "module alu(input clk,rst); reg q; always @(posedge clk or negedge rst) q<=0; endmodule",
    );
    let clocks = n.clocks(TOP, &n.docs[TOP]);
    assert_eq!(clocks[3]["label"], "Other child controls");
}

#[test]
fn bit_rows_preserve_multiline_metadata_and_exact_rhs() {
    let mut n = Navigator::default();
    add(
        &mut n,
        TOP,
        "module t(input a,b,output [7:0] y);
// Bit 7: enable
// Instructions: long_instruction_name,
//   second,
//   third,
//   fourth
// Effects: q
assign y[7] = f(a,b), y[6] = a;
endmodule",
    );
    let rows = flow_at(&n, TOP, "y);");
    let bit = rows
        .iter()
        .find(|r| r["label"] == "[7] long_instruction_name, second, third, fourth")
        .unwrap();
    assert_eq!(bit["actions"][0]["action"]["copy"], "f(a,b)");
    let rows = flow_at(&n, TOP, "y[7]");
    assert_eq!(rows[0]["kind"], "focus");
    let note = rows.iter().find(|r| r["label"] == "Effects: q").unwrap();
    assert_eq!(
        note["location"]["range"]["start"],
        json!({"line":6,"character":3})
    );
    let group = rows.iter().find(|r| r["label"] == "Driver notes").unwrap();
    assert_eq!(group["collapsed"], true);
    let code = rows.iter().find(|r| r["kind"] == "code").unwrap();
    assert_eq!(
        code["location"]["range"]["start"],
        json!({"line":7,"character":14})
    );
    let driver = rows.iter().find(|r| r["kind"] == "write").unwrap();
    assert_eq!(driver["label"], "Driver · top.sv");
    assert_eq!(
        driver["location"]["range"]["start"],
        json!({"line":7,"character":7})
    );
    assert!(rows.iter().all(|r| r["label"] != "y"));
}

#[test]
fn partial_event_and_select_edits_are_safe() {
    let mut n = Navigator::default();
    let source = "module t(input clk,en, output reg [7:0] bus); always_ff @(posedge clk) begin if (en) bus[3:0] <= bus[7:4]; else bus[2] <= 0; end endmodule";
    for i in 0..=source.len() {
        add(&mut n, TOP, &source[..i]);
        let d = &n.docs[TOP];
        n.clocks(TOP, d);
        n.checks(TOP, d);
        if i > 0 {
            let params =
                json!({"textDocument":{"uri":TOP},"view":"flow","position":d.position(i-1)});
            n.query("vtcode/inspect", &params);
            n.query("textDocument/hover", &params);
        }
    }
}

fn graph_params(n: &Navigator, uri: &str, needle: &str) -> Value {
    let d = &n.docs[uri];
    json!({"view":"graph","textDocument":{"uri":uri},"position":d.position(d.source.find(needle).unwrap()),"trail":[],"expanded":[]})
}
fn graph_rows(n: &Navigator, q: &Value) -> Vec<Value> {
    n.query("vtcode/inspect", q).as_array().unwrap().clone()
}
fn advance(n: &Navigator, q: &mut Value, label: &str) -> Vec<Value> {
    let rows = graph_rows(n, q);
    let next = rows
        .iter()
        .find(|r| r["label"] == label && r["navigation"]["push"].is_string())
        .unwrap_or_else(|| panic!("missing {label} in {rows:?}"));
    q["trail"]
        .as_array_mut()
        .unwrap()
        .push(next["navigation"]["push"].clone());
    graph_rows(n, q)
}

#[test]
fn graph_follows_concrete_instance_through_nested_modules() {
    let mut n = Navigator::default();
    let leaf = "file:///ws/core/leaf.sv";
    add(
        &mut n,
        leaf,
        "module leaf(input i,output o); assign o=i; endmodule",
    );
    add(
        &mut n,
        CHILD,
        "module alu(input a,output y); leaf sub(.i(a),.o(y)); endmodule",
    );
    add(
        &mut n,
        TOP,
        "module top(input x,z, output sum,prod); alu first(.a(x),.y(sum)); alu second(.a(z),.y(prod)); endmodule",
    );
    let mut q = graph_params(&n, TOP, "prod)");
    assert!(n.docs[CHILD].flow.get().is_none());
    graph_rows(&n, &q);
    assert!(n.docs[CHILD].flow.get().is_none());
    assert!(n.docs[leaf].wiring.get().is_none());
    for name in ["y", "o", "i", "a"] {
        advance(&n, &mut q, name);
    }
    let rows = graph_rows(&n, &q);
    assert!(rows.iter().any(|r| r["label"] == "z"));
    assert!(!rows.iter().any(|r| r["label"] == "x"));
    let focus = rows.iter().find(|r| r["kind"] == "focus").unwrap();
    assert!(
        focus["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["action"]["copy"] == "second.a")
    );
    for view in ["trace", "flow"] {
        let mut linked = q.clone();
        linked["view"] = json!(view);
        let rows = n.request("vtcode/inspect", &linked);
        let rows = rows.as_array().unwrap();
        assert!(rows.iter().any(|r| {
            r["label"] == "a"
                && r["sourceLine"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("module alu("))
        }));
        assert!(
            rows.iter().any(|r| r["label"] == "second · z"),
            "{view}: {rows:?}"
        );
        assert!(!rows.iter().any(|r| r["label"] == "first · x"));
    }
    let rows = graph_rows(&n, &graph_params(&n, CHILD, "a,output"));
    assert!(
        rows.iter()
            .any(|r| r["label"] == "x" && r["detail"] == "first")
    );
    assert!(
        rows.iter()
            .any(|r| r["label"] == "z" && r["detail"] == "second")
    );
    let rows = graph_rows(&n, &graph_params(&n, TOP, "a(z)"));
    assert!(rows.iter().any(|r| r["label"] == "z"));
    assert!(!rows.iter().any(|r| r["label"] == "x"));
}

#[test]
fn graph_expands_only_requested_paths_and_stops_at_feedback() {
    let mut n = Navigator::default();
    add(
        &mut n,
        TOP,
        "module t(input clk,en); reg a; wire b,c; always_ff @(posedge clk) if(en) a<=b; assign b=c; assign c=a; endmodule",
    );
    let mut q = graph_params(&n, TOP, "a;");
    let rows = graph_rows(&n, &q);
    assert!(rows.iter().any(|r| r["label"] == "posedge clk"));
    assert!(
        rows.iter()
            .any(|r| r["label"] == "en" && r["kind"] == "control")
    );
    assert!(
        rows.iter()
            .any(|r| r["label"] == "b" && r["kind"] == "register")
    );
    for (depth, name) in [(0, "b"), (1, "c")] {
        let rows = graph_rows(&n, &q);
        let branch = rows
            .iter()
            .find(|r| {
                r["label"] == name
                    && r["depth"].as_u64().unwrap_or_default() == depth
                    && r["branch"].is_string()
            })
            .unwrap()["branch"]
            .clone();
        q["expanded"].as_array_mut().unwrap().push(branch);
    }
    let rows = graph_rows(&n, &q);
    assert!(rows.iter().any(|r| r["label"] == "a"
        && r["kind"] == "cycle"
        && r["depth"] == 2
        && r["branch"].is_null()));
    assert_eq!(rows.iter().filter(|r| r["label"] == "c").count(), 2);
    q["expanded"] = json!([]);
    advance(&n, &mut q, "b");
    let rows = advance(&n, &mut q, "c");
    assert!(
        rows.iter()
            .any(|r| r["label"] == "a" && r["kind"] == "cycle" && r["navigation"]["back"] == 2)
    );
}

#[test]
fn graph_token_invalidation_and_incomplete_netlists() {
    let mut n = Navigator::default();
    let src = "module t(input [7:0] bus,output q); assign q=bus[4]; endmodule";
    add(&mut n, TOP, src);
    let mut q = graph_params(&n, TOP, "q);");
    advance(&n, &mut q, "bus[4]");
    add(&mut n, TOP, src);
    assert!(graph_rows(&n, &q).iter().any(|r| r["kind"] == "focus"));
    let i = src.find("4]").unwrap();
    n.update(
        Update {
            uri: TOP.into(),
            version: Some(2),
            range: Some([i, i + 1]),
            ..Default::default()
        },
        "3",
    );
    assert_eq!(graph_rows(&n, &q)[0]["kind"], "warning");
    q["trail"] = json!([]);
    assert!(graph_rows(&n, &q).iter().any(|r| r["label"] == "bus[3]"));
    q["trail"] = json!(["malformed"]);
    assert_eq!(graph_rows(&n, &q)[1]["navigation"]["back"], 1);
    let src = "module t(input [3:0] bus); alu u(.a(bus[2:1]),.b(bus[3] & bus[1])); endmodule";
    for i in 0..=src.len() {
        add(&mut n, TOP, &src[..i]);
        if src[..i].contains("bus") {
            graph_rows(&n, &graph_params(&n, TOP, "bus"));
        }
    }
}

#[test]
fn graph_fanout_is_bounded_until_explicit_expansion() {
    let mut n = Navigator::default();
    let mut src = String::from("module t(input shared);\n");
    for i in 0..350 {
        src.push_str(&format!("wire v{i}; assign v{i}=shared;\n"));
    }
    src.push_str("endmodule");
    add(&mut n, TOP, &src);
    let mut q = graph_params(&n, TOP, "shared");
    let rows = graph_rows(&n, &q);
    assert!(rows.len() < 20);
    assert!(serde_json::to_vec(&rows).unwrap().len() < 20000);
    let rows = advance(&n, &mut q, "Show all 350");
    assert_eq!(
        rows.iter().filter(|r| r["kind"] == "downstream").count(),
        350
    );
}

#[test]
fn graph_bit_numbering_survives_registers_and_aliases() {
    let mut n = Navigator::default();
    add(
        &mut n,
        TOP,
        "module top(input [7:0] src,input clk); wire [15:8] bus; alu u(.d(src[6:3]),.y(bus[13:10]),.clk(clk)); wire result=bus[11]; endmodule",
    );
    add(
        &mut n,
        CHILD,
        "module alu(input [0:3] d, output [0:3] y,input clk); reg [3:0] q; always @(posedge clk) q<=d; assign y=q; endmodule",
    );
    let mut q = graph_params(&n, TOP, "11]");
    for name in ["y[2]", "q[1]", "d[2]", "src[4]"] {
        let rows = advance(&n, &mut q, name);
        assert!(
            rows.iter()
                .any(|r| r["kind"] == "focus" && r["label"] == name)
        );
        for view in ["trace", "flow"] {
            let mut linked = q.clone();
            linked["view"] = json!(view);
            let rows = graph_rows(&n, &linked);
            assert_eq!(rows[0]["label"], name);
            assert!(
                !rows
                    .iter()
                    .any(|r| r["label"] == "bus[11]" && r["kind"] == "focus")
            );
        }
    }
    let rows = graph_rows(&n, &q);
    let focus = rows.iter().find(|r| r["kind"] == "focus").unwrap();
    let text = focus["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["title"] == "trace history")
        .unwrap()["action"]["copy"]
        .as_str()
        .unwrap();
    assert!(text.contains("u.q[1]") && text.contains("top.src[4]") && text.lines().count() == 5);
    add(
        &mut n,
        CHILD,
        "module alu(input [0:3] d, output [0:3] y,input clk); assign y=d+1; endmodule",
    );
    let mut q = graph_params(&n, TOP, "bus[11]");
    let rows = advance(&n, &mut q, "y[2]");
    assert!(rows.iter().any(|r| r["label"] == "d"));
    assert!(rows.iter().all(|r| r["label"] != "d[2]"));
}

mod rtl {
    use super::*;
    const VHD: &str = "file:///ws/core/bridge.VHDL";
    const ENTITY: &str = r#"library ieee;
use ieee.std_logic_1164.all;
ENTITY Bridge IS
  generic (Width : positive := 8);
  port (Clk, EN : in std_logic;
        Din : in std_logic_vector(0 to 7);
        Dout : out std_logic_vector(0 to 7);
        spare : in std_logic := '0');
end entity;
architecture rtl of BRIDGE is
  signal stage : std_logic_vector(0 to 7);
begin
  sample : process(clk)
  begin
    if rising_edge(cLk) then
      if en = '1' then
        STAGE <= diN;
      end if;
    end if;
  end process;
  DOUT <= stage;
  -- DOUT <= din;
end architecture;"#;
    const PARENT: &str = r#"module top(input clk, input en, input [7:0] pins, output [7:0] data);
bridge #(.width(8)) dut (.clk(clk), .en(en), .DIN(pins), .dout(data));
wire use_bit = data[2];
endmodule"#;

    #[test]
    fn mixed_sv_parent_maps_direction_and_returns_through_same_instance() {
        let mut n = Navigator::default();
        add(&mut n, TOP, PARENT);
        add(&mut n, VHD, ENTITY);
        let definition = def(&mut n, "dout(data");
        assert_eq!(definition["uri"], VHD);
        assert_eq!(definition["range"]["start"]["line"], 6);
        assert_eq!(def(&mut n, "width(8)")["uri"], VHD);
        assert_eq!(
            at(&mut n, VHD, "STAGE <=", "textDocument/definition")["range"]["start"]["line"],
            10
        );
        let hover = at(&mut n, TOP, "DIN(pins", "textDocument/hover");
        assert!(
            hover
                .to_string()
                .contains("Din : in std_logic_vector(0 to 7)")
        );
        assert!(hover.to_string().contains("top.pins"));
        let refs = at(&mut n, VHD, "Dout :", "textDocument/references");
        assert_eq!(refs.as_array().unwrap().len(), 3, "{refs}");
        assert_eq!(n.checks(TOP, &n.docs[TOP])[0]["detail"], "0");
        let mut q = graph_params(&n, TOP, "data[2]");
        for name in ["Dout(5)", "stage(5)", "Din(5)", "pins[2]"] {
            advance(&n, &mut q, name);
        }
        let template = at(&mut n, VHD, "Bridge IS", "vtcode/inspect");
        assert!(
            template
                .to_string()
                .contains("u_Bridge : entity work.Bridge")
        );
        assert!(template.to_string().contains(".Dout(Dout)"));
    }

    #[test]
    fn vhdl_component_to_verilog_handles_maps_guards_and_edits() {
        let mut n = Navigator::default();
        add(
            &mut n,
            CHILD,
            "module Core #(parameter W=4)(input [3:0] Src, output [3:0] Dst); assign Dst=Src; endmodule",
        );
        let src = r#"entity Main is
  port(Word: in std_logic_vector(3 downto 0); Y: out std_logic);
end Main;
architecture Impl of Main is
  signal Data : std_logic_vector(7 downto 0);
begin
  c : CORE generic map(w => 4)
    port map (src => WORD, DST => DATA(7 downto 4));
  y <= data(6);
end Impl;"#;
        add(&mut n, VHD, src);
        for needle in ["CORE generic", "w =>", "src =>", "DST =>"] {
            assert_eq!(
                at(&mut n, VHD, needle, "textDocument/definition")["uri"],
                CHILD
            );
        }
        assert_eq!(n.checks(VHD, &n.docs[VHD])[0]["detail"], "0");
        let mut q = graph_params(&n, VHD, "data(6)");
        for name in ["Dst[2]", "Src[2]", "Word(2)"] {
            advance(&n, &mut q, name);
        }
        let map = n.trace(
            VHD,
            &n.docs[VHD],
            Some(*n.docs[VHD].types.keys().next().unwrap()),
        );
        assert!(map.to_string().contains("Generics"));
        assert!(map.to_string().contains("DST => DATA(7 downto 4)"));
        assert!(n.global(CHILD, "CORE").is_none());
        assert!(n.member(CHILD, "Core", "dst").is_none());
        let d = &n.docs[VHD];
        let pos = d.position(src.find("src =>").unwrap() + 1);
        let completion = n.query(
            "textDocument/completion",
            &json!({"textDocument":{"uri":VHD},"position":pos}),
        );
        assert_eq!(completion["items"][0]["label"], "Src");
        add(
            &mut n,
            CHILD,
            "module Core(input [2:0] Src,output [3:0] Dst); endmodule",
        );
        assert!(n.checks(VHD, &n.docs[VHD]).to_string().contains("3b vs 4b"));
        assert!(at(&mut n, VHD, "w =>", "textDocument/definition").is_null());
    }

    #[test]
    fn vhdl_packages_clocked_processes_and_recovery() {
        let mut n = Navigator::default();
        add(&mut n, VHD, ENTITY);
        let d = &n.docs[VHD];
        assert!(!d.folds().as_array().unwrap().is_empty());
        assert!(d.semantic_tokens()["data"].as_array().unwrap().len() > 65);
        let q = graph_params(&n, VHD, "STAGE <=");
        let rows = graph_rows(&n, &q);
        for name in ["Clk", "EN", "Din", "rising_edge(cLk)"] {
            assert!(
                rows.iter().any(|r| r["label"] == name),
                "{name} missing in {rows:?}"
            );
        }
        let pkg = "file:///ws/core/types.vhd";
        add(
            &mut n,
            pkg,
            "package Types is constant Depth: natural := 42; end package;",
        );
        add(
            &mut n,
            VHD,
            "use work.types.all; entity Foo is generic (N: positive := DePtH); end;",
        );
        for needle in ["types.all", "DePtH"] {
            assert_eq!(
                at(&mut n, VHD, needle, "textDocument/definition")["uri"],
                pkg
            );
        }
        for (i, _) in ENTITY.char_indices() {
            add(&mut n, VHD, &ENTITY[..i]);
            let doc = &n.docs[VHD];
            n.outline(VHD, doc);
            n.checks(VHD, doc);
            doc.clock_blocks();
            for decl in &doc.decls {
                doc.signature(decl);
            }
        }
    }

    #[test]
    #[ignore = "requires VTCODE_CPS_ROOT/rtl-samples"]
    fn open_source_designs() {
        let base = std::path::PathBuf::from(std::env::var_os("VTCODE_CPS_ROOT").unwrap())
            .join("rtl-samples");
        let mut n = Navigator::default();
        for dir in ["axis-uart", "cocotb"] {
            for f in std::fs::read_dir(base.join(dir)).unwrap().flatten() {
                let name = f.file_name().to_string_lossy().to_string();
                if vhdl::handles(&name) || name.ends_with(".sv") {
                    add(&mut n, &name, &std::fs::read_to_string(f.path()).unwrap());
                }
            }
        }
        assert_eq!(n.docs.len(), 8);
        let mut bindings = 0;
        for (uri, doc) in &n.docs {
            let report = n.checks(uri, doc);
            for &i in doc.connections.keys() {
                let target = n
                    .resolve(uri, doc, i)
                    .unwrap_or_else(|| panic!("{uri} L{}: {}", doc.line(i) + 1, doc.text(i)));
                assert!(matches!(
                    target.decl.kind,
                    "input" | "output" | "inout" | "parameter"
                ));
                bindings += 1;
            }
            assert!(!report.to_string().contains("Unresolved"), "{uri} {report}");
            println!(
                "{uri}: {} instances, {} named bindings, {} edge controls",
                doc.types.len(),
                doc.connections.len(),
                doc.edge_starts.len()
            );
        }
        println!("Resolved {bindings} named connections and generic/parameter overrides");
        for uri in ["toplevel.sv", "toplevel.vhdl"] {
            let mut q = graph_params(&n, uri, "sv_to_vhdl_valid");
            let r = advance(&n, &mut q, "stream_in_valid");
            assert!(
                r.iter()
                    .any(|r| r["kind"] == "focus" && r["location"]["uri"] == "endian_swapper.vhdl")
            );
            advance(&n, &mut q, "stream_out_valid");
            let mut q = graph_params(&n, uri, "sv_to_vhdl_valid");
            advance(&n, &mut q, "stream_out_valid");
            advance(&n, &mut q, "stream_in_valid");
        }
    }
}

#[test]
fn split_architecture_uses_entity_for_navigation_and_body_for_graph() {
    let mut n = Navigator::default();
    let api = "file:///ws/core/gate.vhd";
    let body = "file:///ws/core/impl.vhd";
    let ports = "entity gate is port(A: in std_logic; Y: out std_logic); end entity;";
    add(
        &mut n,
        body,
        "architecture RTL of Gate is signal tmp: std_logic; begin tmp <= a; y <= tmp; end;",
    );
    add(
        &mut n,
        TOP,
        "module top(input d,output q); gate u(.A(d),.Y(q)); endmodule",
    );
    add(&mut n, api, ports);
    assert_eq!(
        at(&mut n, body, "a; y", "textDocument/definition")["uri"],
        api
    );
    assert_eq!(
        at(&mut n, body, "Gate is", "textDocument/definition")["uri"],
        api
    );
    assert_eq!(
        at(&mut n, api, "A: in", "textDocument/references")
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let mut q = graph_params(&n, TOP, "q);");
    for name in ["y", "tmp", "a", "d"] {
        advance(&n, &mut q, name);
    }
    add(&mut n, api, &ports.replace("A:", "B:"));
    assert!(at(&mut n, body, "a; y", "textDocument/definition").is_null());
    add(&mut n, api, ports);
    assert_eq!(
        at(&mut n, body, "a; y", "textDocument/definition")["uri"],
        api
    );
    n.request(
        "textDocument/didClose",
        &json!({"textDocument":{"uri":api}}),
    );
    assert!(at(&mut n, body, "a; y", "textDocument/definition").is_null());
}

#[test]
fn vhdl_enum_members_and_imported_packages() {
    let mut n = Navigator::default();
    let pkg = "file:///ws/core/state.vhd";
    let main = "file:///ws/core/logic.vhd";
    add(
        &mut n,
        pkg,
        "package states is type State is (Idle, Active, Done); end package;",
    );
    add(
        &mut n,
        main,
        "use work.States.all; entity Main is end; architecture rtl of Main is signal step : State; begin step <= ACTIVE; end;",
    );
    let hit = at(&mut n, main, "ACTIVE", "textDocument/definition");
    assert_eq!(hit["uri"], pkg);
    assert_eq!(
        hit["range"]["start"]["character"],
        n.docs[pkg].source.find("Active").unwrap()
    );
    assert!(
        at(&mut n, main, "ACTIVE", "textDocument/hover")
            .to_string()
            .contains("Active : State")
    );
    assert_eq!(
        n.query(
            "textDocument/documentLink",
            &json!({"textDocument":{"uri":main}})
        )[0]["target"],
        pkg
    );
    assert!(
        n.outline(main, &n.docs[main])
            .to_string()
            .contains("Imported packages")
    );
}

fn visible_hints(n: &Navigator, uri: &str) -> Value {
    n.query("textDocument/inlayHint",&json!({"textDocument":{"uri":uri},"range":{"start":{"line":0,"character":0},"end":{"line":100,"character":0}}}))
}

#[test]
fn files_show_index_membership_and_open_the_right_source() {
    let mut n = fixture();
    let unused = "file:///ws/core/empty.vhd";
    add(&mut n, unused, "");
    let params = json!({"view":"files","textDocument":{"uri":TOP}});
    let rows = n.request("vtcode/sidebar", &params);
    assert_eq!(rows[0]["label"], "Active files");
    assert_eq!(rows[0]["detail"], "5");
    let list = rows.as_array().unwrap();
    let files = list
        .iter()
        .filter(|r| r["location"].is_object())
        .collect::<Vec<_>>();
    assert_eq!(files.len(), n.docs.len());
    assert_eq!(files[0]["label"], "defs and constants.vh");
    assert_eq!(
        files[0]["actions"][0]["action"]["copy"],
        "/ws/core/defs and constants.vh"
    );
    assert_eq!(files[1]["location"], file_location(unused));
    assert_eq!(files[2]["kind"], "focus");
    assert_eq!(files[2]["detail"], "current");
    assert_eq!(files[2]["location"]["range"]["start"]["line"], 1);
    assert_eq!(files[3]["location"]["uri"], CHILD);
    assert_eq!(files[4]["location"]["uri"], "file:///ws/other/alu.sv");
    let groups = list
        .iter()
        .filter(|r| r["kind"] == "section")
        .map(|r| r["label"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(groups, ["ws/core/", "ws/core/rtl/", "ws/other/"]);
    assert!(n.request("vtcode/inspect", &params).is_null());
    // Replacing a buffer updates its preview without duplicating it.
    add(&mut n, CHILD, "\n\nmodule changed; endmodule");
    let changed = n.request("vtcode/sidebar", &params);
    assert_eq!(changed[0]["detail"], "5");
    let new = changed
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["location"]["uri"] == CHILD)
        .unwrap();
    assert_eq!(new["location"]["range"]["start"]["line"], 2);
    assert_eq!(new["sourceLine"], "module changed; endmodule");
    n.request(
        "textDocument/didClose",
        &json!({"textDocument":{"uri":CHILD}}),
    );
    let after = n.request("vtcode/sidebar", &params);
    assert_eq!(after[0]["detail"], "4");
    assert!(!after.to_string().contains("core/rtl/"));
}

#[test]
fn files_without_editor_list_members_without_marking_any_as_current() {
    let mut n = fixture();
    let params = json!({"view":"files", "sourceBrowser":true});
    let response = n.request("vtcode/sidebar", &params);
    let rows = response.as_array().unwrap();
    assert_eq!(
        rows.iter()
            .filter(|row| row["location"].is_object())
            .count(),
        n.docs.len()
    );
    assert!(
        rows.iter()
            .all(|row| row["kind"] == "file" || row["kind"] == "section")
    );
    assert!(n.request("vtcode/inspect", &params).is_null());
    assert!(
        n.request("vtcode/sidebar", &json!({"view":"design"}))
            .is_null()
    );
}

#[test]
fn files_browser_groups_only_subfolders_and_never_invents_a_member() {
    let mut n = Navigator::default();
    let browser =
        |uri: &str| json!({"view":"files","sourceBrowser":true,"textDocument":{"uri":uri}});
    assert_eq!(n.request("vtcode/sidebar", &browser(TOP)), json!([]));
    add(&mut n, TOP, SOURCE);
    add(&mut n, CHILD, "module alu; endmodule");
    for i in 0..15 {
        add(&mut n, &format!("file:///ws/core/control/c{i}.sv"), "");
    }
    let rows = n.request("vtcode/sidebar", &browser(CHILD));
    let rows = rows.as_array().unwrap();
    assert_eq!(rows[0]["label"], "top.sv");
    assert_eq!(rows[1]["label"], "control");
    assert_eq!(rows[1]["collapsed"], true);
    assert_eq!(rows[17]["label"], "rtl");
    assert_ne!(rows[17]["collapsed"], true);
    assert_eq!(rows[18]["kind"], "focus");
    assert_eq!(rows[18]["depth"], 1);
    assert_eq!(rows[18]["location"]["uri"], CHILD);
    let outside = n.request("vtcode/sidebar", &browser("file:///ws/other.sv"));
    assert_eq!(outside[0]["label"], "Current file outside selection");
    assert!(!outside.to_string().contains("other.sv"));
    assert!(!outside.to_string().contains("Active files"));
    // Choosing one flat folder should show the files directly, including
    // when the editor still belongs to the previous design.
    for uri in [TOP, CHILD] {
        n.request(
            "textDocument/didClose",
            &json!({"textDocument":{"uri":uri}}),
        );
    }
    let flat = n.request("vtcode/sidebar", &browser(TOP));
    assert_eq!(flat.as_array().unwrap().len(), 16);
    assert_eq!(flat[1]["label"], "c0.sv");
    assert!(!flat.to_string().contains("\"section\""));
}

#[test]
fn files_return_every_path_within_sidebar_and_reply_limits() {
    fn visit(n: &mut Navigator, trail: &mut Vec<String>, found: &mut HashSet<String>) {
        assert!(trail.len() <= 3);
        let params = json!({"view":"files","textDocument":{"uri":TOP},"trail":trail});
        let rows = n.request("vtcode/inspect", &params);
        assert!(serde_json::to_vec(&rows).unwrap().len() < 2 << 20);
        let rows = rows.as_array().unwrap();
        assert!(rows.len() <= 3500);
        for row in rows {
            if let Some(uri) = row["location"]["uri"].as_str() {
                assert!(found.insert(uri.into()), "duplicate {uri}");
            }
            if let Some(nav) = row["navigation"]["push"].as_str() {
                trail.push(nav.to_owned());
                visit(n, trail, found);
                trail.pop();
            }
        }
    }
    let mut n = Navigator::default();
    add(&mut n, TOP, "module top; endmodule");
    for i in 0..8191 {
        let dir = if i < 6000 {
            "core".into()
        } else {
            format!("branch_{i:04}")
        };
        add(&mut n, &format!("file:///ws/{dir}/block_{i:04}.sv"), "");
    }
    let params = json!({"view":"files","textDocument":{"uri":TOP}});
    assert!(n.request("vtcode/sidebar", &params).is_null());
    let mut found = HashSet::new();
    visit(&mut n, &mut Vec::new(), &mut found);
    assert_eq!(found.len(), 8192);
    assert!(n.docs.keys().all(|uri| found.contains(uri)));
}

#[test]
fn unrelated_decoders_do_not_supply_a_guess_when_designs_tie() {
    let remote = ["file:///ws/a/Decoder.sv", "file:///ws/b/Decoder.sv"];
    for order in [remote, [remote[1], remote[0]]] {
        let mut n = Navigator::default();
        add(
            &mut n,
            TOP,
            "module top; Decoder u(.instr(bus), .kill(k)); endmodule",
        );
        for uri in order {
            add(&mut n, uri, "module Decoder(input [31:0] instr); endmodule");
        }
        assert!(n.global(TOP, "Decoder").is_none());
        assert_eq!(visible_hints(&n, TOP), json!([]));
        let local = "file:///ws/core/control/Decoder.sv";
        add(
            &mut n,
            local,
            "module Decoder(input [191:0] instr, input kill); endmodule",
        );
        assert_eq!(n.global(TOP, "Decoder").unwrap().uri, local);
        assert_eq!(
            visible_hints(&n, TOP)[0]["label"],
            "→ in · 192b  instr  │  → in · 1b  kill"
        );
        n.request(
            "textDocument/didClose",
            &json!({"textDocument":{"uri":local}}),
        );
        assert_eq!(visible_hints(&n, TOP), json!([]));
    }
}

#[test]
fn compact_port_hints_and_hover_show_both_sides_without_guessing() {
    let mut n = Navigator::default();
    add(
        &mut n,
        CHILD,
        "module device(input logic clock, reset, output logic [7:0] data, inout pad);
leaf a(.c(clock)); leaf b(.c(clock)); endmodule",
    );
    add(&mut n, "leaf.sv", "module leaf(input c); endmodule");
    add(
        &mut n,
        TOP,
        "module board(input clock, reset, inout pad);
wire [3:0] q;
device core(.clock(clock), .reset(reset), .data(q), .pad);
endmodule",
    );
    let hints = visible_hints(&n, TOP);
    assert_eq!(hints.as_array().unwrap().len(), 1);
    assert_eq!(
        hints[0]["label"],
        "→ in · 1b  clock, reset  │  ← out · 8b vs 4b  data  │  ↔ io · 1b  pad"
    );
    let scalar = at(&mut n, TOP, "clock(clock)", "textDocument/hover");
    let rows = &scalar["vtcodeRows"];
    assert_eq!(rows[0]["detail"], "Input · 1 bit");
    for expected in ["board.clock", "core", "device", "Feeds 2 inputs"] {
        assert!(
            rows.as_array()
                .unwrap()
                .iter()
                .any(|r| r["label"] == expected),
            "{rows}"
        );
    }
    let bus = at(&mut n, TOP, "data(q)", "textDocument/hover");
    assert_eq!(bus["vtcodeRows"][0]["detail"], "Output · 8 bits");
    assert!(bus.to_string().contains("To signal · 4b"));
    assert!(bus.to_string().contains("Width mismatch"));
    let net = at(&mut n, TOP, "q),", "textDocument/hover");
    assert!(net.to_string().contains("From output · 8b"));
    assert_eq!(net["vtcodeRows"][0]["detail"], "Signal · 4 bits");
    assert_eq!(
        at(&mut n, TOP, "pad);\nendmodule", "textDocument/hover")["vtcodeRows"][0]["detail"],
        "In/out · 1 bit"
    );
}

#[test]
fn hints_mix_unresolved_ports_expressions_and_vhdl_open() {
    let mut n = Navigator::default();
    add(
        &mut n,
        CHILD,
        "module dev(input clk, reset, output [7:0] dout); endmodule",
    );
    let uri = "file:///ws/core/top.vhd";
    add(
        &mut n,
        uri,
        "entity Main is end;
architecture rtl of Main is signal A,B : std_logic; begin
u : dev port map (CLK => A, unknown => B, Reset => not B, dout => open);
end;",
    );
    assert_eq!(
        visible_hints(&n, uri)[0]["label"],
        "→ in · 1b  CLK, Reset  │  ← out · open  dout"
    );
    let open = at(&mut n, uri, "dout =>", "textDocument/hover");
    assert_eq!(open["vtcodeRows"][0]["detail"], "Output · 8 bits");
    assert!(open.to_string().contains("Open connection"));
    assert!(
        at(&mut n, uri, "Reset =>", "textDocument/hover")
            .to_string()
            .contains("not B")
    );
    let lhs = at(&mut n, uri, "A, unknown", "textDocument/hover");
    assert!(lhs.to_string().contains("To input · 1b"));
    assert_eq!(lhs["vtcodeRows"][0]["detail"], "Signal · 1 bit");
}

#[test]
fn instance_width_hints_follow_named_overrides_and_live_edits() {
    let mut n = fixture();
    let hover = at(&mut n, TOP, "in_data", "textDocument/hover");
    assert_eq!(hover["vtcodeRows"][0]["detail"], "Input · 32 bits");
    assert!(
        visible_hints(&n, TOP)[0]["label"]
            .as_str()
            .unwrap()
            .contains("32b  in_data")
    );
    let pos = SOURCE.find("32))").unwrap();
    n.update(
        Update {
            uri: TOP.into(),
            version: None,
            range: Some([pos, pos + 2]),
            ..Default::default()
        },
        "16",
    );
    let new = at(&mut n, TOP, "in_data", "textDocument/hover");
    assert_eq!(new["vtcodeRows"][0]["detail"], "Input · 16 bits");
    assert!(new.to_string().contains("Port 16b · bound 32b"));
    add(
        &mut n,
        TOP,
        &SOURCE.replace(".WIDTH(32)", ".WIDTH(SOME_EXPR)"),
    );
    assert_eq!(
        at(&mut n, TOP, "in_data", "textDocument/hover")["vtcodeRows"][0]["detail"],
        "Input"
    );
}

#[test]
fn vhdl_generic_width_and_slice_are_separate_from_parent_bus() {
    let mut n = Navigator::default();
    let vhdl = "file:///ws/core/bridge.vhd";
    add(
        &mut n,
        vhdl,
        "entity bridge is generic (WIDTH: positive := 16); port(Data: in std_logic_vector(WIDTH-1 downto 0)); end;",
    );
    add(
        &mut n,
        TOP,
        "module top(input [31:0] x); bridge #(.WIDTH(8)) u(.Data(x[15:8])); endmodule",
    );
    let port = at(&mut n, TOP, "Data(x", "textDocument/hover");
    assert_eq!(port["vtcodeRows"][0]["detail"], "Input · 8 bits");
    assert!(port.to_string().contains("top.x[15:8]"));
    assert!(!port.to_string().contains("Width mismatch"));
    assert_eq!(visible_hints(&n, TOP)[0]["label"], "→ in · 8b");
    let slice = at(&mut n, TOP, "x[15:8]", "textDocument/hover");
    assert!(slice.to_string().contains("To input · 8b"));
}

#[test]
fn literal_bindings_expose_explicit_widths_only() {
    let mut n = Navigator::default();
    add(&mut n, CHILD, "module dev(input [7:0] a,b,c); endmodule");
    add(
        &mut n,
        TOP,
        "module t; dev u(.a(4'hF), .b(42), .c('0)); endmodule",
    );
    assert_eq!(
        visible_hints(&n, TOP)[0]["label"],
        "→ in · 8b vs 4b  a  │  → in · 8b  b, c"
    );
    let hover = at(&mut n, TOP, "a(4'h", "textDocument/hover");
    assert!(hover.to_string().contains("Literal · 4b"));
    assert!(hover.to_string().contains("Width mismatch"));
    let vhdl = "file:///ws/core/t.vhd";
    add(
        &mut n,
        vhdl,
        r#"entity t is end; architecture rtl of t is begin u : dev port map(a => "0011", b => (others => '0'), c => "00000000"); end;"#,
    );
    assert_eq!(
        visible_hints(&n, vhdl)[0]["label"],
        "→ in · 8b vs 4b  a  │  → in · 8b  b, c"
    );
}
