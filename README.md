# Heresia extensions

This branch contains reviewed extension sources, not the desktop application or a list of trusted binaries. See the [submission and review process](docs/extension-store.md).

Start a branch named `submission/<id>-YYYYMMDD` from `extensions`, change only `extension/<id>/`, and open a pull request targeting `extensions`. Include the manifest, standalone Cargo project, lockfile, README, LICENSE and NOTICE. Use the same ID in the directory and manifest. For local checks, put that directory under `extension/` in a separate checkout of `main` and run `python3 scripts/package-plugin.py extension/<id> --check` there. The SDK and build tools come from the application checkout.

A successful check is not approval. Installation, permissions and publishing a signed package are separate decisions.
