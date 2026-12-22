# RTL Navigator for VTCode

Navigate VHDL, Verilog and SystemVerilog using a self-contained Wasm extension. VTCode
API 3 runs the index in a background worker. No external HDL tool is required.

## Install

In VTCode 0.12.0 or newer, open **Extensions**, find **RTL Navigator** under
**Marketplace**, and choose **Install**. Open a design folder and select a
VHDL, Verilog or SystemVerilog file. Ctrl+click a symbol to jump to its
definition, or right-click a signal and choose **Open signal graph**.

If you previously installed a local build, move it out of the extensions
folder before installing the marketplace version.

## Click through a design

Ctrl+click (or F12) goes to the other end of whatever is under the pointer:

| On | Goes to |
| --- | --- |
| A signal that is used | Its declaration |
| A signal's own declaration | Its assignments, or the instance output that drives it |
| An instance or module type | The module |
| A module's own name | Every place that instantiates it |
| A port's own declaration in a module | What each instance connects to it |
| `.port(...)`, or an argument of a positional connection | The child port, or the signal |
| `req.valid`, an imported name, `pkg::name` | The struct field or the package item |

**Ctrl+F12** goes straight to the drivers of a signal from anywhere it is
used, or to the instances of a module. **Shift+F12** lists every use,
including the instances that connect the port in other files. The same
commands are in the right-click menu.

One answer opens directly. Several are listed with their source lines, a mark
for reads, writes and connections, and their files. Type to filter the list
and click a row or press Enter. Alt+Left returns.

Hover over a signal to see what drives it, or over a module to see where it
is instantiated. Click a row in the card to go there.

**RTL → Browse → Hierarchy** opens in both directions, up to twelve levels:
**Instantiated by** leads up to the testbench, **Instances** down to the
leaves.

Files do not have to be opened or listed first. The files you open are
indexed, and modules, packages and instances elsewhere in the workspace are
found by name when you ask for them. This needs a VTCode version with
on-demand hardware sources (after 0.25.0). Older versions index the current
folder, and only find what is in it.

## See which files are active

Open an HDL file and select **RTL → Browse → Files** in the activity bar
(**◈ RTL Navigator** in VTCode 0.23.0 and older).
You can also right-click in the editor and choose **Show active RTL files**.

On VTCode builds with the new source browser, **Files** has its own row
below the view tabs. It is available from Browse, Signals and Review.
Select the row again to return to the last tool.

The count includes every source and header loaded so far. Following a name
into another file adds that file. A folder or list you choose is loaded as a
whole.

- Expand a folder to see its files. The number beside each folder counts
  files directly in it. Right-click a heading for **Collapse all** or
  **Expand all**.
- Type a filename or folder name to filter. For example, `control decoder`
  finds filenames containing `decoder` in the `control` folder. Press Esc
  to clear the filter.
- The current file is highlighted. Click a file or press Enter to open
  its first design unit, or the start of the file if it has none.
  Right-click a file for **Copy file path**.
- Large indexes start with a folder picker. Select a folder and, if
  needed, a group of files. Filtering applies to the current level.
  Use **Back** or Backspace to return to the previous level.

## Choose the files in a design

**VTCode 0.12.0** users can open the individual design folder as a workspace
to isolate it. This release of VTCode indexes the workspace and has no
source selector. **Browse → Files** still shows what the editor supplied.
Equally ranked definitions are left unresolved to avoid showing port widths
from the wrong module.

### VTCode builds with source selection

The **Files** row shows **Folder** or **List**, the active source name
and the indexed file count. Hover over the row to see the workspace path.
Use **↻ Refresh** or F5 in Files to rescan.
With no file open, the navigator opens directly in Files. Choose sources
before opening your first file. Closing the last editor leaves the design
available for browsing.

In remote workspaces, install RTL Navigator on the computer running the
VTCode client. Remote source selection requires a client and headless service
that both support remote Wasm language sources (protocol 39 or newer).
Choose a folder or file list inside the remote workspace. The remote host
resolves paths in the list, and the extension indexes the sources locally.
The host stores the workspace by its real path. You can still type or list
another spelling of it, such as a linked home folder; VTCode asks the host
where that path really is.

In an empty window, click **◈** in the activity bar to load extensions, then
open **RTL**.
Choosing a folder opens it as a workspace. Choosing a list opens its
containing folder as the workspace. If a list refers to sibling folders,
open their common parent in VTCode first. Browse within the workspace or
paste a path into the bottom field. Relative paths start in the displayed folder.

