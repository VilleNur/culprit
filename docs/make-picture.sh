#!/usr/bin/env bash
# Makes docs/light.png and docs/dark.png: the real Culprit widget rendered with made-up data.
# Runs in an isolated temp copy with a fake `culprit` stub and its own XDG/D-Bus session,
# so ~/.local/state/culprit and the live widget are never touched. Needs plasmawindowed and Breeze.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")/.."

id=io.github.villenur.culprit
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cp -R "plasmoid/$id" "$work/pkg"
ui="$work/pkg/contents/ui"

# Create a self-contained stub binary that serves neutral made-up session JSON.
cat > "$work/culprit-stub.sh" <<'EOF'
#!/usr/bin/env bash
now=$(date -d '2026-04-12 14:42:00' +%s)
start=$((now - 2640))
p1_end=$((start + 1320))
p2_start=$((p1_end + 120))
sp1=$((now - 180))
sp2=$((now - 540))
sp3=$((now - 900))
cat <<JSON
{
  "running": true,
  "viewing_history": false,
  "pid": 12345,
  "has_battery": true,
  "selected_segment": null,
  "view_active_secs": 2520.0,
  "session": {
    "id": "20260412-140000",
    "label": "Browser v2.4 check",
    "keep": true,
    "state": "recording",
    "persistent": true,
    "inhibit_sleep": false,
    "start_ts": $start,
    "end_ts": $now,
    "until_ts": 0, "cpu_threads": 16,
    "active_secs": 2520.0,
    "segment_count": 2
  },
  "segments": [
    {"index": 0, "start_ts": $start, "end_ts": $p1_end, "active_secs": 1320.0, "cut_reason": "start", "spike_count": 1},
    {"index": 1, "start_ts": $p2_start, "end_ts": $now, "active_secs": 1200.0, "cut_reason": "sleep", "spike_count": 2}
  ],
  "battery": {
    "present": true,
    "start_pct": 88.0,
    "end_pct": 79.0,
    "drain_pct": 7.0,
    "sleep_drain_pct": 2.0,
    "on_battery_secs": 2520.0,
    "avg_watts": 9.4,
    "peak_watts": 22.1,
    "last_watts": 8.8,
    "discharging_now": true
  },
  "apps": [
    {
      "id": "app:browser", "name": "Web Browser", "icon": "internet-web-browser", "kind": "app",
      "samples": 1260, "focused_samples": 400, "present_secs": 2520.0,
      "cpu_secs": 142.0, "cpu_avg_pct": 3.4, "cpu_peak_pct": 28.5, "cpu_last_pct": 2.1,
      "ram_avg_bytes": 1932735283, "ram_last_bytes": 2040109465, "ram_peak_bytes": 2254857830, "ram_delta_bytes": 188743680,
      "gpu_secs": 115.0, "gpu_avg_pct": 4.6, "gpu_peak_pct": 42.0, "gpu_last_pct": 3.2,
      "gpu_engines": {"gfx_secs": 82.5, "video_secs": 32.5},
      "vram_last_bytes": 0, "vram_peak_bytes": 0, "gtt_last_bytes": 402653184, "gtt_peak_bytes": 469762048,
      "wakeups_total": 310000, "wakeups_per_sec": 523.0, "always_active": true, "cores_full": 1, "core_full_secs": 190, "core_full_longest_secs": 84, "io_read_bytes": 88080384, "io_write_bytes": 14680064,
      "fd_first": 210, "fd_last": 238, "fd_peak": 254, "proc_last": 9, "proc_peak": 11,
      "child_names": ["browser", "Web Content", "RDD Process", "Socket Process"],
      "top_threads": [{"name": "Compositor", "cpu_pct": 1.8, "cpu_secs": 42.0}, {"name": "MediaDecoder", "cpu_pct": 0.9, "cpu_secs": 21.0}],
      "spike_count": 2, "battery_impact_pct": 44.0
    },
    {
      "id": "opendeck:weather", "name": "Weather", "icon": "weather-clear", "kind": "opendeck_plugin",
      "samples": 1260, "focused_samples": 0, "present_secs": 2520.0,
      "cpu_secs": 24.0, "cpu_avg_pct": 0.6, "cpu_peak_pct": 14.2, "cpu_last_pct": 0.2,
      "ram_avg_bytes": 44040192, "ram_last_bytes": 46137344, "ram_peak_bytes": 52428800, "ram_delta_bytes": 0,
      "gpu_secs": 0.0, "gpu_avg_pct": 0.0, "gpu_peak_pct": 0.0, "gpu_last_pct": 0.0,
      "gpu_engines": {"gfx_secs": 0.0, "video_secs": 0.0},
      "vram_last_bytes": 0, "vram_peak_bytes": 0, "gtt_last_bytes": 0, "gtt_peak_bytes": 0,
      "wakeups_total": 45000, "wakeups_per_sec": 17.8, "io_read_bytes": 2097152, "io_write_bytes": 524288,
      "fd_first": null, "fd_last": null, "fd_peak": null, "proc_last": 1, "proc_peak": 2,
      "child_names": ["weather-plugin", "curl"], "top_threads": [],
      "spike_count": 1, "battery_impact_pct": 11.0
    },
    {
      "id": "app:notesapp", "name": "Notes App", "icon": "accessories-text-editor", "kind": "app",
      "samples": 1260, "focused_samples": 0, "present_secs": 2520.0,
      "cpu_secs": 18.0, "cpu_avg_pct": 0.4, "cpu_peak_pct": 6.1, "cpu_last_pct": 0.3,
      "ram_avg_bytes": 268435456, "ram_last_bytes": 272629760, "ram_peak_bytes": 293601280, "ram_delta_bytes": 0,
      "gpu_secs": 5.0, "gpu_avg_pct": 0.2, "gpu_peak_pct": 3.0, "gpu_last_pct": 0.1,
      "gpu_engines": {"gfx_secs": 5.0, "video_secs": 0.0},
      "vram_last_bytes": 0, "vram_peak_bytes": 0, "gtt_last_bytes": 67108864, "gtt_peak_bytes": 67108864,
      "wakeups_total": 18000, "wakeups_per_sec": 7.1, "io_read_bytes": 4194304, "io_write_bytes": 1048576,
      "fd_first": null, "fd_last": null, "fd_peak": null, "proc_last": 2, "proc_peak": 2,
      "child_names": ["notesapp"], "top_threads": [],
      "spike_count": 0, "battery_impact_pct": 8.0
    },
    {
      "id": "opendeck:mixer", "name": "Audio Mixer", "icon": "audio-volume-high", "kind": "opendeck_plugin",
      "samples": 1260, "focused_samples": 0, "present_secs": 2520.0,
      "cpu_secs": 7.0, "cpu_avg_pct": 0.2, "cpu_peak_pct": 1.8, "cpu_last_pct": 0.1,
      "ram_avg_bytes": 25165824, "ram_last_bytes": 25165824, "ram_peak_bytes": 27262976, "ram_delta_bytes": 0,
      "gpu_secs": 0.0, "gpu_avg_pct": 0.0, "gpu_peak_pct": 0.0, "gpu_last_pct": 0.0,
      "gpu_engines": {"gfx_secs": 0.0, "video_secs": 0.0},
      "vram_last_bytes": 0, "vram_peak_bytes": 0, "gtt_last_bytes": 0, "gtt_peak_bytes": 0,
      "wakeups_total": 15000, "wakeups_per_sec": 6.0, "io_read_bytes": 0, "io_write_bytes": 0,
      "fd_first": null, "fd_last": null, "fd_peak": null, "proc_last": 1, "proc_peak": 1,
      "child_names": ["audio-mixer"], "top_threads": [],
      "spike_count": 0, "battery_impact_pct": 3.0
    },
    {
      "id": "sys:indexer", "name": "File Indexer", "icon": "preferences-system-symbolic", "kind": "system",
      "samples": 1260, "focused_samples": 0, "present_secs": 2520.0,
      "cpu_secs": 34.0, "cpu_avg_pct": 0.8, "cpu_peak_pct": 9.2, "cpu_last_pct": 0.2,
      "ram_avg_bytes": 134217728, "ram_last_bytes": 134217728, "ram_peak_bytes": 150994944, "ram_delta_bytes": 0,
      "gpu_secs": 0.0, "gpu_avg_pct": 0.0, "gpu_peak_pct": 0.0, "gpu_last_pct": 0.0,
      "gpu_engines": {"gfx_secs": 0.0, "video_secs": 0.0},
      "vram_last_bytes": 0, "vram_peak_bytes": 0, "gtt_last_bytes": 0, "gtt_peak_bytes": 0,
      "wakeups_total": 24000, "wakeups_per_sec": 9.5, "io_read_bytes": 52428800, "io_write_bytes": 2097152,
      "fd_first": null, "fd_last": null, "fd_peak": null, "proc_last": 1, "proc_peak": 1,
      "child_names": ["file-indexer"], "top_threads": [],
      "spike_count": 0, "battery_impact_pct": 9.0
    },
    {
      "id": "sys:pipewire", "name": "PipeWire", "icon": "preferences-system-symbolic", "kind": "system",
      "samples": 1260, "focused_samples": 0, "present_secs": 2520.0,
      "cpu_secs": 11.0, "cpu_avg_pct": 0.3, "cpu_peak_pct": 2.4, "cpu_last_pct": 0.2,
      "ram_avg_bytes": 33554432, "ram_last_bytes": 33554432, "ram_peak_bytes": 37748736, "ram_delta_bytes": 0,
      "gpu_secs": 0.0, "gpu_avg_pct": 0.0, "gpu_peak_pct": 0.0, "gpu_last_pct": 0.0,
      "gpu_engines": {"gfx_secs": 0.0, "video_secs": 0.0},
      "vram_last_bytes": 0, "vram_peak_bytes": 0, "gtt_last_bytes": 0, "gtt_peak_bytes": 0,
      "wakeups_total": 50000, "wakeups_per_sec": 19.8, "io_read_bytes": 0, "io_write_bytes": 0,
      "fd_first": null, "fd_last": null, "fd_peak": null, "proc_last": 2, "proc_peak": 2,
      "child_names": ["pipewire", "wireplumber"], "top_threads": [],
      "spike_count": 0, "battery_impact_pct": 4.0
    }
  ],
  "spikes": [
    {"ts": $sp1, "segment_idx": 1, "app_id": "app:browser", "app_name": "Web Browser", "app_kind": "app", "metric": "gpu", "kind": "heavy", "peak_value": 42.0, "baseline_value": 3.5, "duration_secs": 11.0},
    {"ts": $sp2, "segment_idx": 1, "app_id": "opendeck:weather", "app_name": "Weather", "app_kind": "opendeck_plugin", "metric": "cpu", "kind": "anomaly", "peak_value": 14.2, "baseline_value": 0.3, "duration_secs": 6.0},
    {"ts": $sp3, "segment_idx": 0, "app_id": "app:browser", "app_name": "Web Browser", "app_kind": "app", "metric": "cpu", "kind": "heavy", "peak_value": 28.5, "baseline_value": 2.9, "duration_secs": 8.0}
  ],
  "rules": {
    "pinned": ["app:browser"],
    "focused": ["app:browser"],
    "ignored": [],
    "seen_names": {},
    "normal_ms": 2000, "focus_ms": 500, "focus_only": false,
    "persistent": true, "inhibit_sleep": false, "retention_days": 30, "quiet_days": 2,
    "track_trends": true, "cpu_spike_pct": 30.0, "gpu_spike_pct": 40.0,
    "spike_min_secs": 2.0, "anomaly_cpu_pct": 4.5, "anomaly_gpu_pct": 12.0,
    "notify_spikes": false
  },
  "history_count": 4,
  "storage_bytes": 184320
}
JSON
EOF
chmod +x "$work/culprit-stub.sh"

