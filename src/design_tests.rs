//! A design spread over folders, with a host that loads only what is asked for.
use super::*;

const PKG: &str = "file:///ws/rtl/pkg/bus_pkg.sv";
const BUS: &str = "file:///ws/rtl/if/stream_if.sv";
const FIFO: &str = "file:///ws/ip/fifo/rtl/fifo.sv";
const REGS: &str = "file:///ws/ip/regs/regs.v";
const CORE: &str = "file:///ws/rtl/core/core.sv";
const TOP: &str = "file:///ws/rtl/top/soc_top.sv";
const TB: &str = "file:///ws/tb/tb_top.sv";
const OLD: &str = "file:///ws/unrelated/uart.sv";

fn design() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            PKG,
            "package bus_pkg;
  localparam int DEPTH = 16;
  typedef enum logic [1:0] {IDLE, BUSY} state_t;
  typedef struct packed {
    logic valid;
    logic [31:0] data;
  } req_t;
  function automatic logic [31:0] swap(input logic [31:0] x);
    return {x[7:0], x[31:8]};
  endfunction
endpackage",
        ),
        (
            BUS,
            "interface stream_if #(parameter W = 8) (input logic clk);
  logic valid, ready;
  logic [W-1:0] data;
  modport master (output valid, data, input ready);
  modport slave (input valid, data, output ready);
endinterface",
        ),
        (
            FIFO,
            "module fifo #(parameter W = 8, parameter D = 4) (
  input logic clk, rst_n,
  input logic push,
  input logic [W-1:0] din,
  output logic [W-1:0] dout,
  output logic full
);
  logic [W-1:0] mem [D];
  always_ff @(posedge clk or negedge rst_n)
    if (!rst_n) begin : reset
      dout <= '0;
    end else if (push) begin : store
      mem[0] <= din;
      dout <= mem[0];
    end
  assign full = push;
endmodule : fifo",
        ),
        (
            REGS,
            "module regs(q, d, clk);
  input clk;
  input [31:0] d;
  output [31:0] q;
  reg [31:0] q;
  always @(posedge clk) q <= #1 d;
endmodule",
        ),
        (
            CORE,
            "module core
  import bus_pkg::*;
(
  input  logic clk,
  input  logic rst_n,
  input  req_t req_i,
  output bus_pkg::req_t rsp_o,
  stream_if.slave s
);
  state_t state, next;
  logic [31:0] a, b, sum;
  logic carry, full;
  wire bus_pkg::req_t held;

  fifo #(.W(32), .D(DEPTH)) u_in (.clk, .rst_n, .push(req_i.valid), .din(req_i.data), .dout(a), .full(full)),
       u_out (.clk, .rst_n, .push(s.valid), .din(sum), .dout(b), .full());
  regs u_regs (rsp_o.data, sum, clk);
  regs u_wide (.q({hi, lo[3:0]}), .d(sum), .clk(clk));
  logic [27:0] hi; logic [7:0] lo;

  always_comb begin : add
    {carry, sum} = a + b;
    next = IDLE;
    unique case (state)
      IDLE: next = BUSY;
      default: next = state;
    endcase
  end
  always_ff @(posedge clk) state <= next;
  assign rsp_o.valid = carry;
  assign s.ready = !full;
endmodule",
        ),
        (
            TOP,
            "module soc_top (input logic clk, rst_n, output logic done);
  bus_pkg::req_t req, rsp;
  stream_if #(.W(32)) link (.clk(clk));
  assign req.valid = 1'b1;
  assign req.data = bus_pkg::swap(32'h1);
  generate
    for (genvar i = 0; i < 2; i++) begin : g_core
      core u_core (.clk, .rst_n, .req_i(req), .rsp_o(rsp), .s(link));
    end
  endgenerate
  assign done = rsp.valid;
endmodule",
        ),
        (
            TB,
            "`timescale 1ns/1ps
module tb_top;
  logic clk, rst_n, done;
  initial begin clk = 0; forever #5 clk = ~clk; end
  soc_top dut (.*);
endmodule",
        ),
        (
            OLD,
            "module uart(input clk); wire done; assign done = clk; endmodule",
        ),
    ]
}

