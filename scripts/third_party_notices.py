"""Regenerates THIRD-PARTY-NOTICES.txt. Run from the repository root after changing dependencies."""
import json
import subprocess
from pathlib import Path


def run(*args):
    return subprocess.run(args, capture_output=True, check=True, encoding="utf-8").stdout


TARGETS = ["x86_64-pc-windows-msvc", "aarch64-apple-darwin", "x86_64-apple-darwin"]
linked = set()
for target in TARGETS:
    tree = run("cargo", "tree", "--locked", "--target", target, "-e", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}")
    linked |= {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
packages = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]
packages = [p for p in packages if (p["name"], "v" + p["version"]) in linked and p["name"] != "usage-monitor"]
RULE = "=" * 72

texts = {}
for p in sorted(packages, key=lambda p: p["name"]):
    assert "MIT" in p["license"], (p["name"], p["license"])
    folder = Path(p["manifest_path"]).parent
    present = {f.name.lower(): f for f in folder.iterdir() if f.is_file()}
    names = ("license-mit", "license-mit.txt", "license.txt", "license.md", "license")
    files = [present[n] for n in names if n in present]
    text = files[0].read_text("utf-8").strip() if files else None
    texts.setdefault(text, []).append(p)

out = [
    "THIRD-PARTY NOTICES",
    "",
    "The executables statically link the components below. The NYSL in LICENSE",
    "applies only to Usage Monitor itself, not to these components.",
    "Dual-licensed components are used under the MIT License.",
    "",
]
mit = (Path(run("rustc", "--print", "sysroot").strip()) / "share/doc/rust/licenses/MIT.txt").read_text("utf-8").strip()
for text, group in texts.items():
    out.append(RULE)
    for p in group:
        out.append(f"{p['name']} {p['version']}  {p['repository'] or ''}".rstrip())
    if text is None:
        out.append("Copyright (c) " + ", ".join(sorted({a.split(" <")[0] for p in group for a in p["authors"]} or {"the authors listed in the repository"})))
    out += [RULE, "", text or mit, ""]
unicode = (Path(run("rustc", "--print", "sysroot").strip()) / "share/doc/rust/licenses/Unicode-3.0.txt").read_text("utf-8").strip()
out += [
    RULE,
    "Rust Standard Library  https://github.com/rust-lang/rust",
    "Copyright The Rust Project Developers (see https://thanks.rust-lang.org)",
    "Third-party code inside the standard library is listed in the",
    "COPYRIGHT-library.html file shipped with each Rust toolchain.",
    RULE, "", mit, "",
    "Unicode data tables (Copyright 1991-2024 Unicode, Inc.):", "", unicode, "",
]
Path("THIRD-PARTY-NOTICES.txt").write_text("\n".join(out).replace("\r\n", "\n"), "utf-8", newline="\n")
for text, group in texts.items():
    print("no license file:" if text is None else "ok:", ", ".join(p["name"] for p in group))