# Point the temporary copy's Backend.qml strictly at the stub script.
sed -i "s|readonly property string bin: \"culprit\"|readonly property string bin: \"$work/culprit-stub.sh\"|" "$ui/Backend.qml"

# Wrap compact + full representations in a single clean capture window.
sed -i '0,/^import QtQuick.Layouts$/s//&\nimport QtQuick.Window/; $ d' "$ui/main.qml"
cat >> "$ui/main.qml" <<'E'
    property QtObject shotWindow: Window {
        visible: true; width: shot.width; height: shot.height; color: "transparent"
        Item {
            id: shot
            width: 460; height: col.height + 40
            Column {
                id: col; x: 20; y: 20; spacing: 14
                Rectangle {
                    width: 420; height: 44; radius: 10
                    color: K.Theme.backgroundColor
                    border.color: Qt.alpha(K.Theme.textColor, 0.2)
                    Loader {
                        id: strip; height: 44
                        width: item ? item.Layout.minimumWidth : 36
                        anchors.centerIn: parent
                        sourceComponent: root.compactRepresentation
                    }
                }
                Rectangle {
                    width: 420; height: 742; radius: 10
                    color: K.Theme.backgroundColor
                    border.color: Qt.alpha(K.Theme.textColor, 0.2)
                    Loader {
                        id: full
                        anchors { fill: parent; margins: 8 }
                        sourceComponent: root.fullRepresentation
                    }
                }
            }
        }
        Timer { interval: 2000; running: true; onTriggered: { root.expandedAppId = "app:browser"; later.start() } }
        Timer {
            id: later; interval: 800
            onTriggered: shot.grabToImage(
                r => { console.warn("SHOT", r.saveToFile(OUT)); Qt.quit() },
                Qt.size(shot.width * 2, shot.height * 2)
            )
        }
    }
}
E

