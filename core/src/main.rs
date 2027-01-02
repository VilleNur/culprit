//! Culprit CLI — powers both the KDE Plasma 6 widget and direct terminal usage.

mod collector;
mod desktop;
mod findings;
mod json;
#[cfg(test)]
mod measure_tests;
mod model;
mod opendeck;
mod sensors;
mod session;
mod storage;
mod transfer;

use std::env;
use std::path::Path;
use std::process::{Command, Stdio};

use json::{Value, obj};
use model::{AppMetrics, Rules, Session, compute_battery_shares, round1};
use opendeck::OpenDeckCatalog;
use sensors::{SensorReader, SysRoot};
use session::{
    compare_sessions_multi, different_computers, fmt_bytes, fmt_duration, format_report,
    told_shortages,
};
use storage::{Store, now_unix};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().is_none_or(|cmd| cmd != "collect") {
        end_quietly_on_closed_pipe();
    }
    if let Err(e) = dispatch(&args) {
        eprintln!("culprit: {e}");
        std::process::exit(1);
    }
}

/// `culprit history list | head` closes the pipe early. Rust would make that an error message, other
/// programs just end. Not for the recorder, which has to go on whatever happens to its output.
fn end_quietly_on_closed_pipe() {
    unsafe extern "C" {
        fn signal(sig: i32, handler: usize) -> usize;
    }
    const SIGPIPE: i32 = 13;
    const SIG_DFL: usize = 0;
    // SAFETY: sets the default action, before any other thread exists.
    unsafe {
        signal(SIGPIPE, SIG_DFL);
    }
}

