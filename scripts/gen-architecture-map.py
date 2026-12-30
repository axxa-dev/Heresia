#!/usr/bin/env python3
"""Generate and verify the versioned architecture map from this checkout."""

import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import runpy
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = "heresia/architecture-view@1"
MAX_BYTES = 256 * 1024
ARCH = "docs/architecture.md"
APP = "crates/heresia-app/src/"
UI = "crates/heresia-ui/src/"
CORE = "crates/heresia-core/src/"
API = "crates/heresia-api/src/"
HOST = "crates/heresia-plugins/src/"
PRIVATE = re.compile(
    r"(?i)[a-z][a-z0-9+.-]*://|(?:^|[\s\"'])/(?:home|users|tmp|var|run|etc|root)/|"
    r"\b\d{1,3}(?:\.\d{1,3}){3}\b|\b[\w.+-]+@[\w.-]+\.[a-z]{2,}\b|\b(?:localhost|[\w-]+\.(?:local|lan|internal))\b"
)
# These are selected explanations, not extracted source text or extension metadata.
# Curated source anchors fail generation when their path or marker disappears.
PARTS = (
    ("overview", "window", "Desktop window", "ui", UI + "main.rs", "fn main()", "Draws the workbench and turns user input into requests to the desktop owner."),
    ("overview", "owner", "Desktop owner", "service", APP + "desktop/owner.rs", "fn run", "Holds the profile lease, coordinates sampling and extensions, and dispatches system operations."),
    ("overview", "monitor", "System monitor", "worker", CORE + "monitor.rs", "pub struct Monitor", "Samples local processes, devices and load without depending on the window or any extension."),
    ("overview", "service-host", "Extension host", "service", APP + "desktop/owner/extensions.rs", "struct Extensions", "Runs only extensions admitted by the owner and gives the window admitted contributions."),
    ("overview", "fetcher", "Distribution fetcher", "worker", "crates/heresia-store-fetch/Cargo.toml", 'name = "heresia-store-fetch"', "Fetches bounded data for Store and application updates in a separate process. The caller checks the signed data."),
    ("overview", "diagnostics", "Crash capture", "worker", "crates/heresia-diag/src/main.rs", "fn main()", "Optional Linux helper observes its own application window and writes a local crash report."),
    ("window", "workbench", "Workbench state", "ui", UI + "app.rs", None, "Maintains the presentation state separately from the toolkit and system collectors."),
    ("window", "window-render", "Native renderer", "ui", UI + "window.rs", None, "Runs the Xen window and draws views and bounded extension frames."),
    ("window", "visible-demand", "Visible process demand", "data", UI + "app/demand.rs", None, "Reports the visible rows and selected process without collecting their data in the window."),
    ("monitor", "collect", "Collect OS data", "worker", CORE + "collector.rs", None, "Collects OS observations and keeps unavailable fields distinct from observed values."),
    ("monitor", "history", "Performance history", "data", CORE + "performance.rs", None, "Builds device and metric catalogs and keeps timestamped performance history."),
    ("monitor", "containers", "Local containers", "feature", CORE + "containers.rs", None, "Lists workloads through local container engines; lifecycle commands require exact target confirmation in the workbench."),
    (None, "code", "Workspace crates", "library", "Cargo.toml", "[workspace]", "Follow declared dependencies between first-party Cargo workspace members."),
    (None, "extensions", "Extension boundary", "service", "docs/api/README.md", "## Security boundaries", "Follow an extension request through its contract, worker and host permission checks."),
    ("extensions", "contract", "Guest contract", "library", API + "service_bus.rs", "pub enum HostMethod", "Defines versioned service routes, typed operations and the host service vocabulary."),
    ("extensions", "worker", "Guest worker", "worker", "crates/heresia-plugin-runtime/src/lib.rs", "pub fn run(", "Runs the admitted guest in its own process. The WASM runtime applies memory, fuel and stack limits."),
    ("extensions", "grants", "Permission decisions", "config", APP + "desktop/owner/extensions.rs", None, "The desktop owner applies the saved grants for the admitted package and governs extension lifecycle."),
    ("extensions", "broker", "Service broker", "service", HOST + "host/broker.rs", None, "Routes named service requests and events. The caller comes from worker identity, not the request payload."),
    ("extensions", "contributions", "Admitted contributions", "ui", UI + "app/plugin_view.rs", None, "Shows admitted contributions without loading guest code into the window."),
    ("extensions", "store", "Store approvals", "service", APP + "store_branch.rs", "fn authenticate(", "Verifies signed approvals and version floors. A source tree or Store link can identify an extension but cannot approve it."),
    ("extensions", "installer", "Package review", "service", APP + "plugin_cli.rs", "fn install_package_from(", "The native window and CLI stage the same bytes and ask for the license and notice. Installation grants nothing."),
    ("extensions", "action", "Action confirmation", "service", APP + "plugin_host/action.rs", "pub fn request_action(", "Binds a decision to a worker and a current executable. A hash lookup never authorizes an upload."),
    ("extensions", "cli", "Command line", "feature", APP + "desktop/owner/extensions/cli.rs", "fn command(", "Live Linux commands go through the running owner. A file action selects an executable in its current snapshot."),
    (None, "delivery", "Build and delivery", "script", "docs/development.md", "## Signed distribution", "Building, verifying and publishing have separate entry points."),
    ("delivery", "build", "Build desktop programs", "script", "build.sh", None, "Builds the optimized desktop artifacts without installing or publishing them."),
    ("delivery", "quality", "Run quality gates", "script", "check.sh", None, "Runs the workspace check entry point; the gate stops on failure."),
    ("delivery", "stage", "Stage a development install", "script", "scripts/dev.py", None, "Prepares and verifies the staged binaries before a user installation."),
    ("delivery", "sign", "Sign application artifacts", "script", APP + "store/publish.rs", None, "Produces the signed checksum list and the program archive. The signing key stays out of the archive."),
    ("delivery", "publish", "Publish the application release", "script", ".github/workflows/release-deploy.yml", "  github:", "A separate workflow verifies the release author and publishes the signed assets when approved."),
    ("delivery", "install-update", "Verify an update before install", "service", APP + "app_update.rs", None, "Verifies the signed checksums and installed program inventory before an eligible Linux user installation is replaced."),
)
FLOW_ROWS = (
    ("sampling", "A snapshot reaches the window", "Follow visible demand and OS samples across the desktop boundary.",
     ("visible-demand", "owner", "monitor", "collect", "history", "window-render")),
    ("extension-call", "An extension calls a service", "Follow a declared request without giving the worker direct access to the host's resources.",
     ("contract", "worker", "grants", "broker", "contributions")),
    ("store-review", "From Store to an enabled extension", "An approval authenticates a package. Only the person installing it can grant access.",
     ("store", "installer", "grants", "worker", "contributions")),
    ("file-action", "A file action from the CLI", "Follow a process-bound confirmation through the owner and the worker.",
     ("cli", "action", "worker", "broker")),
    ("signed-release", "Build to verified update", "Follow the difference between built, signed, published and installed.",
     ("build", "sign", "publish", "install-update")),
)
RELATIONS = (
    ("overview", "window", "owner", "rpc", "User intent, snapshots and replies"),
    ("overview", "owner", "monitor", "call", "Sampling and system work"),
    ("overview", "owner", "service-host", "rpc", "Worker lifecycle and contributions"),
    ("overview", "owner", "fetcher", "data", "Bounded Store downloads"),
    ("overview", "window", "diagnostics", "config", "Optional Linux crash capture"),
    ("overview", "window", "fetcher", "data", "Separate application update checks"),
    ("extensions", "contract", "worker", "import", "Wire contract and guest SDK"),
    ("extensions", "store", "installer", "data", "Verified package and approval"),
    ("extensions", "installer", "grants", "config", "Fresh permission review"),
    ("extensions", "cli", "action", "call", "Select a running executable"),
    ("extensions", "action", "worker", "rpc", "Confirmed action"),
    ("extensions", "worker", "broker", "rpc", "Versioned call or subscription"),
    ("extensions", "grants", "broker", "config", "Current caller grants"),
    ("extensions", "worker", "contributions", "data", "Only admitted contributions reach the window"),
    ("delivery", "build", "stage", "data", "Staged development binaries"),
    ("delivery", "build", "sign", "data", "Release binaries"),
    ("delivery", "sign", "publish", "data", "Archive and signed checksums"),
    ("delivery", "publish", "install-update", "data", "Signed release assets"),
)


