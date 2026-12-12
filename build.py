"""Build the standalone WASM module and optionally install it in a workspace."""
import argparse
from pathlib import Path
import shutil
import subprocess

root = Path(__file__).resolve().parent
parser = argparse.ArgumentParser()
parser.add_argument("--workspace", type=Path, help="install in this workspace's .vtcode/extensions")
args = parser.parse_args()
target = "wasm32-unknown-unknown"
subprocess.run(["cargo", "build", "--locked", "--release", "--target", target,
                "--target-dir", str(root / "target")], cwd=root, check=True)
shutil.copyfile(root / "target" / target / "release" / "vtcode_verilog.wasm", root / "verilog.wasm")
if args.workspace:
    dest = args.workspace.resolve() / ".vtcode" / "extensions" / "vtcode-verilog"
    dest.mkdir(parents=True, exist_ok=True)
    for name in ("verilog.wasm", "extension.json"):
        shutil.copyfile(root / name, dest / name)
    print(f"Installed in {dest}")