- **Choose folder…** → **Use folder** indexes matching sources in the chosen
  folder and its subfolders. This also leaves file list mode.
- **Choose file list…** → **Use file list** restricts the index to the
  sources in a selected `.f`, `.F`, `.flist` or `.files` file. The header
  shows **List** and the filename. A list is only used when you select it.

By default the whole workspace is searched, but only the files that belong
together are loaded. Unsaved edits take precedence over disk. If the
workspace holds several copies of a module, all of them are listed; choose a
folder or list to look at just one design.

The editor stays put. Files you have open stay available next to the
selection. Entries of a list that do not exist are counted in the header.
A list without any source is refused and the previous sources are kept.
In larger designs the folder containing the current file opens automatically.
Other folders start collapsed. The header flags skipped files and limits.

Click **⋯** on the Files row or press **Alt+S** with the sidebar focused
to refresh, return to the editor file's folder or pick a nearby list. Nearby
list shortcuts require the current file to be a member. Selections last for
the current session.

Use one source path per line, absolute inside the workspace or relative to the list.
You can choose, or list sources in, generated and hidden folders such as
`build` or `.bender`. Links must point inside the workspace.
Compiler switches and nested lists are not expanded. For a copied design,
an absolute list can be rebased when the active file and its design folder
uniquely identify the old root. Without an editor, all entries must agree
on the same original folder matching the list's directory name. The host never reads sources outside the
workspace from a list.

## Choose a view

Open **RTL** in the activity bar. The first row chooses a task. The next row shows
the tools for that task. Each group remembers the last tool you used.

| Question | View |
| --- | --- |
| Where is this declared? | Browse → Outline |
| Where is this module used? What does it instantiate? | Browse → Hierarchy |
| Which files are currently indexed? | Files (any view) |
| Which lines read or write this net? How is this instance wired? | Signals → Uses |
| Which signals directly drive or consume this value? | Signals → Drivers & loads |
| How does a value travel through multiple instances? | Signals → Graph |
| Which signals change on this edge? | Review → Clocks |
| Are the ports connected correctly? | Review → Port checks |

**↗ opens source.** Hover over a source row or select it with the arrow
keys to preview the file, line and highlighted code in the footer. The preview
uses unsaved edits from open buffers. For unopened files it uses short excerpts
from the index when available, falling back to the row text. Small panels
automatically shorten or hide the excerpt.
Click the name or press Enter to jump there. Use Alt+Left to return in the editor.
**▸ expands** a section or branch in place. **Follow ›** moves through the
graph without moving the editor. On narrow panels the button reads **›**.
The footer describes the current target. Right-click for additional actions.

**Try it in Outline.** Put the cursor on `P0Offset` in `Module_DataMemory.sv`.
Click **2 writes · 1 read** to see all three source lines in **Uses**. Select
a write to preview its assignment. The editor stays in place until you open
a source row. These counts cover local uses, including direct connections.
For frequently used signals the shortcut says **Find reads and writes** to
avoid counting hundreds of references on every cursor move.

Use a VTCode build with grouped views, source previews and shared navigation
for all controls in 0.8. Older API 3 builds may show a flat tab list, display
the counts as text, or reset the signal when changing tabs.

## Mixed-language navigation

Open a folder containing both sides of the design. One worker reads
`.v`, `.vh`, `.sv`, `.svh`, `.vhd`, `.vhdl`, `.vho` and `.vht` files.
F12 on the formal name in `valid => ready_i` or `.valid(ready_i)` opens
the child port. F12 on `ready_i` opens the local signal. Hover shows the
binding, original declaration spelling, source file and language. Follow
a branch in **Graph** to keep the current instance path, including when
several instances share a definition.

* **Outline** groups entities, architectures, labelled processes, types,
  generics, constants, enumeration values and signals. Inspect an entity or module and use
  the row menu to copy an instantiation in either language. A VHDL
  component instance of a Verilog module assumes a compatible component
  declaration in scope.
* **Hierarchy** shows both direct entity instantiations and component instances.
  Jump through `entity work.child`, or follow a local package with
  `use work.pkg.all`. Ordinary VHDL identifiers are case insensitive.
  Verilog references remain case sensitive. VHDL callers can use a unique
  case-insensitive match for a Verilog name. F12 on an enumeration value
  such as `ST_IDLE` jumps to its type declaration. Workspace packages also
  appear in **Outline** under **Imported packages**.