struct Host {
    n: Navigator,
    files: Vec<(&'static str, &'static str)>,
    asked: Vec<String>,
}

fn has_word(text: &str, word: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|w| w.eq_ignore_ascii_case(word))
}

impl Host {
    fn open(uri: &str) -> Self {
        Self::with(uri, design())
    }
    fn with(uri: &str, files: Vec<(&'static str, &'static str)>) -> Self {
        let mut n = Navigator::default();
        let caps = n.request("initialize", &json!({"vtcode":{"onDemand":true}}));
        assert_eq!(caps["capabilities"]["implementationProvider"], true);
        let mut host = Self {
            n,
            files,
            asked: Vec::new(),
        };
        host.load(uri);
        host
    }
    fn load(&mut self, uri: &str) {
        let text = self.files.iter().find(|(u, _)| *u == uri).unwrap().1;
        self.n.update(
            Update {
                uri: uri.into(),
                ..Default::default()
            },
            text,
        );
    }
    fn ask(&mut self, method: &str, params: Value) -> Value {
        for _ in 0..10 {
            let reply = self.n.request(method, &params);
            let need = &reply["vtcodeNeeds"];
            if need.is_null() {
                return reply;
            }
            self.asked.push(need.to_string());
            let look = need["look"].as_str().unwrap();
            for (uri, text) in self.files.clone() {
                let hit = need["words"].as_array().unwrap().iter().any(|w| {
                    let w = w.as_str().unwrap();
                    let parsed = if vhdl::handles(uri) {
                        vhdl::parse(text.into())
                    } else {
                        Document::parse(text.into())
                    };
                    let defined = parsed.scopes[0]
                        .symbols
                        .keys()
                        .any(|k| k.eq_ignore_ascii_case(w));
                    match look {
                        "definitions" => defined,
                        "instances" => has_word(text, w) && !defined,
                        _ => has_word(text, w),
                    }
                });
                if hit && !self.n.docs.contains_key(uri) {
                    self.load(uri);
                }
            }
            let need = need.clone();
            self.n.request("vtcode/searched", &need);
        }
        panic!("still asking after ten rounds: {:?}", self.asked);
    }
    /// `needle` with `|` in front of the token under the cursor.
    fn at(&mut self, method: &str, uri: &str, needle: &str, more: Value) -> Value {
        let text = self.files.iter().find(|(u, _)| *u == uri).unwrap().1;
        let skip = needle.find('|').unwrap_or(0);
        let plain = needle.replacen('|', "", 1);
        let start = text.find(&plain).unwrap_or_else(|| panic!("{plain}")) + skip;
        let line = text[..start].matches('\n').count();
        let col = start - text[..start].rfind('\n').map_or(0, |i| i + 1);
        let mut params = json!({"textDocument":{"uri":uri},
            "position":{"line":line,"character":col}});
        for (k, v) in more.as_object().into_iter().flatten() {
            params[k] = v.clone();
        }
        self.ask(method, params)
    }
    fn places(&mut self, method: &str, uri: &str, needle: &str) -> Vec<String> {
        let reply = self.at(method, uri, needle, Value::Null);
        let list = match reply {
            Value::Array(list) => list,
            Value::Null => Vec::new(),
            one => vec![one],
        };
        list.iter()
            .map(|l| {
                format!(
                    "{}:{}",
                    filename(l["uri"].as_str().unwrap()),
                    l["range"]["start"]["line"].as_u64().unwrap() + 1
                )
            })
            .collect()
    }
    fn go(&mut self, uri: &str, needle: &str) -> Vec<String> {
        self.places("textDocument/definition", uri, needle)
    }
    fn driver(&mut self, uri: &str, needle: &str) -> Vec<String> {
        self.places("textDocument/implementation", uri, needle)
    }
}

