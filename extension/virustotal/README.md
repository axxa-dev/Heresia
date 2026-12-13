# VirusTotal for Heresia

VirusTotal adds a Reputation column, a process menu and an inspector tab. The extension can read previously cached results without an API key. Store a key in the native extension settings for online lookups; the operating system retains it and the WASM module receives only whether a value is present. Automatic lookup is off by default. Results show detections, not a guarantee that a file is safe.

Use **Look up on VirusTotal** to send a SHA-256 hash, or **Upload to VirusTotal for analysis** to submit the actual executable with separate confirmation. Do not upload private or confidential files. VirusTotal may share uploads with its security partners. If an upload's confirmation expires or the file transfer is rate-limited, approve a fresh upload after the wait instead of silently resending it.

## Build and review

From the application checkout with this standalone source in `plugins/virustotal` (or `extension/virustotal` on the submission branch):

```sh
python3 scripts/package-plugin.py plugins/virustotal --check
heresia plugin-install plugins/virustotal/target/package/virustotal
```

The second command previews the local package. Read the warning, LICENSE and NOTICE. Use **Settings → Extensions → Install local extension…** for installation. Review process data and executable access for hashing, private storage for the cache and shared budget, and each visual contribution you want. Review the HTTPS origins and allow network access only for online use. Enable the package, then enter your own key in Settings → Extensions, never through the CLI. Keys are not included.

The public API is limited to non-commercial use under [VirusTotal's terms](https://docs.virustotal.com/reference/public-vs-premium-api). The extension limits requests to one every 15 seconds and 500 per day. Other clients can consume the same account quota. This is not a malware verdict or an endorsement by VirusTotal.

On Linux, with the window running, `heresia run-file virustotal lookup PATH` selects a currently running executable. Inspect `heresia status` and answer the exact challenge. A lookup never authorizes an upload. `heresia cancel-action virustotal lookup` cancels a pending confirmation, not a request already sent. The guest tests use synthetic responses and never contact the provider.