* **Uses**, **Drivers & loads** and **Graph** follow assignments, named ports and
  direct literal slices. For a VHDL vector `0 to 7` connected to a Verilog
  bus `[7:0]`, bit `(5)` connects to `[2]`. Dynamic ranges stay symbolic.
* **Clocks** shows writes inside processes with `rising_edge(clk)` or
  `falling_edge(clk)` and the surrounding conditions. **Port checks** covers
  named port and generic maps, including `open`, repeated bindings, unknown
  names, omitted required inputs and known width mismatches. An open output
  is informational.
* In a VHDL `generic map` or `port map`, request completion after the
  opening parenthesis or a comma. Suggestions exclude names already bound.

## Try it

Open a folder that contains the design, including its headers. The default
suffixes are `.v`, `.vh`, `.sv` and `.svh`, including uppercase forms.

| Action | Result |
| --- | --- |
| Right-click in source | Choose **Open signal graph** on a net or port, or choose a browse, signal or review action |
| Right-click in the sidebar | Additional jump targets, copy actions, view shortcuts, pinning and folding |
| Inlay hints | Direction and width, grouped by port name on lines with multiple bindings |
| Code completion | Local declarations, workspace types and macros, available named ports and parameter overrides after a dot |
| Folding | Entities, architectures, processes, port maps, modules, functions and control blocks |
| Hover | Direction, bit width, drivers, instances, connected endpoint, local uses and declaration. Rows with a file and line open on click |
| Ctrl+click or F12 | Follow a signal, function, macro, module type, instance, port, field, parameter or quoted include. On a declaration, go to its drivers or instances |
| Ctrl+F12 | Go to the drivers of a signal or the instances of a module |
| Shift+F12 | List references to the resolved declaration in all files that use it |
| Ctrl+T | Search workspace symbols, with exact matches first |
| Alt+Left | Return to the previous location |
| **RTL** in the activity bar | Show the sidebar, also available via **View: Show RTL Navigator** |

The two names in `.data_i(bus)` go to different places. Follow `data_i` to
the input port in the child module, or follow `bus` to the parent signal.
The outline summary links to the other end of simple named connections.

### Read a connection

Hover the port in `.clock(clock)` to see the child input, its width, the
instance and the parent signal. Hover the argument in parentheses for the
parent’s perspective. The card reports direct child inputs and outputs,
local reads and writes, clocked writes, and known width mismatches. It
skips usage counts for names with more than 512 occurrences in one file.
Counts describe source references and direct bindings, not elaborated fan-out.

VTCode puts hints after the source text. For example, `.clock(clock), .reset(reset)`
shows `→ in · 1b  clock, reset`. A change in direction, width or connection
status starts another group. This works for VHDL associations too. Up to
32 ports per line are analyzed, and additional ports are counted at the end.
Hover an individual port for details if the line extends beyond the viewport.

A simple `[W-1:0]` or `(W-1 downto 0)` port uses a named decimal override
from its instance. More complex widths stay symbolic. A sized literal or
constant slice shows its own width when it differs from the port.

### Explore a signal graph

Use a VTCode build with interactive sidebar navigation. Right-click a net or
port and choose **Open signal graph**, or select **Graph** in the sidebar.
The graph follows the cursor until you pin it. **Drivers** are upstream data
sources. **Loads** are downstream consumers. **Clock & conditions** shows events
and surrounding `if` expressions. **Controls** follows those edges in reverse.
The register symbol and `<=` mark nonblocking assignments in Verilog and
writes in edge-triggered VHDL processes.

| Gesture | Result |
| --- | --- |
| Click a triangle, or press Right | Expand a branch in place. Press Right again to enter it. |
| Left | Collapse the current branch or move to its parent |
| Click **Follow ›** or press Shift+Enter | Center the graph on that signal without moving the editor |
| Click **‹ Back** on a history row or the header | Revisit an earlier signal with its branches and selection restored |
| Backspace with an empty filter, or Ctrl+Home | Return one step, or return to the root |
| Click a signal name, press Enter or F12 | Open the declaration and pin the graph. Use a row’s menu for the assignment, condition or wiring. |
| Type, then Esc | Filter visible paths while retaining their ancestors, then clear the filter |
| Right-click the focused signal | Copy the instance path or the navigation history with source locations |