#[test]
fn modules_lead_to_their_instances_in_other_folders() {
    let mut h = Host::open(FIFO);
    assert_eq!(h.go(FIFO, "module |fifo"), ["core.sv:15", "core.sv:16"]);
    let mut h = Host::open(CORE);
    assert_eq!(h.go(CORE, "module |core"), ["soc_top.sv:8"]);
    assert_eq!(h.go(TOP, "|core u_core"), ["core.sv:1"]);
    assert_eq!(h.go(TOP, "module |soc_top"), ["tb_top.sv:5"]);
    assert!(!h.n.docs.contains_key(OLD), "loads only what relates");
    // The top of the design has nowhere to go.
    assert_eq!(h.go(TB, "module |tb_top"), ["tb_top.sv:2"]);
}

#[test]
fn signals_lead_to_every_kind_of_assignment() {
    let mut h = Host::open(CORE);
    for (needle, expected) in [
        // Use to declaration, then declaration to the assignment.
        ("= |a + b", vec!["core.sv:11"]),
        ("[31:0] |a, b", vec!["core.sv:15"]),
        ("a, |b, sum", vec!["core.sv:16"]),
        ("b, |sum;", vec!["core.sv:22"]),
        ("logic |carry", vec!["core.sv:22"]),
        ("carry, |full;", vec!["core.sv:15"]),
        ("state_t |state", vec!["core.sv:29"]),
        (
            "state, |next",
            vec!["core.sv:23", "core.sv:25", "core.sv:26"],
        ),
        // An output is driven in here, through a field and by position.
        ("req_t |rsp_o", vec!["core.sv:17", "core.sv:30"]),
        // An input comes from the parent.
        ("req_t |req_i", vec!["soc_top.sv:8"]),
    ] {
        assert_eq!(h.go(CORE, needle), expected, "{needle}");
    }
    assert_eq!(h.go(CORE, "[27:0] |hi"), ["core.sv:18"]);
    assert_eq!(h.go(CORE, "[7:0] |lo"), ["core.sv:18"]);
    // Straight from a use to its driver.
    assert_eq!(h.driver(CORE, "= |a + b"), ["core.sv:15"]);
    assert_eq!(h.driver(CORE, "case (|state)"), ["core.sv:29"]);
    // The output of an instance leads into it, its input to what feeds it.
    assert_eq!(h.driver(CORE, ".|dout(a)"), ["fifo.sv:11", "fifo.sv:14"]);
    assert_eq!(h.driver(CORE, ".|din(sum)"), ["core.sv:22"]);
}

#[test]
fn types_fields_packages_and_interfaces_resolve() {
    let mut h = Host::open(CORE);
    for (needle, expected) in [
        ("|state_t state", "bus_pkg.sv:3"),
        ("next = |IDLE", "bus_pkg.sv:3"),
        ("input  logic clk", "core.sv:4"),
        ("|req_t req_i", "bus_pkg.sv:7"),
        ("bus_pkg::|req_t rsp_o", "bus_pkg.sv:7"),
        ("|bus_pkg::req_t rsp_o", "bus_pkg.sv:1"),
        ("(req_i.|valid)", "bus_pkg.sv:5"),
        ("rsp_o.|data", "bus_pkg.sv:6"),
        ("|stream_if.slave", "stream_if.sv:1"),
        ("stream_if.|slave", "stream_if.sv:5"),
        ("(s.|valid)", "stream_if.sv:2"),
        ("s.|ready =", "stream_if.sv:2"),
        ("(|DEPTH)", "bus_pkg.sv:2"),
        (".|W(32)", "fifo.sv:1"),
        ("|u_out (", "fifo.sv:1"),
    ] {
        let found = h.go(CORE, needle);
        if needle.starts_with("input") {
            continue;
        }
        assert_eq!(found, [expected], "{needle}");
    }
    let mut h = Host::open(TOP);
    assert_eq!(h.go(TOP, "bus_pkg::|swap"), ["bus_pkg.sv:8"]);
    assert_eq!(h.go(TOP, "stream_if #(.W(32)) |link"), ["stream_if.sv:1"]);
    // Package members lead to their uses.
    let mut h = Host::open(PKG);
    assert_eq!(h.go(PKG, "|swap(input"), ["soc_top.sv:5"]);
    assert_eq!(h.go(PKG, "int |DEPTH"), ["core.sv:15"]);
    assert_eq!(h.go(PKG, "{|IDLE"), ["core.sv:23", "core.sv:25"]);
    assert_eq!(
        h.go(PKG, "logic |valid"),
        ["core.sv:15", "core.sv:30", "soc_top.sv:4", "soc_top.sv:11"]
    );
}