def repo_file(path):
    candidate = ROOT / path
    if candidate.resolve() != candidate or not candidate.is_file():
        raise ValueError(f"Architecture source is missing or symlinked: {path}")
    return candidate


def anchor(path, marker=None):
    for line, text in enumerate(repo_file(path).read_text(encoding="utf-8").splitlines(), 1):
        if marker is None or marker in text:
            return {"path": path, "line": line}
    raise ValueError(f"Architecture source anchor not found: {path}: {marker}")


def revision(inputs):
    commit, date = subprocess.check_output(
        ["git", "show", "-s", "--format=%H%n%cI", "HEAD"], cwd=ROOT, text=True, timeout=5
    ).splitlines()
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise ValueError("Expected a complete Git revision")
    utc = datetime.fromisoformat(date).astimezone(timezone.utc)
    changed = subprocess.check_output(
        ["git", "status", "--porcelain", "--untracked-files=normal", "--", *sorted(inputs)],
        cwd=ROOT, timeout=10,
    )
    return {"commit": commit, "date": utc.strftime("%Y-%m-%dT%H:%M:%SZ"), "modified": bool(changed)}


def workspace():
    root = tomllib.loads(repo_file("Cargo.toml").read_text(encoding="utf-8"))["workspace"]
    members = {}
    for member in root["members"]:
        if not re.fullmatch(r"crates/heresia(?:-[a-z0-9-]+)?|xtask", member):
            raise ValueError("Architecture map expects explicit first-party workspace members")
        path = f"{member}/Cargo.toml"
        manifest = tomllib.loads(repo_file(path).read_text(encoding="utf-8"))
        name = manifest["package"]["name"]
        if name != Path(member).name or name in members:
            raise ValueError("Architecture workspace package does not match its member directory")
        members[name] = (path, manifest)
    return members, root.get("dependencies", {})


