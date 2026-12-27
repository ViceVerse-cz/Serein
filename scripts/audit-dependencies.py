"""Run cargo audit with the advisory exception scoped to the local zbus backport."""
import os
from pathlib import Path
import tomllib

root = Path(__file__).resolve().parents[1]
os.chdir(root)
with Path("Cargo.toml").open("rb") as manifest:
    patch = tomllib.load(manifest)["patch"]["crates-io"].get("zbus")
with Path("Cargo.lock").open("rb") as lockfile:
    packages = [p for p in tomllib.load(lockfile)["package"] if p["name"] == "zbus"]

args = ["cargo", "audit", "--deny", "warnings"]
# cargo-audit matches local packages by name and version. Only this workspace
# patch contains the fix. Any additional or registry copy gets the full audit.
if (patch == {"path": "vendor/zbus"} and len(packages) == 1
        and packages[0]["version"] == "5.19.0" and "source" not in packages[0]):
    args.extend(["--ignore", "RUSTSEC-2026-0724"])
os.execvp(args[0], args)