fn dispatch(args: &[String]) -> Result<(), String> {
    let store = Store::open_default()?;
    let cmd = args.first().map(String::as_str).unwrap_or("status");
    let rest = if args.is_empty() { &[] } else { &args[1..] };

    match cmd {
        "help" | "-h" | "--help" => {
            print_help();
            Ok(())
        }
        "version" | "-V" | "--version" => {
            println!("culprit {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "status" => cmd_status(&store, rest),
        "start" => cmd_start(&store, rest),
        "extend" => cmd_extend(&store, rest),
        "stop" => cmd_stop(&store),
        "reset" => cmd_reset(&store),
        "clear-spikes" | "restore-spikes" => cmd_clear_spikes(&store, cmd == "restore-spikes"),
        "collect" => cmd_collect(&store, rest),
        "rules" => cmd_rules(&store, rest),
        "history" => cmd_history(&store, rest),
        "compare" => cmd_compare(&store, rest),
        "trends" => cmd_trends(&store, rest),
        "report" => cmd_report(&store, rest),
        "plugins" => cmd_plugins(rest),
        _ => Err(format!("unknown command '{cmd}' (try `culprit --help`)")),
    }
}

fn print_help() {
    println!(
        "Culprit — find out which app uses the computer's resources, and what caused a spike

USAGE:
  culprit status [--session <ID>] [--segment <PARTS>] [--ui-open] [--json]
  culprit start [--for <MIN>] [--until <TS>] [--persistent|--widget-only] [--inhibit-sleep] [--label <TEXT>]
  culprit extend <MIN>
  culprit stop | reset | clear-spikes | restore-spikes
  culprit rules get | pin <ID> | unpin <ID> | focus <ID> | unfocus <ID> | ignore <ID> | unignore <ID> | forget <ID> | prune
  culprit rules session-focus <ID> | session-unfocus <ID> | session-ignore <ID> | session-unignore <ID> [--session <ID>]
  culprit rules set <KEY> <VALUE>
  culprit history list | show <ID> | keep <ID> | unkeep <ID> | label <ID> <TEXT> | delete <ID> | prune [--json]
  culprit history export <ID> <FILE> | import <FILE>
  culprit compare <BASE_ID> <ID1> [ID2 ...] [--json]
  culprit trends [--app <ID>] [--json]
  culprit report [--session <ID>] [--segment <PARTS>]
  culprit plugins [--json]

A session rule lasts for the current session, the others until you change them.
PARTS are counted from 0: one (2), several (0,2) or a range (0-3).
KEYs are listed in README.md."
    );
}

fn cmd_status(store: &Store, args: &[String]) -> Result<(), String> {
    let want_json = args.iter().any(|a| a == "--json");
    let ui_open = args.iter().any(|a| a == "--ui-open");
    let seg_indices = arg_value(args, "--segment").and_then(parse_segment_spec);
    let session_override = arg_value(args, "--session");

    let rules = store.load_rules();
    let running_pid = store.read_collector_pid();
    if ui_open && running_pid.is_some() && session_override.is_none() {
        store.touch_ui_active();
    }

    if running_pid.is_none() {
        collector::finish_cut_off(store);
    }
    let active = store.load_active();

    let viewed = if let Some(sid) = session_override {
        store.load_session(sid)
    } else {
        active.clone()
    };

    let has_battery = viewed.as_ref().is_some_and(|s| s.has_battery)
        || active.as_ref().is_some_and(|s| s.has_battery)
        || SensorReader::new(
            SysRoot::default(),
            OpenDeckCatalog::default(),
            desktop::DesktopCatalog::default(),
        )
        .has_battery();

    if want_json {
        let out = build_status_json(
            viewed.as_ref(),
            &rules,
            running_pid,
            has_battery,
            seg_indices.as_deref(),
            session_override.map(|_| active.as_ref()),
            store,
        );
        println!("{}", out.to_json_string());
        return Ok(());
    }

    match viewed {
        None => println!("Idle — no active session. Start with `culprit start`."),
        Some(sess) => {
            println!("{}", format_report(&sess, &rules, seg_indices.as_deref()));
        }
    }
    Ok(())
}

fn session_json(s: &Session) -> Value {
    obj([
        ("id", Value::Str(s.id.clone())),
        ("label", Value::Str(s.label.clone())),
        ("keep", Value::Bool(s.keep)),
        ("state", Value::Str(s.state.clone())),
        ("persistent", Value::Bool(s.persistent)),
        ("inhibit_sleep", Value::Bool(s.inhibit_sleep)),
        ("start_ts", Value::Num(s.start_ts as f64)),
        ("end_ts", Value::Num(s.end_ts as f64)),
        ("until_ts", Value::Num(s.until_ts as f64)),
        ("cpu_threads", Value::Num(f64::from(s.cpu_threads))),
        (
            "session_focused",
            Value::Arr(s.session_focused.iter().cloned().map(Value::Str).collect()),
        ),
        (
            "session_ignored",
            Value::Arr(s.session_ignored.iter().cloned().map(Value::Str).collect()),
        ),
        ("active_secs", Value::Num(round1(s.active_secs()))),
        ("segment_count", Value::Num(s.segments.len() as f64)),
    ])
}

/// The running or latest session while a saved one is shown. The panel icon must not follow the saved one.
fn live_json(s: &Session, rules: &Rules) -> Value {
    let rules = rules.with_session(s);
    let spikes = s.all_spikes();
    let shown = spikes.iter().rev().filter(|sp| !spike_ignored(sp, &rules));
    obj([
        ("session", session_json(s)),
        ("spikes", Value::Arr(shown.map(|sp| sp.to_json()).collect())),
    ])
}

fn spike_ignored(sp: &model::SpikeEvent, rules: &Rules) -> bool {
    rules.ignored.contains(&sp.app_id)
        || (sp.app_kind == model::AppKind::System && rules.ignored.contains("group:system"))
}

fn build_status_json(
    session: Option<&Session>,
    rules: &Rules,
    running_pid: Option<u32>,
    has_battery: bool,
    seg_indices: Option<&[usize]>,
    // While a saved session is shown: the running or latest one, if any.
    behind: Option<Option<&Session>>,
    store: &Store,
) -> Value {
    let mut sess_val = Value::Null;
    let mut apps_val = Value::Arr(vec![]);
    let mut spikes_val = Value::Arr(vec![]);
    let mut battery_val = Value::Null;
    let mut segments_summary = Value::Arr(vec![]);
    let mut selected_segment = Value::Null;
    let mut selected_segments_val = Value::Arr(vec![]);
    let mut view_active_secs = 0.0;
    let mut shortages_val = Value::Arr(vec![]);

    if let Some(s) = session {
        let eff_rules = rules.with_session(s);
        let is_spike_visible = |sp: &model::SpikeEvent| !spike_ignored(sp, &eff_rules);
        let segs_meta: Vec<Value> = s
            .segments
            .iter()
            .map(|seg| {
                let vis_spikes = seg.spikes.iter().filter(|sp| is_spike_visible(sp)).count();
                obj([
                    ("index", Value::Num(seg.index as f64)),
                    ("start_ts", Value::Num(seg.start_ts as f64)),
                    ("end_ts", Value::Num(seg.end_ts as f64)),
                    ("active_secs", Value::Num(round1(seg.active_secs))),
                    ("cut_reason", Value::Str(seg.cut_reason.clone())),
                    ("spike_count", Value::Num(vis_spikes as f64)),
                ])
            })
            .collect();
        segments_summary = Value::Arr(segs_meta);

        let valid_indices: Vec<usize> = seg_indices
            .unwrap_or(&[])
            .iter()
            .copied()
            .filter(|&i| i < s.segments.len())
            .collect();

        let (active_secs, apps_map, spikes_list, bat) =
            if !valid_indices.is_empty() && valid_indices.len() < s.segments.len() {
                if valid_indices.len() == 1 {
                    selected_segment = Value::Num(valid_indices[0] as f64);
                }
                selected_segments_val = Value::Arr(
                    valid_indices
                        .iter()
                        .map(|&i| Value::Num(i as f64))
                        .collect(),
                );
                s.merged_subset(&valid_indices)
            } else {
                (
                    s.active_secs(),
                    s.merged_apps(),
                    s.all_spikes(),
                    s.merged_battery(),
                )
            };
        view_active_secs = active_secs;

        let shares = compute_battery_shares(&apps_map, &bat);
        let mut apps: Vec<&AppMetrics> = apps_map.values().collect();
        apps.sort_by(|a, b| b.cpu_secs.total_cmp(&a.cpu_secs));
        apps_val = Value::Arr(
            apps.into_iter()
                .map(|a| a.to_json(active_secs, shares.get(&a.id).copied()))
                .collect(),
        );
        spikes_val = Value::Arr(
            spikes_list
                .iter()
                .rev()
                .filter(|sp| is_spike_visible(sp))
                .map(|sp| sp.to_json())
                .collect(),
        );
        battery_val = bat.to_json();
        let going_on = s.merged_shortages(&valid_indices);
        shortages_val = Value::Arr(
            told_shortages(s, &valid_indices, &apps_map, &eff_rules)
                .into_iter()
                .map(|(resource, secs, user)| {
                    let now = s.state == "recording" && going_on[&resource].now;
                    obj([
                        ("kind", Value::Str(resource.as_str().into())),
                        ("secs", Value::Num(round1(secs))),
                        ("now", Value::Bool(now)),
                        ("app_name", user.map_or(Value::Null, Value::Str)),
                    ])
                })
                .collect(),
        );

        sess_val = session_json(s);
    }

    obj([
        ("running", Value::Bool(running_pid.is_some())),
        ("viewing_history", Value::Bool(behind.is_some())),
        (
            "live",
            behind
                .flatten()
                .map_or(Value::Null, |s| live_json(s, rules)),
        ),
        (
            "pid",
            running_pid.map_or(Value::Null, |p| Value::Num(p as f64)),
        ),
        ("has_battery", Value::Bool(has_battery)),
        ("selected_segment", selected_segment),
        ("selected_segments", selected_segments_val),
        ("view_active_secs", Value::Num(round1(view_active_secs))),
        ("session", sess_val),
        ("segments", segments_summary),
        ("battery", battery_val),
        ("apps", apps_val),
        ("spikes", spikes_val),
        ("shortages", shortages_val),
        ("rules", rules.to_json()),
        ("history_count", Value::Num(store.count_history() as f64)),
        ("storage_bytes", Value::Num(store.storage_bytes() as f64)),
    ])
}

#[derive(Debug, PartialEq, Eq)]
enum SystemdSpawn {
    Started,
    AlreadyRunning,
    Unavailable,
}

fn build_systemd_run_args(
    exe: &Path,
    cargs: &[String],
    forwarded_env: &[(&str, String)],
) -> Vec<String> {
    let mut args = vec![
        "--user".to_string(),
        "--collect".to_string(),
        "--unit=culprit-collector".to_string(),
        "--description=Culprit resource monitor".to_string(),
        "--property=Slice=background.slice".to_string(),
    ];
    for (k, v) in forwarded_env {
        args.push(format!("--setenv={k}={v}"));
    }
    args.push("--".to_string());
    args.push(exe.to_string_lossy().into_owned());
    args.extend(cargs.iter().cloned());
    args
}

fn is_unit_exists_error(stderr: &str) -> bool {
    let low = stderr.to_lowercase();
    low.contains("already exists") || low.contains("unitexists")
}

fn spawn_via_systemd(exe: &Path, cargs: &[String]) -> SystemdSpawn {
    let mut env_pairs = Vec::new();
    for key in [
        "CULPRIT_STATE_DIR",
        "XDG_STATE_HOME",
        "XDG_CONFIG_HOME",
        "CULPRIT_OPENDECK_DIR",
    ] {
        if let Ok(val) = env::var(key)
            && !val.is_empty()
        {
            env_pairs.push((key, val));
        }
    }
    let args = build_systemd_run_args(exe, cargs, &env_pairs);
    let Ok(out) = Command::new("systemd-run")
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
    else {
        return SystemdSpawn::Unavailable;
    };
    if out.status.success() {
        SystemdSpawn::Started
    } else if is_unit_exists_error(&String::from_utf8_lossy(&out.stderr)) {
        SystemdSpawn::AlreadyRunning
    } else {
        SystemdSpawn::Unavailable
    }
}

fn cmd_start(store: &Store, args: &[String]) -> Result<(), String> {
    let rules = store.load_rules();
    let now = now_unix();

    let mins = arg_value(args, "--for").and_then(|s| s.parse::<u64>().ok());
    let until_arg = arg_value(args, "--until").and_then(|s| s.parse::<u64>().ok());
    let until_ts = until_arg.unwrap_or_else(|| mins.map_or(0, |m| now + m * 60));

    let persistent = if args.iter().any(|a| a == "--widget-only") {
        false
    } else if args.iter().any(|a| a == "--persistent") {
        true
    } else {
        rules.persistent
    };
    let inhibit_sleep = if args.iter().any(|a| a == "--inhibit-sleep") {
        true
    } else {
        rules.inhibit_sleep
    };
    let label = arg_value(args, "--label").unwrap_or_default().to_string();

    // If already running, update timer (including clearing timer back to open-ended On).
    if store.read_collector_pid().is_some() {
        if let Some(m) = mins {
            store.send_control("extend", Some(&m.to_string()))?;
        } else {
            store.send_control("set_until", Some(&until_ts.to_string()))?;
        }
        return Ok(());
    }

    let exe = env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let mut cargs = vec!["collect".to_string()];
    if until_ts > 0 {
        cargs.push("--until".to_string());
        cargs.push(until_ts.to_string());
    }
    cargs.push(if persistent {
        "--persistent".to_string()
    } else {
        "--widget-only".to_string()
    });
    if inhibit_sleep {
        cargs.push("--inhibit-sleep".to_string());
    }
    if !label.is_empty() {
        cargs.push("--label".to_string());
        cargs.push(label);
    }

    if persistent {
        match spawn_via_systemd(&exe, &cargs) {
            SystemdSpawn::Started | SystemdSpawn::AlreadyRunning => return Ok(()),
            SystemdSpawn::Unavailable => {}
        }
    }

    // Fallback (or widget-only mode): launch cleanly detached.
    let mut cmd = Command::new(&exe);
    cmd.args(&cargs)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.spawn().map_err(|e| format!("spawn collector: {e}"))?;
    Ok(())
}

fn cmd_extend(store: &Store, args: &[String]) -> Result<(), String> {
    let mins: u64 = args
        .first()
        .ok_or("usage: culprit extend <MINUTES>")?
        .parse()
        .map_err(|_| "minutes must be a positive integer")?;
    if store.read_collector_pid().is_some() {
        store.send_control("extend", Some(&mins.to_string()))
    } else {
        cmd_start(store, &["--for".into(), mins.to_string()])
    }
}

fn cmd_stop(store: &Store) -> Result<(), String> {
    if let Some(pid) = store.read_collector_pid() {
        let _ = store.send_control("stop", None);
        // Wait briefly for graceful queue stop; if an older/busy collector didn't exit, send SIGTERM.
        for _ in 0..8 {
            if store.read_collector_pid().is_none() {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
        unsafe extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        const SIGTERM: i32 = 15;
        unsafe {
            kill(pid as i32, SIGTERM);
        }
    } else {
        collector::finish_cut_off(store);
    }
    Ok(())
}

fn cmd_reset(store: &Store) -> Result<(), String> {
    if store.read_collector_pid().is_some() {
        let _ = store.send_control("stop", None);
        // Wait briefly for collector to flush & exit.
        for _ in 0..15 {
            if store.read_collector_pid().is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    store.clear_active();
    Ok(())
}

fn cmd_clear_spikes(store: &Store, undo: bool) -> Result<(), String> {
    if store.read_collector_pid().is_some() {
        store.send_control(
            if undo {
                "restore_spikes"
            } else {
                "clear_spikes"
            },
            None,
        )?;
    } else if let Some(mut sess) = store.load_active() {
        if undo {
            sess.restore_spikes();
        } else {
            sess.clear_spikes();
        }
        store.save_active(&sess)?;
    }
    Ok(())
}

fn cmd_collect(store: &Store, args: &[String]) -> Result<(), String> {
    let until_ts = arg_value(args, "--until")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let persistent = !args.iter().any(|a| a == "--widget-only");
    let inhibit_sleep = args.iter().any(|a| a == "--inhibit-sleep");
    let label = arg_value(args, "--label").unwrap_or_default().to_string();
    collector::run_collector(store, until_ts, persistent, inhibit_sleep, label)
}

fn cmd_rules(store: &Store, args: &[String]) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("get");
    let want_json = args.iter().any(|a| a == "--json");
    if sub == "get" {
        let rules = store.load_rules();
        println!("{}", rules.to_json().to_json_pretty());
        return Ok(());
    }
    if sub == "prune" {
        let rules = store.load_rules();
        let removed = store.prune_seen(&rules, now_unix());
        // A running collector has its own list and would write the removed apps back.
        if store.read_collector_pid().is_some() {
            store.send_control("prune_seen", None)?;
        }
        if want_json {
            println!(
                "{}",
                obj([("removed", Value::Num(removed as f64))]).to_json_string()
            );
        } else {
            println!("Removed {removed} inactive app(s).");
        }
        return Ok(());
    }

    if sub.starts_with("session-") {
        let id = args
            .get(1)
            .ok_or_else(|| format!("usage: culprit rules {sub} <ID> [--session <ID>]"))?;
        return cmd_session_rule(store, sub, id, arg_value(args, "--session"));
    }

    let forget_id = if sub == "forget" {
        Some(
            args.get(1)
                .ok_or("usage: culprit rules forget <ID>")?
                .clone(),
        )
    } else {
        None
    };

    store.update_rules(|rules| {
        match sub {
            "pin" => {
                let id = args.get(1).ok_or("usage: culprit rules pin <ID>")?;
                rules.ignored.remove(id);
                rules.pinned.insert(id.clone());
            }
            "unpin" => {
                let id = args.get(1).ok_or("usage: culprit rules unpin <ID>")?;
                rules.pinned.remove(id);
            }
            "focus" => {
                let id = args.get(1).ok_or("usage: culprit rules focus <ID>")?;
                rules.ignored.remove(id);
                rules.focused.insert(id.clone());
                rules.pinned.insert(id.clone());
            }
            "unfocus" => {
                let id = args.get(1).ok_or("usage: culprit rules unfocus <ID>")?;
                rules.focused.remove(id);
            }
            "ignore" => {
                let id = args.get(1).ok_or("usage: culprit rules ignore <ID>")?;
                rules.pinned.remove(id);
                rules.focused.remove(id);
                rules.ignored.insert(id.clone());
            }
            "unignore" => {
                let id = args.get(1).ok_or("usage: culprit rules unignore <ID>")?;
                rules.ignored.remove(id);
            }
            "forget" => {
                let id = args.get(1).ok_or("usage: culprit rules forget <ID>")?;
                rules.pinned.remove(id);
                rules.focused.remove(id);
                rules.ignored.remove(id);
                rules.seen_names.remove(id);
                rules.seen_apps.remove(id);
            }
            "set" => {
                let key = args
                    .get(1)
                    .ok_or("usage: culprit rules set <KEY> <VALUE>")?;
                let val = args
                    .get(2)
                    .ok_or("usage: culprit rules set <KEY> <VALUE>")?;
                apply_rule_setting(rules, key, val)?;
            }
            _ => return Err(format!("unknown rules subcommand '{sub}'")),
        }
        Ok(())
    })?;

    if let Some(id) = forget_id {
        store.forget_seen(&id);
        if store.read_collector_pid().is_some() {
            store.send_control("forget_seen", Some(&id))?;
        }
    }
    // A permanent change also replaces the choice made for the current session.
    if let Some(id) = args.get(1) {
        let undo: &[&str] = match sub {
            "unfocus" => &["session-unfocus"],
            "unignore" | "pin" => &["session-unignore"],
            "focus" | "ignore" | "forget" => &["session-unfocus", "session-unignore"],
            _ => &[],
        };
        for action in undo {
            cmd_session_rule(store, action, id, None)?;
        }
    }
    if store.read_collector_pid().is_some() {
        let _ = store.send_control("reload_rules", None);
    }
    Ok(())
}

/// Focus or Ignore for one session: the current one, or a saved one with `saved_id`.
fn cmd_session_rule(
    store: &Store,
    action: &str,
    id: &str,
    saved_id: Option<&str>,
) -> Result<(), String> {
    if let Some(sid) = saved_id
        && store.load_active().is_none_or(|a| a.id != sid)
    {
        let mut saved = store
            .load_session(sid)
            .ok_or_else(|| format!("session '{sid}' not found"))?;
        if !saved.apply_rule(action, id) {
            return Err(format!("unknown rules subcommand '{action}'"));
        }
        return store.save_history(&saved);
    }
    let Some(mut current) = store.load_active() else {
        return Ok(());
    };
    let before = current.clone();
    if !current.apply_rule(action, id) {
        return Err(format!("unknown rules subcommand '{action}'"));
    }
    if store.read_collector_pid().is_some() {
        store.send_control(action, Some(id))
    } else if current != before {
        store.save_active(&current)
    } else {
        Ok(())
    }
}

fn apply_rule_setting(rules: &mut Rules, key: &str, val: &str) -> Result<(), String> {
    let parse_bool = |s: &str| match s {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(format!("expected boolean for '{key}', got '{s}'")),
    };
    match key {
        "normal_ms" => {
            rules.normal_ms = val
                .parse::<u64>()
                .map_err(|_| "bad normal_ms")?
                .clamp(500, 30_000)
        }
        "focus_ms" => {
            rules.focus_ms = val
                .parse::<u64>()
                .map_err(|_| "bad focus_ms")?
                .clamp(200, 5_000)
        }
        "persistent" => rules.persistent = parse_bool(val)?,
        "inhibit_sleep" => rules.inhibit_sleep = parse_bool(val)?,
        "quiet_days" => {
            rules.quiet_days = val.parse::<u64>().map_err(|_| "bad quiet_days")?.min(3650)
        }
        "retention_days" => {
            rules.retention_days = val
                .parse::<u64>()
                .map_err(|_| "bad retention_days")?
                .min(3650)
        }
        "forget_inactive_days" => {
            rules.forget_inactive_days = val
                .parse::<u64>()
                .map_err(|_| "bad forget_inactive_days")?
                .min(3650)
        }
        "track_trends" => rules.track_trends = parse_bool(val)?,
        "sensitivity" => {
            if !rules.set_sensitivity(val) {
                return Err("sensitivity is low, normal or high".into());
            }
        }
        "cpu_spike_pct" => {
            rules.cpu_spike_pct = val
                .parse::<f64>()
                .map_err(|_| "bad cpu_spike_pct")?
                .clamp(5.0, 100.0)
        }
        "gpu_spike_pct" => {
            rules.gpu_spike_pct = val
                .parse::<f64>()
                .map_err(|_| "bad gpu_spike_pct")?
                .clamp(5.0, 100.0)
        }
        "spike_min_secs" => {
            rules.spike_min_secs = val
                .parse::<f64>()
                .map_err(|_| "bad spike_min_secs")?
                .clamp(0.5, 120.0)
        }
        "anomaly_cpu_pct" => {
            rules.anomaly_cpu_pct = val
                .parse::<f64>()
                .map_err(|_| "bad anomaly_cpu_pct")?
                .clamp(2.0, 100.0)
        }
        "anomaly_gpu_pct" => {
            rules.anomaly_gpu_pct = val
                .parse::<f64>()
                .map_err(|_| "bad anomaly_gpu_pct")?
                .clamp(2.0, 100.0)
        }
        "notify_spikes" => rules.notify_spikes = parse_bool(val)?,
        _ => return Err(format!("unknown setting '{key}'")),
    }
    Ok(())
}

fn cmd_history(store: &Store, args: &[String]) -> Result<(), String> {
    let want_json = args.iter().any(|a| a == "--json");
    let sub = args.first().map(String::as_str).unwrap_or("list");
    match sub {
        "list" => {
            let list = store.list_history();
            let rules = store.load_rules();
            if want_json {
                let items: Vec<Value> = list
                    .iter()
                    .map(|s| {
                        let bat = s.merged_battery();
                        obj([
                            ("id", Value::Str(s.id.clone())),
                            ("label", Value::Str(s.label.clone())),
                            ("keep", Value::Bool(s.keep)),
                            ("imported", Value::Bool(s.imported)),
                            ("start_ts", Value::Num(s.start_ts as f64)),
                            ("end_ts", Value::Num(s.end_ts as f64)),
                            ("active_secs", Value::Num(round1(s.active_secs()))),
                            ("segment_count", Value::Num(s.segments.len() as f64)),
                            ("app_count", Value::Num(s.merged_apps().len() as f64)),
                            ("spike_count", Value::Num(s.all_spikes().len() as f64)),
                            (
                                "finding",
                                findings::finding(s, &rules).map_or(Value::Null, Value::Str),
                            ),
                            (
                                "avg_watts",
                                bat.avg_watts()
                                    .map_or(Value::Null, |w| Value::Num(round1(w))),
                            ),
                            (
                                "drain_pct",
                                bat.drain_pct()
                                    .map_or(Value::Null, |d| Value::Num(round1(d))),
                            ),
                        ])
                    })
                    .collect();
                println!("{}", Value::Arr(items).to_json_string());
            } else if list.is_empty() {
                println!("No saved sessions yet.");
            } else {
                for s in list {
                    let keep = if s.keep { " [kept]" } else { "" };
                    let lbl = if s.label.is_empty() {
                        ""
                    } else {
                        &format!(" — {}", s.label)
                    };
                    println!(
                        "{}{keep}{lbl} · {} ({} part{}, {} spike{}) · {}",
                        s.id,
                        fmt_duration(s.active_secs()),
                        s.segments.len(),
                        if s.segments.len() == 1 { "" } else { "s" },
                        s.all_spikes().len(),
                        if s.all_spikes().len() == 1 { "" } else { "s" },
                        findings::finding(&s, &rules).unwrap_or("Nothing unusual".into())
                    );
                }
            }
            Ok(())
        }
        "show" => {
            let id = args.get(1).ok_or("usage: culprit history show <ID>")?;
            let sess = store
                .load_session(id)
                .ok_or_else(|| format!("session '{id}' not found"))?;
            if want_json {
                println!("{}", sess.to_json().to_json_string());
            } else {
                let rules = store.load_rules();
                println!("{}", format_report(&sess, &rules, None));
            }
            Ok(())
        }
        "keep" | "unkeep" => {
            let id = args.get(1).ok_or("usage: culprit history keep <ID>")?;
            let keep = sub == "keep";
            let mut sess = store
                .load_session(id)
                .ok_or_else(|| format!("session '{id}' not found"))?;
            sess.keep = keep;
            if store.load_active().is_some_and(|a| a.id == sess.id) {
                if store.read_collector_pid().is_some() {
                    let _ = store.send_control("keep", Some(if keep { "true" } else { "false" }));
                }
                let _ = store.save_active(&sess);
            }
            store.save_history(&sess)
        }
        "label" => {
            let id = args
                .get(1)
                .ok_or("usage: culprit history label <ID> <TEXT>")?;
            let text = args.get(2).cloned().unwrap_or_default();
            let mut sess = store
                .load_session(id)
                .ok_or_else(|| format!("session '{id}' not found"))?;
            sess.label = text.clone();
            if store.load_active().is_some_and(|a| a.id == sess.id) {
                if store.read_collector_pid().is_some() {
                    let _ = store.send_control("label", Some(&text));
                }
                let _ = store.save_active(&sess);
            }
            store.save_history(&sess)
        }
        "delete" => {
            let id = args.get(1).ok_or("usage: culprit history delete <ID>")?;
            store.delete_history(id)
        }
        "export" => {
            let (Some(id), Some(file)) = (args.get(1), args.get(2)) else {
                return Err("usage: culprit history export <ID> <FILE>".into());
            };
            transfer::export(store, id, Path::new(file))
        }
        "import" => {
            let file = args.get(1).ok_or("usage: culprit history import <FILE>")?;
            println!("{}", transfer::import(store, Path::new(file))?);
            Ok(())
        }
        "prune" => {
            let rules = store.load_rules();
            let n = store.prune_history(&rules, now_unix());
            if want_json {
                println!(
                    "{}",
                    obj([("removed", Value::Num(n as f64))]).to_json_string()
                );
            } else {
                println!("Removed {n} expired session(s).");
            }
            Ok(())
        }
        _ => Err(format!("unknown history subcommand '{sub}'")),
    }
}

fn cmd_compare(store: &Store, args: &[String]) -> Result<(), String> {
    let want_json = args.iter().any(|a| a == "--json");
    let pos: Vec<&String> = args.iter().filter(|a| !a.starts_with('-')).collect();
    if pos.len() < 2 {
        return Err("usage: culprit compare <BASE_ID> <ID1> [ID2 ...] [--json]".to_string());
    }
    let base = store
        .load_session(pos[0])
        .ok_or_else(|| format!("session '{}' not found", pos[0]))?;
    let mut targets = Vec::new();
    for id in &pos[1..] {
        targets.push(
            store
                .load_session(id)
                .ok_or_else(|| format!("session '{id}' not found"))?,
        );
    }
    let target_refs: Vec<&Session> = targets.iter().collect();
    let diff = compare_sessions_multi(&base, &target_refs);
    if want_json {
        println!("{}", diff.to_json_string());
        return Ok(());
    }

    let names: Vec<String> = targets.iter().map(|t| t.id.clone()).collect();
    println!("Baseline {} -> {}", base.id, names.join(", "));
    let other_computer = different_computers(&base, &target_refs);
    if other_computer {
        println!(
            "From different computers. The same work is a different percentage on another processor."
        );
    }
    if let Some(arr) = diff.get("apps").and_then(Value::as_arr) {
        for row in arr.iter().take(15) {
            let name = row.get("name").and_then(Value::as_str).unwrap_or("?");
            let b_cpu = row
                .get("base_cpu_avg_pct")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let n_cpu = row
                .get("new_cpu_avg_pct")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let b_ram = row
                .get("base_ram_peak_bytes")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let n_ram = row
                .get("new_ram_peak_bytes")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let ch = row
                .get("cpu_change_pct")
                .and_then(Value::as_f64)
                .filter(|_| !other_computer)
                .map_or(String::new(), |p| format!(" ({p:+.0}%)"));
            println!(
                "- {name}: CPU {b_cpu:.1}% -> {n_cpu:.1}%{ch} · peak RAM {} -> {}",
                fmt_bytes(b_ram),
                fmt_bytes(n_ram)
            );
        }
    }
    Ok(())
}

fn cmd_trends(store: &Store, args: &[String]) -> Result<(), String> {
    let want_json = args.iter().any(|a| a == "--json");
    let app_filter = arg_value(args, "--app");
    let points: Vec<_> = store
        .load_trends()
        .into_iter()
        .filter(|p| app_filter.is_none_or(|id| p.app_id == id))
        .collect();
    if want_json {
        println!(
            "{}",
            Value::Arr(points.iter().map(|p| p.to_json()).collect()).to_json_string()
        );
    } else if points.is_empty() {
        println!(
            "No trend points recorded yet (pin or focus apps to track trends across sessions)."
        );
    } else {
        for p in points.iter().rev().take(25) {
            println!(
                "{} · {} · CPU/hr {:.1}s ({:.1}%) · peak RAM {} · {:.1} wake-ups/s",
                p.session_id,
                p.app_name,
                p.cpu_secs_per_hour,
                p.cpu_avg_pct,
                fmt_bytes(p.ram_peak_bytes),
                p.wakeups_per_sec
            );
        }
    }
    Ok(())
}

fn cmd_report(store: &Store, args: &[String]) -> Result<(), String> {
    let id = arg_value(args, "--session").unwrap_or("active");
    let seg_indices = arg_value(args, "--segment").and_then(parse_segment_spec);
    let sess = store
        .load_session(id)
        .ok_or_else(|| format!("session '{id}' not found"))?;
    let rules = store.load_rules();
    print!("{}", format_report(&sess, &rules, seg_indices.as_deref()));
    Ok(())
}

/// Parse `--segment` specs like `"2"`, `"0,2,4"`, or `"1-3"` into sorted unique indices.
fn parse_segment_spec(spec: &str) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    for part in spec.split(',') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        if let Some((a, b)) = p.split_once('-') {
            let start = a.trim().parse::<usize>().ok()?;
            let end = b.trim().parse::<usize>().ok()?;
            let (lo, hi) = if start <= end {
                (start, end)
            } else {
                (end, start)
            };
            for i in lo..=hi.min(lo + 512) {
                out.push(i);
            }
        } else {
            out.push(p.parse::<usize>().ok()?);
        }
    }
    out.sort_unstable();
    out.dedup();
    (!out.is_empty()).then_some(out)
}

fn cmd_plugins(args: &[String]) -> Result<(), String> {
    let want_json = args.iter().any(|a| a == "--json");
    let cat = OpenDeckCatalog::discover_default();
    if want_json {
        let arr: Vec<Value> = cat
            .plugins
            .iter()
            .map(|p| {
                obj([
                    ("id", Value::Str(format!("opendeck:{}", p.id))),
                    ("plugin_id", Value::Str(p.id.clone())),
                    ("name", Value::Str(p.name.clone())),
                    ("icon", Value::Str(p.icon.clone())),
                ])
            })
            .collect();
        println!("{}", Value::Arr(arr).to_json_string());
    } else if cat.plugins.is_empty() {
        println!("No OpenDeck plugins found.");
    } else {
        for p in &cat.plugins {
            println!("{} ({})", p.name, p.id);
        }
    }
    Ok(())
}

fn arg_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn systemd_run_args_forward_state_config_and_opendeck_env_vars() {
        let env_pairs = vec![
            ("CULPRIT_STATE_DIR", "/tmp/c-state".to_string()),
            ("XDG_STATE_HOME", "/tmp/xdg-state".to_string()),
            ("XDG_CONFIG_HOME", "/tmp/xdg-cfg".to_string()),
            ("CULPRIT_OPENDECK_DIR", "/tmp/opendeck".to_string()),
        ];
        let args = build_systemd_run_args(
            Path::new("/usr/local/bin/culprit"),
            &["collect".into(), "--persistent".into()],
            &env_pairs,
        );
        assert!(args.contains(&"--unit=culprit-collector".to_string()));
        assert!(args.contains(&"--setenv=CULPRIT_STATE_DIR=/tmp/c-state".to_string()));
        assert!(args.contains(&"--setenv=XDG_STATE_HOME=/tmp/xdg-state".to_string()));
        assert!(args.contains(&"--setenv=XDG_CONFIG_HOME=/tmp/xdg-cfg".to_string()));
        assert!(args.contains(&"--setenv=CULPRIT_OPENDECK_DIR=/tmp/opendeck".to_string()));
        let dash = args.iter().position(|a| a == "--").unwrap();
        assert_eq!(args[dash + 1], "/usr/local/bin/culprit");
    }

    #[test]
    fn detects_systemd_unit_already_exists_error() {
        assert!(is_unit_exists_error(
            "Failed to start transient service unit: Unit culprit-collector.service already exists."
        ));
        assert!(!is_unit_exists_error(
            "Failed to connect to bus: No medium found"
        ));
    }

    #[test]
    fn the_running_session_is_told_behind_a_saved_one() {
        let dir = env::temp_dir().join(format!("culprit-live-{}", std::process::id()));
        let store = Store::open(dir.clone()).unwrap();
        let session = |id: &str, state: &str, app: &str| {
            let text = format!(
                r#"{{"id":"{id}","state":"{state}","until_ts":500,"segments":[{{"index":0,"active_secs":90,"apps":[],
                "spikes":[{{"ts":7,"app_id":"{app}","app_name":"A","app_kind":"app","metric":"cpu","kind":"heavy","peak_value":50}}]}}]}}"#
            );
            Session::from_json(&json::parse(&text).unwrap()).unwrap()
        };
        let (saved, running) = (
            session("old", "stopped", "app:old"),
            session("new", "recording", "app:new"),
        );
        let mut rules = Rules::default();
        let status = |shown, rules: &Rules, behind| {
            build_status_json(Some(shown), rules, Some(1), false, None, behind, &store)
        };
        let v = status(&saved, &rules, Some(Some(&running)));
        let live = v.get("live").unwrap();
        let now = live.get("session").unwrap();
        assert_eq!(now.get("state").and_then(Value::as_str), Some("recording"));
        assert_eq!(now.get("until_ts").and_then(Value::as_f64), Some(500.0));
        assert_eq!(now.get("active_secs").and_then(Value::as_f64), Some(90.0));
        let spikes = |v: &Value| v.get("spikes").and_then(Value::as_arr).unwrap().len();
        assert_eq!(spikes(live), 1);
        rules.ignored.insert("app:new".into());
        let v = status(&saved, &rules, Some(Some(&running)));
        assert_eq!(spikes(v.get("live").unwrap()), 0);
        // Nothing to tell apart when the running one itself is shown, or there is none.
        for behind in [None, Some(None)] {
            let v = status(&running, &rules, behind);
            assert!(matches!(v.get("live"), Some(Value::Null)));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rule_setting_accepts_decimal_anomaly_cpu_pct() {
        let mut r = Rules::default();
        apply_rule_setting(&mut r, "anomaly_cpu_pct", "4.5").unwrap();
        assert!((r.anomaly_cpu_pct - 4.5).abs() < 1e-9);
    }

    #[test]
    fn parses_single_list_and_range_segment_specs() {
        assert_eq!(parse_segment_spec("2"), Some(vec![2]));
        assert_eq!(parse_segment_spec("3,0,2,0"), Some(vec![0, 2, 3]));
        assert_eq!(parse_segment_spec("1-3,5"), Some(vec![1, 2, 3, 5]));
        assert_eq!(parse_segment_spec("bad"), None);
    }
}
