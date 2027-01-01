# Reporting a security problem

If the problem could put someone's computer or privacy at risk (such as command injection in QML-to-CLI calls or unsafe file permissions), report it privately:
[**Report a vulnerability**](https://github.com/VilleNur/culprit/security/advisories/new). Only you and the owner of this project can read it. Tell which version you use, what happens, and how to repeat it. For other bugs, open an [ordinary issue](CONTRIBUTING.md).

Leave out private usernames, hostnames, and personal paths even in a private report.

This is a one-person hobby project, so there is no promised time for an answer. Only the newest version gets fixes.

## What to know about Culprit

- **Network:** it has no network access and sends nothing anywhere.
- **Rights:** it runs as your own user and never asks for a password. `install.sh` doesn't need root either. Everything is read from standard user-readable `/proc` and `/sys` files, desktop `.desktop` entries, and your OpenDeck plugin `manifest.json` files.
- **Imported sessions** are treated as untrusted: size, format and ID are checked, control characters are removed, names are never shown as formatted text, and icons are used only by name, never from a path or a web address.
- **Sleep safety:** by default Culprit never blocks sleep or screen lock. A setting that is off by default runs `systemd-inhibit` (tied to the collector's lifetime via `PR_SET_PDEATHSIG`) only if you intentionally enable it.
- **What it saves,** and how to remove it, is under [Privacy](README.md#privacy) and [Uninstall](README.md#uninstall) in the README.