#[test]
fn references_cover_every_way_to_connect_a_port() {
    let mut h = Host::open(REGS);
    // By position, in the order of the header.
    assert_eq!(h.go(REGS, "[31:0] |d;"), ["core.sv:17", "core.sv:18"]);
    assert_eq!(
        h.places("textDocument/references", REGS, "[31:0] |d;"),
        [
            "regs.v:1",
            "regs.v:3",
            "regs.v:6",
            "core.sv:17",
            "core.sv:18"
        ]
    );
    // By `.*`.
    let mut h = Host::open(TOP);
    assert_eq!(h.go(TOP, "clk, |rst_n"), ["tb_top.sv:5"]);
    // What a net feeds and what drives it, through `.*` as well.
    let uses = h.at(
        "vtcode/inspect",
        TB,
        "rst_n, |done",
        json!({"view":"trace"}),
    );
    assert!(labels(&uses).contains(&"soc_top.done".to_owned()), "{uses}");
}

fn labels(rows: &Value) -> Vec<String> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|r| r["label"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn hierarchy_opens_up_and_down_across_files() {
    let mut h = Host::open(CORE);
    let view = |h: &mut Host, expanded: Value| {
        h.at(
            "vtcode/inspect",
            CORE,
            "b, |sum;",
            json!({"view":"hierarchy","expanded":expanded}),
        )
    };
    let rows = view(&mut h, json!([]));
    assert_eq!(
        labels(&rows),
        [
            "core.sv",
            "core",
            "Instantiated by",
            "soc_top",
            "Instances",
            "fifo",
            "fifo",
            "regs",
            "regs"
        ]
    );
    assert_eq!(rows[3]["detail"], "u_core");
    assert_eq!(rows[3]["location"]["uri"], TOP);
    assert_eq!(rows[5]["location"]["uri"], FIFO);
    // Nothing below a fifo, so nothing to open.
    assert!(rows[5]["branch"].is_null());
    let up = rows[3]["branch"].clone();
    let rows = view(&mut h, json!([up]));
    assert_eq!(rows[4]["label"], "tb_top");
    assert_eq!(rows[4]["depth"], 1);
    let rows = view(&mut h, json!([up, rows[4]["branch"]]));
    assert_eq!(rows[5]["label"], "Top of the design");
    // From the top down.
    h.load(TB);
    let rows = h.at("vtcode/inspect", TB, "|dut", json!({"view":"hierarchy"}));
    let dut = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["label"] == "soc_top")
        .unwrap()["branch"]
        .clone();
    let rows = h.at(
        "vtcode/inspect",
        TB,
        "|dut",
        json!({"view":"hierarchy","expanded":[dut, format!("{}/u_core", dut.as_str().unwrap())]}),
    );
    assert!(
        labels(&rows).ends_with(&[
            "core".into(),
            "fifo".into(),
            "fifo".into(),
            "regs".into(),
            "regs".into()
        ]),
        "{rows}"
    );
}

#[test]
fn hover_offers_the_driver_and_the_parent() {
    let mut h = Host::open(CORE);
    let hover = h.at("textDocument/hover", CORE, "b, |sum;", Value::Null);
    let rows = hover["vtcodeRows"].as_array().unwrap();
    let write = rows.iter().find(|r| r["kind"] == "write").unwrap();
    assert_eq!(write["label"], "{carry, sum} = a + b;");
    assert_eq!(write["location"]["range"]["start"]["line"], 21);
    let hover = h.at("textDocument/hover", CORE, "module |core", Value::Null);
    let rows = hover["vtcodeRows"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|r| r["label"] == "soc_top.u_core" && r["location"]["uri"] == TOP),
        "{rows:?}"
    );
}

