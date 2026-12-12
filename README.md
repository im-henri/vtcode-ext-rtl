# Verilog Navigator for VTCode

Navigate Verilog and SystemVerilog using a self-contained Wasm extension. VTCode
API 3 runs the index in a background worker. No external HDL tool is required.

## Try it

Open a folder that contains the design, including its headers. The default
suffixes are `.v`, `.vh`, `.sv` and `.svh`, including uppercase forms.

| Action | Result |
| --- | --- |
| Right-click in source | Choose **Open signal graph** on a net or port, or open Design, Trace, Flow, Clocks or Checks |
| Right-click in the sidebar | Additional jump targets, copy actions, view shortcuts, pinning and folding |
| Inlay hints | Port direction and known widths, including mismatches, on single-binding lines in the visible range |
| Code completion | Local declarations, workspace types and macros, available named ports and parameter overrides after a dot |
| Folding | Module, function, task, case, generate and begin/end blocks |
| Hover | Declaration, direction or kind, numeric bus width, enclosing scope, source line and nearby documentation |
| Ctrl+click or F12 | Follow a signal, function, macro, module type, instance, named port, parameter or quoted include |
| Shift+F12 | List references to the resolved declaration across indexed files |
| Ctrl+T | Search workspace symbols, with exact matches first |
| Alt+Left | Return to the previous location |
| **◈** in the activity bar | Show the sidebar, also available via **View: Show Extension Views** |

The two names in `.data_i(bus)` go to different places. Follow `data_i` to
the input port in the child module, or follow `bus` to the parent signal.
The **At cursor** section links to the other end of simple named connections.

### Explore a signal graph

Use a VTCode build with interactive sidebar navigation. Right-click a net or
port and choose **Open signal graph**, or select **Graph** in the sidebar.
The graph follows the cursor until you pin it. **Drivers** are upstream data
sources. **Loads** are downstream consumers. **Clock & conditions** shows events
and surrounding `if` expressions. **Controls** follows those edges in reverse.
The register symbol and `<=` mark nonblocking assignments.

| Gesture | Result |
| --- | --- |
| Click a triangle, or press Right | Expand a branch in place. Press Right again to enter it. |
| Left | Collapse the current branch or move to its parent |
| Click the signal name, or press Enter | Center the graph on that signal without moving the editor |
| Click a breadcrumb or the Back button | Revisit an earlier signal with its branches and selection restored |
| Backspace with an empty filter, or Ctrl+Home | Return one step, or return to the root |
| F12 or **Go to source** | Open the declaration and pin the graph. Use a row’s menu for the assignment, condition or wiring. |
| Type, then Esc | Filter visible paths while retaining their ancestors, then clear the filter |
| Right-click the focused signal | Copy the instance path or the navigation history with source locations |

Try `nr_vdsp/TOP_nr_vdsp.sv`. Start at `M0_A_r` and expand `M0_A_r_o`,
then `data`. The two sides of the register lead to different places.

- Expand `M0_A_w_i` for the incoming data path through `M0_A_w`.
- Expand `wap_update_0` for the update condition. Follow `cps_actions[94]`,
  then `cps_actions_o[94]` in the decoder. Inspect its inputs or jump to its
  assignment.
- Under **Loads**, expand `M0_agen_fu_arg0` and `i_arg0` to see the address
  unit's `o_result`. Both sides can remain open at once.

Each step preserves the instance through which you entered a module. Starting
at an unbound port in a module definition shows its matching parent
instances. A return arrow marks a path back to a visited signal. Feedback
paths stop expanding at the repeated vertex. It can still appear in another
branch. Choosing **Show all** loads a larger group on demand. To follow the
editor again after opening source, click **Pinned** or press Space.

### Follow a single bit

Open `basecore_RV/TOP_basecore_RV.sv` and find `cps_actions[3]`. Hover the
select to see its driver and the comments above that assignment, including
`andi@stage2`. Right-click the name and choose **Explore signal flow** to see
the signals used by the decoder expression and the matching readers. Right-click
a write to copy its expression or return to its instance wiring.