Try `nr_vdsp/TOP_nr_vdsp.sv`. Start at `M0_A_r` and expand `M0_A_r_o`,
then `data`. The two sides of the register lead to different places.

- Expand `M0_A_w_i` for the incoming data path through `M0_A_w`.
- Expand `wap_update_0` for the update condition. Follow `cps_actions[94]`,
  then `cps_actions_o[94]` in the decoder. Inspect its inputs or jump to its
  assignment. Switch to **Uses** or **Drivers & loads** to see the same
  decoder bit. Return to **Graph** to continue at the same node with the
  expanded branches and selection intact.
- Under **Loads**, expand `M0_agen_fu_arg0` and `i_arg0` to see the address
  unit's `o_result`. Both sides can remain open at once.

Each step preserves the instance through which you entered a module. Starting
at an unbound port in a module definition shows its matching parent
instances. A return arrow marks a path back to a visited signal. Feedback
paths stop expanding at the repeated vertex. It can still appear in another
branch. Choosing **Show all** loads a larger group on demand. To follow the
editor again after opening source, click **Unpin** or press Space.

### Follow a single bit

Open `basecore_RV/TOP_basecore_RV.sv` and find `cps_actions[3]`. Hover the
select to see its driver and the comments above that assignment, including
`andi@stage2`. Right-click the name and choose **Show drivers and loads** to see
the signals used by the decoder expression and the matching readers. Open
the write to reach the assignment or its expression to reach the right-hand
side. Expand **Driver notes** to read the generated comments. Selecting a
note jumps to its original comment line. Right-click a write to copy its
expression or return to its instance wiring.

| Cursor | F12 | Shift+F12 |
| --- | --- | --- |
| `cps_actions` | Open the declaration | Search the whole signal |
| `3` inside the brackets | Open the unique matching write in `Decoder.sv` | Show overlapping selects, whole-bus uses and directly mapped writes |

The same controls work on literal ranges such as `data[7:4]`. If the driver is
ambiguous, F12 returns to the declaration. Inspect the matching writes in
**Drivers & loads** or **Uses** to choose a destination. To browse the whole 42-bit bus,
select its declaration in **Drivers & loads**, expand **Bit assignments**, or type an
instruction name to filter the folded list.

## Reading a design

Click a tab or press Tab to switch views. Search by combining words in any
order. For example, `signals 7b offset` finds seven-bit offset signals even
when **Signals** is folded. Click a heading to toggle it or use the arrow
keys and Enter. Esc clears the search and restores your previous position.
Press Esc again to return focus to the editor. **Pin** keeps
the current results while you follow links. Press Space in the sidebar with an
empty filter to toggle it. All three **Signals** tabs share the current path
and pin. Opening source from a path keeps that path pinned. Unpin to follow
the editor again. Switching to another group returns to the editor cursor.
Each tab remembers its own search and folds. Ctrl+C copies the selected
label. Shift+F10 opens the row menu. Left and Right navigate section headings.

- **Outline** groups includes, modules, instances, ports by direction, parameters,
  functions and signals. A module at the cursor shows its port distribution.
  Select a direction to jump to the first corresponding declaration.
  Right-click the inspected module for **Copy instance template**. This makes
  editable named connections and parameter overrides using same-name placeholders.
  Hover an integer literal or select it in Outline for decimal, hexadecimal,
  binary, set-bit count and signed interpretation where applicable. Integral
  conversion supports up to 128 bits. X and Z remain symbolic.
- **Uses** follows the cursor. On a signal, follow writes and readers to source
  lines, including simple named port connections. On a child port, see the
  parent bindings. On an instance or module type, explore parameter overrides
  and one row per port with the connected expression and known width.
  Open the row to see the wiring. Right-click for the port declaration
  or **Go to local signal** when connected to a simple net.
- **Drivers & loads** shows direct dependencies for simple assignments, including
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
- **Hierarchy** walks parent instantiations and child definitions. Repeated generated
  instances show the end of their hash. The workspace section prefers nearby
  definitions when several cores contain the same module.
- **Port checks** reviews the current file for unresolved modules, named ports and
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
same module name but resolve to their own control directories. Try **Uses** on
`cps_actions` to see the `Decoder.cps_actions_o` driver and the ALU readers.
Right-click the parent signal inside `.cps_actions_o(cps_actions)`, select
**Show drivers and loads**, then right-click `fu_alu1_arg1` under **Local loads** and
jump to its assignment. Use **Alt+Left** to return.

