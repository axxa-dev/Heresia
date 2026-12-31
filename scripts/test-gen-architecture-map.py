#!/usr/bin/env python3
"""Behavioral tests for the source-derived architecture publication."""

import json
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import tomllib
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
GENERATOR = ROOT / "scripts/gen-architecture-map.py"
publication = runpy.run_path(str(GENERATOR))["publication"]


class ArchitectureMap(unittest.TestCase):
    def test_workspace_contract_and_runtime_are_separate(self):
        graph = json.loads(publication())
        workspace = tomllib.loads((ROOT / "Cargo.toml").read_text())
        code = graph["map"]["boards"]["n:code"]["cards"]
        self.assertEqual(set(code), {f"n:crate-{Path(p).name}" for p in workspace["workspace"]["members"]})
        imports = {(link["a"], link["b"]) for link in graph["links"] if link["k"] == "import"}
        self.assertIn(("n:crate-heresia-ui", "n:crate-heresia-app"), imports)
        self.assertIn(("n:crate-heresia-plugins", "n:crate-heresia-api"), imports)
        self.assertFalse(any(a == "n:crate-heresia-api" for a, _ in imports))
        self.assertFalse(any(a == "n:crate-heresia-core" and "plugin" in b for a, b in imports))
        root_links = {(a, b) for a, b, _ in graph["map"]["diagrams"]["root"]["edges"]}
        self.assertIn(("n:window", "n:fetcher"), root_links)
        flows = {f["id"]: [step["ref"] for step in f["steps"]] for f in graph["flows"]}
        self.assertEqual(flows["store-review"][:3], ["n:store", "n:installer", "n:grants"])
        self.assertEqual(flows["file-action"][:2], ["n:cli", "n:action"])
        self.assertIn(("n:window", "n:owner"), root_links)
        self.assertNotIn(("n:window", "n:worker"), root_links)

    def test_private_input_is_rejected_not_redacted(self):
        parts = publication.__globals__["PARTS"]
        first = (*parts[0][:-1], "Leaked URL: https://fixture.invalid")
        with patch.dict(publication.__globals__, PARTS=(first, *parts[1:])):
            with self.assertRaisesRegex(ValueError, "private address"):
                publication()

    def test_forged_provenance_and_non_map_output_are_refused(self):
        def run(*args):
            return subprocess.run([sys.executable, "-B", str(GENERATOR), *args], capture_output=True, text=True, timeout=15)

        with tempfile.TemporaryDirectory() as folder:
            output = Path(folder)
            path = output / "map.json"
            first = run("--data-only", folder)
            self.assertEqual(first.returncode, 0, first.stderr)
            verified = run("--check-data", str(path))
            self.assertEqual(verified.returncode, 0, verified.stderr)
            graph = json.loads(path.read_bytes())
            graph["source"]["commit"] = "0" * 40
            path.write_text(json.dumps(graph))
            self.assertNotEqual(run("--check-data", str(path)).returncode, 0)
            other = output / "private.txt"
            other.write_text("not part of the publication")
            self.assertNotEqual(run("--data-only", folder).returncode, 0)
            self.assertEqual(other.read_text(), "not part of the publication")


if __name__ == "__main__":
    unittest.main()