| Cursor | F12 | Shift+F12 |
| --- | --- | --- |
| `cps_actions` | Open the declaration | Search the whole signal |
| `3` inside the brackets | Open the unique matching write in `Decoder.sv` | Show overlapping selects, whole-bus uses and directly mapped writes |

The same controls work on literal ranges such as `data[7:4]`. If the driver is
ambiguous, F12 returns to the declaration. Inspect the matching writes in
**Flow** or **Trace** to choose a destination. To browse the whole 42-bit bus,
select its declaration in **Flow**, expand **Bit assignments**, or type an
instruction name to filter the folded list.

## Reading a design

Click a tab or press Tab to switch views. Filter by name or detail, even
inside folded groups. Click a heading to toggle it or use the arrow keys and
Enter. Esc clears the filter, then returns focus to the editor. **Pin** keeps
the current results while you follow links. Press Space in the sidebar with an
empty filter to toggle it. Unpin after editing to refresh the locations.
Each tab remembers its own search and folds. Ctrl+C copies the selected
label. Shift+F10 opens the row menu. Left and Right navigate section headings.

- **Design** groups includes, modules, instances, ports by direction, parameters,
  functions and signals. A module at the cursor shows its port distribution.
  Select a direction to jump to the first corresponding declaration.
  Right-click the inspected module for **Copy instance template**. This makes
  editable named connections and parameter overrides using same-name placeholders.
  Hover an integer literal or select it in Design for decimal, hexadecimal,
  binary, set-bit count and signed interpretation where applicable. Integral
  conversion supports up to 128 bits. X and Z remain symbolic.
- **Trace** follows the cursor. On a signal, follow writes and readers to source
  lines, including simple named port connections. On a child port, see the
  parent bindings. On an instance or module type, explore parameter overrides
  and pairs of port and expression rows. Select the expression to jump to
  the local declaration when the connection is a simple net.
- **Flow** shows direct dependencies for simple assignments, including
  nonblocking updates marked with `<=`. Follow another signal to continue.
  Right-click a dependency to jump to its assignment or copy its declaration.
  Follow a child port to cross a module boundary. Select a parent binding to
  return to its expression. The graph is built on demand per document.
- **Graph** traces upstream and downstream paths across assignments and
  named instances. Expand branches in place or follow a signal to refocus.
- **Clocks** lists edge-triggered `always` and `always_ff` blocks with their
  event controls, assigned signals and widths. On a top-level module, simple
  child events are grouped by their parent signal and edge. Open **Decoder**
  to see its clocked logic, or right-click to locate the clock binding.
  Compound events and unresolved bindings appear under **Other child controls**.
  Trace a register to see its clocked writes and enclosing `if` conditions.
  The clock view uses source syntax, so conditions are shown as written and
  are not classified as resets or enables.
- **Tree** walks parent instantiations and child definitions. Repeated generated
  instances show the end of their hash. The workspace section prefers nearby
  definitions when several cores contain the same module.
- **Checks** reviews the current file for unresolved modules, named ports and
  includes, duplicate bindings, explicitly open connections, omitted inputs
  and width differences on simple nets and literal slices. It also flags
  out-of-range and reversed selects on fixed-width packed signals. Right-click
  a width difference to open the port or an omitted input to copy a suggested
  binding. Omission checks skip wildcard and positional maps. Select an issue
  to see the source. The fraction for an instance
  counts recognized, nonempty bindings among its written named ports. It does
  not include omitted ports. Open outputs and width conversions can be intentional.

VTCode resolves all colors from the active theme. Standard semantic tokens add
roles for declarations, module types, instances, ports, signals and constants
on top of the editor grammar. The sidebar and hover use theme accents with
distinct direction and status icons.

On the CPS examples, open `basecore_RV/TOP_basecore_RV.sv` and find
`Decoder inst_Decoder`. Follow `.core_instr_i` to the port in
`basecore_RV/control/Decoder.sv`. The top files for the other cores use the
same module name but resolve to their own control directories. Try **Trace** on
`cps_actions` to see the `Decoder.cps_actions_o` driver and the ALU readers.
Right-click the parent signal inside `.cps_actions_o(cps_actions)`, select
**Explore signal flow**, then right-click `fu_alu1_arg1` under **Feeds** and
jump to its assignment. Use **Alt+Left** to return.