def crate_summary(name, manifest):
    for line in repo_file(ARCH).read_text(encoding="utf-8").splitlines():
        prefix = f"| `{name}` | "
        if line.startswith(prefix) and line.endswith(" |"):
            return line[len(prefix):-2]
    return manifest["package"].get("description", "First-party workspace crate.")


def ref(name):
    return "root" if name == "overview" else f"n:{name}"


def make_publication():
    compile_diagrams = runpy.run_path(str(ROOT / "site/architecture/diagram.py"))["compile_diagrams"]
    nodes, links = {}, []
    boards = {
        "overview": {"title": "System overview", "read": "Start at the native window and follow what crosses each process boundary."},
        "code": {"title": "Rust workspace", "read": "Select a crate to inspect its source and declared dependencies."},
        "extensions": {"title": "Extension boundary", "read": "Extensions are separate programs. A declaration does not grant a permission."},
        "delivery": {"title": "Build and delivery", "read": "A compiled program is not an installed build or a signed release."},
    }
    for parent, key, label, kind, path, marker, summary in PARTS:
        nodes[key] = dict(id=key, parent=None if parent == "overview" else parent, label=label,
                          kind=kind, summary=summary, source=anchor(path, marker), facts={})
    for key, title in (("code", "Code"), ("extensions", "Extensions"), ("delivery", "Delivery")):
        nodes[key]["parent"] = None
        boards[key]["badge"] = title
    for key, board in boards.items():
        parent = None if key == "overview" else key
        board["cards"] = [ref(n) for n, value in nodes.items()
                          if value["parent"] == parent and n not in boards]

    def link(a, b, kind, label, board=None, detail=""):
        value = dict(a=ref(a), b=ref(b), k=kind, labels=[label], desc=detail, structural=False)
        if board is not None:
            value["board"] = ref(board)
        links.append(value)

    for board, a, b, kind, label in RELATIONS:
        link(a, b, kind, label, board)

    members, inherited = workspace()
    for name, (path, manifest) in members.items():
        key = f"crate-{name}"
        nodes[key] = dict(id=key, parent="code", label=name, kind="library", evidenceKind="Crate",
                          summary=crate_summary(name, manifest), source=anchor(path, f'name = "{name}"'), facts={})
        boards["code"]["cards"].append(ref(key))
        for table in (manifest, *manifest.get("target", {}).values()):
            for scope in ("dependencies", "build-dependencies", "dev-dependencies"):
                for alias, spec in table.get(scope, {}).items():
                    if not isinstance(spec, dict):
                        continue
                    from_workspace = spec.get("workspace", False)
                    spec = inherited[alias] if from_workspace else spec
                    package = spec.get("package", alias) if isinstance(spec, dict) else alias
                    if package in members and isinstance(spec, dict) and "path" in spec:
                        base = ROOT if from_workspace else (ROOT / path).parent
                        if (base / spec["path"]).resolve() == (ROOT / members[package][0]).parent:
                            link(key, f"crate-{package}", "import", "Depends on", detail=scope)

    def step(key):
        return {"ref": ref(key), "note": nodes[key]["summary"]}

    board_refs = {ref(key): board for key, board in boards.items()}
    views = [(ref(key), name) for key, name in (("overview", "Overview"), ("code", "Code"),
                                                ("extensions", "Extensions"), ("delivery", "Delivery"))]
    projection = list(nodes.values())
    inputs = {n["source"]["path"] for n in projection} | {
        "scripts/gen-architecture-map.py", "site/architecture/diagram.py", ARCH, "Cargo.toml",
    }
    graph = dict(schema=SCHEMA, source=revision(inputs),
                 project={"name": "Heresia", "summary": "A native workbench, a desktop owner, local collectors and optional isolated guests."},
                 nodes=projection, links=links,
                 flows=[dict(id=key, title=title, description=desc, steps=list(map(step, keys)))
                        for key, title, desc, keys in FLOW_ROWS],
                 tour=[dict(step(key), title=nodes[key]["label"]) for key in ("window", "owner", "monitor", "service-host")],
                 map=dict(boards=board_refs, diagrams=compile_diagrams(projection, links, board_refs), views=views,
                          tourAction={"title": "Then follow a snapshot", "flow": "sampling"}, violations=[],
                          legend={"rpc": "Process messages", "data": "Verified or sampled data", "call": "Work dispatch",
                                  "config": "Conditions and grants", "import": "Code dependencies"}))
    return graph


