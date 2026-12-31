# Hello guest

This standalone WASM plugin adds one native settings section. It needs only the Settings capability, and the `heresia-api` guest SDK handles the wire protocol.

From the Heresia repository root:

```sh
rustup target add wasm32-unknown-unknown
python3 scripts/package-plugin.py templates/hello-guest --check
```

Select the printed directory in **Settings → Extensions → Install local extension…**. Complete the install review, grant the Settings capability, and enable **Hello guest**. Its settings page will say “Hello from a WASM guest.”

To make your own plugin, copy this directory to `plugins/<id>/`. Keep `[workspace]`; update the Cargo package name, the manifest ID to match the directory name, and `[service] file` to match Cargo's `.wasm` filename. Regenerate the standalone `Cargo.lock` after changing Cargo dependencies or the package name. The path dependency assumes the project sits one level below `templates/` or `plugins/` in a Heresia checkout.
