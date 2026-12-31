#!/usr/bin/env bash
# Remove Culprit binary and KDE Plasma 6 widget for the current user.
set -euo pipefail

purge=0
for a in "$@"; do
	case "$a" in
		--purge) purge=1 ;;
		--help | -h)
			echo "Usage: ./uninstall.sh [--purge]"
			echo "  --purge  also delete ~/.local/state/culprit (rules, history, trends)"
			exit 0
			;;
		*) echo "uninstall.sh: unknown option '$a'" >&2; exit 2 ;;
	esac
done

bin_dir="${XDG_BIN_HOME:-$HOME/.local/bin}"
state_dir="${XDG_STATE_HOME:-$HOME/.local/state}/culprit"

if [[ -x "$bin_dir/culprit" ]]; then
	"$bin_dir/culprit" stop >/dev/null 2>&1 || true
elif command -v culprit >/dev/null 2>&1; then
	culprit stop >/dev/null 2>&1 || true
fi

if command -v kpackagetool6 >/dev/null 2>&1; then
	kpackagetool6 -t Plasma/Applet -r io.github.villenur.culprit >/dev/null 2>&1 || true
fi

rm -f "$bin_dir/culprit"

if ((purge)); then
	rm -rf "$state_dir"
	echo "Removed Culprit and purged $state_dir."
else
	echo "Removed Culprit. Saved history and rules remain in $state_dir (use --purge to remove)."
fi