def publication():
    payload = json.dumps(make_publication(), ensure_ascii=True, separators=(",", ":"), sort_keys=True) + "\n"
    if PRIVATE.search(payload) or len(payload) > MAX_BYTES:
        raise ValueError("Architecture data contains a private address or exceeds the publication limit")
    return payload.encode("ascii")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group(required=True)
    modes.add_argument("--data-only", type=Path, metavar="DIRECTORY", help="write only map.json to this directory")
    modes.add_argument("--check-data", type=Path, metavar="MAP_JSON", help="require byte-for-byte data from the current source")
    args = parser.parse_args()
    try:
        data = publication()
        if args.check_data is not None:
            path = args.check_data
            if path.is_symlink() or path.stat().st_size != len(data) or path.read_bytes() != data:
                raise ValueError("Architecture publication differs from the current checked-out source")
        else:
            folder = args.data_only
            path = folder / "map.json"
            if folder.is_symlink() or path.is_symlink():
                raise ValueError("Refusing a symlinked architecture output")
            folder.mkdir(parents=True, exist_ok=True)
            if set(folder.iterdir()) - {path}:
                raise ValueError("Architecture output directory may contain only map.json")
            path.write_bytes(data)
        print(f"Architecture publication: {len(data)} bytes; source anchors and privacy checked")
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as exc:
        print(f"Architecture map: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
