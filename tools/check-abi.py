"""Compare the x86-64 interface used by the initial KMiri workloads."""
from pathlib import Path
import json
import subprocess
import tempfile
import tomllib

root = Path(__file__).resolve().parents[1]


def locked(repo, version):
    packages = tomllib.loads((root / repo / "Cargo.lock").read_text())["package"]
    return next(p for p in packages if p["name"] == "redox_syscall" and p["version"] == version)


def run(*args, cwd=root):
    return subprocess.check_output(args, cwd=cwd, text=True).strip()


def probe(src, out):
    out.mkdir()
    (out / "Cargo.toml").write_text(f"""[package]
name = "abi_probe"
version = "0.1.0"
edition = "2024"
[dependencies]
syscall = {{ package = "redox_syscall", path = {json.dumps(str(src))} }}
[[bin]]
name = "probe"
path = "probe.rs"
""")
    (out / "probe.rs").write_text((root / "tools/probe.rs").read_text())
    return run("cargo", "run", "--quiet", "--offline", cwd=out)


with tempfile.TemporaryDirectory() as tmp:
    tmp = Path(tmp)
    dep = locked("relibc", "0.10.0")
    url, sha = dep["source"].removeprefix("git+").split("#")
    if subprocess.run(["git", "cat-file", "-e", sha], cwd=root, stderr=subprocess.DEVNULL).returncode:
        run("git", "fetch", "--no-tags", url, sha)
    run("git", "archive", sha, "syscall", "-o", tmp / "syscall.tar")
    run("tar", "-xf", tmp / "syscall.tar", cwd=tmp)
    meta = json.loads(run("cargo", "metadata", "--format-version=1", "--locked",
                          "--manifest-path", "redoxfs/Cargo.toml", "--filter-platform", "x86_64-unknown-linux-gnu"))
    fs = locked("redoxfs", "0.9.5")
    manifest = next(p["manifest_path"] for p in meta["packages"]
                    if all(p[k] == fs[k] for k in ("name", "version", "source")))
    reference = None
    for name, src in [("kernel", root / "syscall"), ("relibc", tmp / "syscall"),
                      ("redoxfs", Path(manifest).parent)]:
        result = probe(src, tmp / name)
        print(name, result)
        if reference is not None and reference != result:
            raise SystemExit(f"ABI mismatch: {name}")
        reference = result