## Build and install locally

Use Rust 1.98 or newer with the `wasm32-unknown-unknown` target and Python 3.
The API snapshot lives in `vendor/vtcode-extension-api` with its MIT license.

```powershell
rustup target add wasm32-unknown-unknown
python build.py --workspace C:\path\to\your\design
```

The build produces `verilog.wasm` next to `extension.json`. With
`--workspace` it also copies both runtime files into the selected folder's
`.vtcode/extensions/vtcode-verilog`. Open that folder with an API 3 build of
VTCode. Rebuild with the same option after changes. Use **Extensions: Rescan**
or reload the extension if VTCode was already running. A manually configured
server with the same language ID takes priority.

## Tests

```powershell
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
$env:VTCODE_CPS_ROOT = 'C:\Users\henri\Desktop\vtcode_git\scratch'
cargo test --release generated_designs -- --ignored --nocapture
```

To test actual Wasmtime activation, the editor's Ctrl+click path, document
links, live edits and sidebar rendering, run this from the VTCode checkout
that has the sample designs in `scratch`:

```powershell
$env:VTCODE_VERILOG_DIR = (Resolve-Path ..\vtcode_extensions\vtcode-ext-verilog).Path
cargo test --bin vtcode verilog_cps_wasm -- --ignored --nocapture
```

## Scope

This is a navigation index. It tokenizes source, tracks module and function
scopes, and binds common declarations and named connections. It does not
elaborate a design, evaluate conditional compilation, expand macros, interpret
file lists, or run simulation or lint. Complex generate scopes, interfaces,
package imports and computed types can be ambiguous. A literal include first
uses its relative path, then a suffix match among indexed files. Duplicate
symbols prefer explicit includes and nearby directories. Open a single design
as the workspace for projects with unrelated copies of the same modules.

VTCode supplies matching local workspace files and UTF-8 deltas for live edits.
Hidden and common build directories are skipped. The host limits scanning to
8,192 files, 32 MiB total and 8 MiB per file. The outline shows up to 3,500
rows, search up to 256 symbols, and references up to 4,096 matches.
Trace limits previews to 96 per group. Flow displays up to 80 local links
per direction and shares an index of up to 60,000 assignment edges per file
with Graph. It reports
direct data references. The clocked write list shows up to 24 writes and
the nearest four surrounding `if` conditions for each write. It does not infer
timing, cycle latency or clock domain crossings. Completion returns up to 128
entries.

Graph indexes the open path lazily. It follows named connections and direct
assignment dependencies, including simple clocked writes. It preserves
constant packed selects through equal-width direct bindings and bare copies.
More complex expressions expose contributing signals. Their individual bit
dependencies are not inferred. Unsupported bindings, conditional compilation
and procedural control flow may leave gaps. An edit can invalidate a saved
path. Use **Reload from cursor** if prompted.

Graph previews up to 12 neighbors per group, with up to 512 per group and
768 across groups after expansion. A nested branch previews six edges.
Up to 12 branches can stay open, with six indentation levels per focus.
Center a node to explore further. The host retains up to 64 navigation
steps, and the graph tracks up to 16 nested instances.

Bit tracing in Flow and Trace handles one packed dimension with nonnegative
decimal bounds and constant decimal selects. It follows one named output connection of the
same width, accounting for ascending ranges and slices with nonzero offsets.
Dynamic indices, arrays, concatenated bindings and parameterized widths need
manual review. The bit overview lists up to 512 writes. A focused slice shows
up to 64 matching writes and 96 local readers. The index searches up to 24,000
occurrences per driver query. The full-name references command remains
available for broader searches.

The semantic overlay covers up to 45,000 identifiers per file. Tracing uses
source patterns for assignments and named connections. Complex expressions,
positional connections and elaboration-dependent widths need manual review.