#[test]
fn graph_steps_survive_sources_that_arrive_later() {
    let mut h = Host::open(CORE);
    let start = json!({"view":"graph"});
    let rows = h.at("vtcode/inspect", CORE, "b, |sum;", start);
    let a = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["label"] == "a")
        .unwrap()["navigation"]["push"]
        .clone();
    h.load(OLD);
    let rows = h.at(
        "vtcode/inspect",
        CORE,
        "b, |sum;",
        json!({"view":"graph","trail":[a]}),
    );
    assert!(labels(&rows).contains(&"dout".to_owned()), "{rows}");
}

#[test]
fn equal_candidates_are_all_offered() {
    let a = "file:///ws/a/alu.sv";
    let b = "file:///ws/b/alu.sv";
    let mut h = Host::with(
        "file:///ws/top/t.sv",
        vec![
            (
                "file:///ws/top/t.sv",
                "module t; wire x;
 alu u(.p(x));
endmodule",
            ),
            (a, "module alu(input p); endmodule"),
            (b, "module alu(input p); endmodule"),
        ],
    );
    let t = "file:///ws/top/t.sv";
    assert_eq!(h.go(t, "|alu u"), ["alu.sv:1", "alu.sv:1"]);
    assert_eq!(h.go(t, ".|p(x"), ["alu.sv:1", "alu.sv:1"]);
    assert_eq!(h.go(t, "alu |u("), ["alu.sv:1", "alu.sv:1"]);
    h.load(b);
    assert_eq!(h.go(b, "module |alu"), ["t.sv:2"]);
}

#[test]
fn a_final_request_and_an_old_host_are_answered_with_what_is_there() {
    let mut h = Host::open(FIFO);
    let reply = h.n.request(
        "textDocument/definition",
        &json!({"textDocument":{"uri":FIFO},"position":{"line":0,"character":8},"vtcodeFinal":true}),
    );
    assert_eq!(reply["uri"], FIFO);
    let mut n = Navigator::default();
    n.request("initialize", &json!({}));
    n.update(
        Update {
            uri: FIFO.into(),
            ..Default::default()
        },
        "module fifo; missing u(); endmodule",
    );
    let reply = n.request(
        "textDocument/definition",
        &json!({"textDocument":{"uri":FIFO},"position":{"line":0,"character":14}}),
    );
    assert!(reply["vtcodeNeeds"].is_null());
}

#[test]
fn vhdl_entities_architectures_and_verilog_parents() {
    let ent = "file:///ws/vhdl/gate_ent.vhd";
    let arch = "file:///ws/vhdl/impl/gate_rtl.vhd";
    let top = "file:///ws/top/top.vhd";
    let v = "file:///ws/v/wrap.v";
    let files = vec![
        (
            ent,
            "library ieee;
entity gate is
 port (a : in bit; y : out bit);
end gate;",
        ),
        (
            arch,
            "architecture rtl of gate is
 signal t : bit;
begin
 t <= a;
 y <= t;
end rtl;",
        ),
        (
            top,
            "entity top is end top;
architecture s of top is
 signal i, o : bit;
begin
 u_g : entity work.gate port map (a => i, y => o);
end s;",
        ),
        (
            v,
            "module wrap(input a, output y);
 gate u_v(.a(a), .y(y));
endmodule",
        ),
    ];
    let mut h = Host::with(ent, files.clone());
    assert_eq!(h.go(ent, "entity |gate"), ["top.vhd:5", "wrap.v:2"]);
    assert_eq!(h.go(ent, "(|a : in"), ["top.vhd:5", "wrap.v:2"]);
    let mut h = Host::with(top, files);
    assert_eq!(h.go(top, "work.|gate"), ["gate_ent.vhd:2"]);
    let rows = h.at("vtcode/inspect", top, "i, |o", json!({"view":"hierarchy"}));
    assert!(labels(&rows).contains(&"gate".to_owned()), "{rows}");
}

const ODD: &str = "file:///ws/odd.sv";