shoot() { # name, color-scheme, Plasma theme, icon theme
    local d="$work/$1"
    mkdir -p "$d"/{config,data/plasma/plasmoids,state,cache}
    cp -R "$work/pkg" "$d/data/plasma/plasmoids/$id"
    sed -i "s#OUT)#\"$work/$1.png\")#" "$d/data/plasma/plasmoids/$id/contents/ui/main.qml"
    { cat "/usr/share/color-schemes/$2.colors"; printf '[Icons]\nTheme=%s\n' "$4"; } > "$d/config/kdeglobals"
    printf '[Theme]\nname=%s\n' "$3" > "$d/config/plasmarc"
    env -u WAYLAND_DISPLAY -u DISPLAY \
        XDG_CONFIG_HOME="$d/config" XDG_DATA_HOME="$d/data" XDG_STATE_HOME="$d/state" XDG_CACHE_HOME="$d/cache" \
        QT_QPA_PLATFORM=offscreen QT_QPA_PLATFORMTHEME=kde QT_QUICK_BACKEND=software QT_FORCE_STDERR_LOGGING=1 \
        timeout 25 dbus-run-session -- plasmawindowed "$id" > "$d/log" 2>&1 &
    local pid=$!
    for _ in {1..100}; do
        grep -q 'SHOT true' "$d/log" 2>/dev/null && break
        sleep 0.2
    done
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    [[ -s "$work/$1.png" ]] || { echo "No picture ($1):"; tail -n 30 "$d/log"; return 1; }
}

mkdir -p docs
shoot light BreezeLight breeze-light breeze & a=$!
shoot dark BreezeDark breeze-dark breeze-dark & b=$!
wait "$a"
wait "$b"
mv "$work/light.png" "$work/dark.png" docs/
echo "docs/light.png docs/dark.png"