## Build and install locally

Use Rust 1.98 or newer with the `wasm32-unknown-unknown` target and Python 3.
The API snapshot lives in `vendor/vtcode-extension-api` with its MIT license.

```powershell
rustup target add wasm32-unknown-unknown
python build.py --workspace C:\path\to\your\design
```

The build produces `rtl.wasm` next to `extension.json`. With
`--workspace` it also copies both runtime files into the selected folder's
`.vtcode/extensions/vtcode-rtl`. Open that folder with an API 3 build of
VTCode. Rebuild with the same option after changes. Use **Extensions: Rescan**
or reload the extension if VTCode was already running. A manually configured
server with the same language ID takes priority.

When upgrading from Verilog Navigator, move the old
`.vtcode/extensions/vtcode-verilog` installation out of the extensions
directory before rescanning. The new ID is `vtcode.rtl` and the shared
language server ID is `rtl`. Only one copy should claim the Verilog files.

## Tests

```powershell
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
$env:VTCODE_CPS_ROOT = 'C:\Users\henri\Desktop\vtcode_git\scratch'
cargo test --release generated_designs -- --ignored --nocapture
cargo test --release open_source_designs -- --ignored --nocapture
```

To test actual Wasmtime activation, the editor's Ctrl+click path, document
links, live edits and sidebar rendering, run this from the VTCode checkout
that has the sample designs in `scratch`:

```powershell
$env:VTCODE_RTL_DIR = (Resolve-Path ..\vtcode_extensions\vtcode-ext-rtl).Path
cargo test --bin vtcode rtl_cps_wasm -- --ignored --nocapture
cargo test --bin vtcode rtl_mixed_wasm -- --ignored --nocapture
cargo test --bin vtcode rtl_sidebar_wasm_memory -- --ignored --nocapture
```

The two optional mixed RTL tests expect the following folders beneath
`scratch/rtl-samples`. Ordinary unit tests use self-contained examples.

* `cocotb/` contains both `toplevel` and `endian_swapper` in `.sv` and
  `.vhdl` from [cocotb](https://github.com/cocotb/cocotb/tree/master/examples/mixed_language/hdl).
  Open `toplevel.vhdl` or `toplevel.sv` and trace `sv_to_vhdl_valid`.
* `axis-uart/` contains the four RTL files from
  [AXI-Stream UART](https://github.com/svnesbo/axistream_uart/tree/main/src/rtl).
  Try **Clocks** on `uart_tx.vhd` or follow `baud_gen_enable` into `baud_gen`.

## Scope

When an entity and its architecture live in different files, navigation
targets the interface declaration. The graph follows the ports into the
architecture when the implementation is unambiguous. Different library
mappings, configurations and multiple architectures for one entity can
require manual selection in the source. Clock detection recognizes common
single-edge processes. Other forms such as `clk'event` require manual review.

This is a navigation index. It tokenizes source, tracks common scopes, and
binds declarations and named connections. It does not
elaborate a design, evaluate conditional compilation, expand macros, interpret
compiler flags, or run simulation or lint. Complex generate scopes, interfaces
and computed types can be ambiguous. A literal include first
uses its relative path, then a suffix match among indexed files. Duplicate
symbols prefer explicit includes and nearby directories. If definitions tie,
narrow the source folder or choose a list that includes just one copy.

VTCode supplies matching workspace files and UTF-8 deltas for live edits.
Folder scans skip hidden and common build directories below the chosen
folder. The host limits scanning to
8,192 files, 32 MiB total and 8 MiB per file. The outline shows up to 3,500
rows, search up to 256 symbols, and references up to 4,096 matches.
Uses limits previews to 96 per group. Drivers & loads displays up to 80 local links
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

Bit tracing in Drivers & loads and Uses handles one packed dimension with nonnegative
decimal bounds and constant decimal selects. It follows one named output connection of the
same width, accounting for ascending ranges and slices with nonzero offsets.
Dynamic indices, arrays, concatenated bindings and parameterized widths need
manual review. The bit overview lists up to 512 writes. A focused slice shows
up to 64 matching writes and 96 local readers. The index searches up to 24,000
occurrences per driver query. The full-name references command remains
available for broader searches.

The semantic overlay covers up to 45,000 identifiers per file. Tracing uses
source patterns for assignments and named connections. Complex expressions
and elaboration-dependent widths need manual review.
