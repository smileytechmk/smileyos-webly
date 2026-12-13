"""Inventory locked registry crates and reproduce their packaged notices."""
import json
from pathlib import Path
import subprocess
import sys

root = Path(__file__).resolve().parent.parent
graph = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--locked", "--offline",
     "--filter-platform", "aarch64-apple-darwin"], cwd=root
))
parts = ["Webly development workspace (including test and example dependencies)"]
for pkg in sorted(graph["packages"], key=lambda p:(p["name"],p["version"])):
    if not pkg["source"]:
        continue
    d = Path(pkg["manifest_path"]).parent
    parts.append(f"{pkg['name']} {pkg['version']}   {pkg['license']}\nhttps://crates.io/crates/{pkg['name']}/{pkg['version']}")
    candidates = sorted(d.glob("LICENSE*"))
    licenses = [p for p in candidates if p.name.startswith("LICENSE-MIT")] or [
        p for p in candidates if p.name in ("LICENSE","LICENSE.txt","LICENSE.md")
    ]
    if not licenses:
        raise RuntimeError(f"Missing license for {pkg['name']}")
    for p in licenses+sorted(d.glob("NOTICE*"))+sorted(d.glob("COPYRIGHT*")):
        parts.append("\n".join(line.rstrip() for line in p.read_text().strip().splitlines()))
out = root / "notices" / "dependencies.txt"
text = "\n\n".join(parts)+"\n"
if "--check" in sys.argv:
    if text != out.read_text():
        raise SystemExit("Check updated package licenses and regenerate notices")
else:
    out.write_text(text)