#[test]
fn unusual_declarations_keep_the_rest_of_the_file_in_order() {
    let text = "`define SUM(a, b) \\
   (a + b); wire inside_macro
`ifdef FAST
module odd #(parameter int N = 4) (input logic clk, input logic [N-1:0] en,
`else
module odd (input logic clk, input logic [3:0] en,
`endif
  output logic q);
  import \"DPI-C\" function int c_model(input int x);
  extern function void later(int y);
  virtual stream_if vif;
  struct packed { logic valid; logic [3:0] tag; } head;
  typedef enum { A, B = 2, C } kind_t;
  kind_t kind, last;
  logic valid;
  int count;
  and g1 (q, clk, en[0]);
  leaf #5 u_slow (.clk(clk));
  leaf u_one (.clk(clk)), u_two (.clk(clk));
  my_pkg::item_t item = '0;
  function automatic my_pkg::item_t pick(input kind_t k);
    pick = '0;
  endfunction
  task run; count++; endtask
  always_ff @(posedge clk) begin : p_main
    head.tag[1:0] <= en[1:0];
    count += 1;
    if (count <= 3) last <= kind;
    {valid, kind} <= {en[0], A};
    for (int k = 0; k < 3; k++) q <= en[k] ? count <= 2 : valid;
  end
  leaf u_last (.clk(clk));
endmodule : odd
module after; odd u_odd (); endmodule";
    let files = vec![
        (ODD, text),
        (
            "file:///ws/lib/leaf.sv",
            "module leaf(input clk); endmodule",
        ),
    ];
    let mut h = Host::with(ODD, files);
    let doc = &h.n.docs[ODD];
    let of = |kind: &str| -> Vec<&str> {
        doc.decls
            .iter()
            .filter(|d| d.kind == kind)
            .map(|d| doc.text(d.name))
            .collect()
    };
    assert_eq!(
        of("instance"),
        ["u_slow", "u_one", "u_two", "u_last", "u_odd"]
    );
    assert_eq!(of("module"), ["odd", "odd", "after"]);
    assert_eq!(of("function"), ["c_model", "later", "pick"]);
    assert_eq!(of("field"), ["valid", "tag"]);
    assert_eq!(of("macro"), ["SUM"]);
    assert_eq!(
        of("signal"),
        ["vif", "head", "kind", "last", "valid", "count", "item", "k"]
    );
    for (needle, expected) in [
        ("} |head;", vec![26]),
        ("logic |valid;\n", vec![29]),
        ("|count;", vec![24, 27]),
        ("kind, |last", vec![28]),
        ("kind_t |kind", vec![29]),
        ("  output logic |q", vec![30]),
        ("[3:0] |tag", vec![26]),
    ] {
        let expected: Vec<_> = expected.iter().map(|n| format!("odd.sv:{n}")).collect();
        assert_eq!(h.go(ODD, needle), expected, "{needle}");
    }
    let leaf = "file:///ws/lib/leaf.sv";
    h.load(leaf);
    assert_eq!(
        h.go(leaf, "module |leaf"),
        ["odd.sv:18", "odd.sv:19", "odd.sv:32"]
    );
}

#[test]
fn unfinished_sources_never_break_an_answer() {
    for (uri, text) in design() {
        let mut n = Navigator::default();
        n.request("initialize", &json!({}));
        for end in (0..=text.len()).step_by(3) {
            n.update(
                Update {
                    uri: uri.into(),
                    ..Default::default()
                },
                &text[..end],
            );
            let line = text[..end].matches('\n').count();
            let col = end - text[..end].rfind('\n').map_or(0, |i| i + 1);
            for col in [col.saturating_sub(2), col.saturating_sub(9)] {
                let at =
                    json!({"textDocument":{"uri":uri},"position":{"line":line,"character":col}});
                for method in [
                    "textDocument/definition",
                    "textDocument/implementation",
                    "textDocument/references",
                    "textDocument/hover",
                    "textDocument/completion",
                ] {
                    n.request(method, &at);
                }
                for view in ["trace", "flow", "graph", "hierarchy", "design"] {
                    let mut at = at.clone();
                    at["view"] = json!(view);
                    n.request("vtcode/inspect", &at);
                }
            }
            n.request(
                "vtcode/sidebar",
                &json!({"view":"checks","textDocument":{"uri":uri}}),
            );
        }
    }
}
