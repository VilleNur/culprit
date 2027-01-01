#!/usr/bin/env bash
# Build Culprit and install the CLI binary + KDE Plasma 6 widget for the current user.
set -euo pipefail

usage() {
	cat <<'X'
Usage: ./install.sh [options]
  (none)     build culprit and install binary (~/.local/bin) + Plasma 6 widget
  --dry-run  build and check everything without installing
  --help     show this message
X
}

dry=0
for a in "$@"; do
	case "$a" in
		--dry-run) dry=1 ;;
		--help | -h) usage; exit 0 ;;
		*) echo "install.sh: unknown option '$a'" >&2; usage >&2; exit 2 ;;
	esac
done

root="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
plasmoid_dir="$root/plasmoid/io.github.villenur.culprit"
plasmoid_id="io.github.villenur.culprit"
bin_dir="${XDG_BIN_HOME:-$HOME/.local/bin}"

for c in cargo kpackagetool6 install; do
	command -v "$c" >/dev/null || { echo "install.sh: missing required command '$c'" >&2; exit 1; }
done

echo "Building culprit (release)..."
(cd "$root/core" && cargo build --release --locked --target-dir target)

bin_src="$root/core/target/release/culprit"
[[ -x "$bin_src" ]] || { echo "install.sh: built binary not found at $bin_src" >&2; exit 1; }
[[ -f "$plasmoid_dir/metadata.json" ]] || { echo "install.sh: plasmoid metadata.json missing" >&2; exit 1; }

if ((dry)); then
	echo "Dry run OK:"
	echo "  binary:   $bin_src -> $bin_dir/culprit"
	echo "  plasmoid: $plasmoid_dir -> $plasmoid_id"
	exit 0
fi

install -Dm755 "$bin_src" "$bin_dir/culprit"

if kpackagetool6 -t Plasma/Applet --show "$plasmoid_id" >/dev/null 2>&1; then
	kpackagetool6 -t Plasma/Applet -u "$plasmoid_dir"
else
	kpackagetool6 -t Plasma/Applet -i "$plasmoid_dir"
fi

echo "Installed Culprit."
echo "Add it to a panel via: Right-click panel -> Add or Manage Widgets -> Culprit."
echo "If updating an existing widget, restart Plasma when ready:"
echo "  systemctl --user restart plasma-plasmashell"
