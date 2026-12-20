# Security

## Development status

Heresia is an unpublished development prerelease. There is no supported-version matrix or guarantee of security backports. Report the exact affected revision, build profile and platform.

## Report a vulnerability privately

Use the repository's **Security → Report a vulnerability** flow (GitHub private vulnerability reporting) when available. If that option is unavailable, ask a maintainer for a private reporting channel without disclosing the issue or its details publicly. This policy does not imply that the GitHub setting is enabled.

Describe the affected platform and revision, prerequisites, observed and expected behavior, and impact. Provide synthetic fixtures only. Do not test against another person's machine or a live service without authorization.

## Trust boundaries

- **Plugin packages and grants:** Installation does not grant access or start a worker. Approval binds to the reviewed package bytes; the manifest requests capabilities but only the saved grants authorize host-mediated operations. Package identity, labels and a matching digest are not proof that code is safe.
- **Plugin workers:** WASM and native modules run in supervised child processes, not in the desktop. WASM uses a bounded host API and no inherited environment. Installed native code requires supported OS isolation; process separation alone is not a sandbox, and missing isolation must fail closed.
- **Local CLI:** On Linux the CLI speaks to the desktop owner over a same-user authenticated local channel. It is not a remote API or a boundary against compromise of that user account. CLI-admitted actions still need the same checks as the desktop path.
- **Secrets:** Plugin credentials belong in the OS credential store, not ordinary preferences or CLI arguments. Do not log their contents or embed them in packages or fixtures.
- **Process and service control:** Collection is read-only. Control actions must keep explicit intent, target identity and OS authorization intact; termination must not act on a reused PID. Monitoring never implies authority to modify a process or service, or to elevate privileges.

## Sensitive material

Do not include credentials, keys, private paths, real process or service lists, command lines, or unredacted logs or dumps in issues, discussions, PRs, or reports. Replace them with synthetic equivalents. Do not commit local application state or private diagnostics.

## Changes that need special scrutiny

Review package extraction, staging and symlink handling; approved-byte checks; application-owned worker resolution; WASM and native ABI limits; capability grants and revocation; local channel authorization; and process termination or service control together with their callers and failure-path tests. Never weaken a security check merely to make an installation or test pass.
