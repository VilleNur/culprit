//! Whether a finished session showed something worth keeping it longer for.

use crate::model::{AppKind, AppMetrics, Resource, Rules, Session, compute_battery_shares};
use crate::session::{fmt_bytes, told_shortages};

/// Too short to tell what is normal.
const MIN_SECS: f64 = 20.0;

/// The worst thing in the session, such as "Web Browser: 1 core full for 3 m 10 s". None when
/// nothing was unusual. The limits are the same as in `reasonsToSuspect` in logic.js, which writes
/// the answer in the pop-up: change both.
pub fn finding(session: &Session, rules: &Rules) -> Option<String> {
    let active = session.active_secs();
    if active < MIN_SECS {
        return None;
    }
    let rules = rules.with_session(session);
    let apps = session.merged_apps();
    let shares = compute_battery_shares(&apps, &session.merged_battery());
    let hide_system = rules.ignored.contains("group:system");

    let worst = apps
        .iter()
        .filter(|(id, a)| {
            !rules.ignored.contains(*id) && !(hide_system && a.kind == AppKind::System)
        })
        .filter_map(|(id, a)| {
            let share = shares.get(id).copied().unwrap_or(0.0);
            let (score, text) = worst_reason(a, active, share)?;
            Some((score, format!("{}: {text}", a.name)))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, text)) = worst {
        return Some(text);
    }

    let all: Vec<usize> = (0..session.segments.len()).collect();
    let (what, secs, user) = told_shortages(session, &all, &apps, &rules)
        .into_iter()
        // Short waits for the disk are common. Without an app to look at they tell nothing.
        .filter(|(what, _, user)| *what != Resource::Disk || user.is_some())
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    let text = match what {
        Resource::Memory => "Memory nearly full",
        Resource::Disk => "Programs waited for the disk",
        Resource::GraphicsMemory => "Graphics memory nearly full",
    };
    let user = user.map_or(String::new(), |name| format!(" ({name})"));
    Some(format!("{text} for {}{user}", fmt_time(secs)))
}

fn worst_reason(a: &AppMetrics, active: f64, battery_share: f64) -> Option<(f64, String)> {
    let mut out = Vec::new();
    let full = a.cores_full();
    if full > 0 && a.core_full_longest_secs >= 30.0 {
        out.push((
            35.0 + (a.core_full_secs / 15.0).min(40.0),
            format!(
                "{full} core{} full for {}",
                if full == 1 { "" } else { "s" },
                fmt_time(a.core_full_secs)
            ),
        ));
    }
    let (cpu, gpu) = (a.cpu_avg_pct(active), a.gpu_avg_pct(active));
    if cpu >= 15.0 {
        out.push((25.0 + cpu, format!("{cpu:.0}% of the processor on average")));
    }
    if gpu >= 30.0 {
        out.push((gpu, format!("{gpu:.0}% of the graphics card on average")));
    }
    if a.ram_growth_bytes > 0 {
        let gb = a.ram_growth_bytes as f64 / 1_073_741_824.0;
        out.push((
            35.0 + (gb * 15.0).min(40.0),
            format!("memory grew by {}", fmt_bytes(a.ram_growth_bytes)),
        ));
    }
    if a.spike_count >= 3 {
        out.push((
            15.0 + (f64::from(a.spike_count) * 2.0).min(30.0),
            format!("{} spikes", a.spike_count),
        ));
    }
    if a.always_active() && a.kind != AppKind::System && battery_share >= 15.0 {
        out.push((
            25.0 + battery_share,
            format!("hardly ever rested ({battery_share:.0}% of the battery use)"),
        ));
    }
    out.into_iter().max_by(|a, b| a.0.total_cmp(&b.0))
}

/// Written as in the pop-up (`fmtDuration` in logic.js).
fn fmt_time(secs: f64) -> String {
    let s = secs.round() as u64;
    match s {
        0..60 => format!("{s} s"),
        60..600 if s % 60 > 0 => format!("{} m {} s", s / 60, s % 60),
        60..3600 => format!("{} min", s / 60),
        _ if s % 3600 < 60 => format!("{} h", s / 3600),
        _ => format!("{} h {} m", s / 3600, s % 3600 / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    /// One session of 10 minutes with one app that has these numbers.
    fn session(app: &str, rest: &str) -> Session {
        let text = format!(
            r#"{{"id":"20260101-120000","start_ts":1000,"end_ts":1600,"state":"stopped",
            "segments":[{{"index":0,"start_ts":1000,"end_ts":1600,"active_secs":600,
            "apps":[{{"id":"app:game","name":"Game","kind":"app","samples":300,"present_secs":600{app}}}]{rest}}}]}}"#
        );
        Session::from_json(&json::parse(&text).unwrap()).unwrap()
    }

    #[test]
    fn tells_what_was_unusual() {
        let rules = Rules::default();
        let of = |app: &str| finding(&session(app, ""), &rules);
        assert_eq!(of(""), None);
        assert_eq!(of(r#","spike_count":2"#), None);
        assert_eq!(of(r#","spike_count":3"#).unwrap(), "Game: 3 spikes");
        assert_eq!(
            of(r#","spike_count":3,"core_full_secs":190,"core_full_thread_secs":190,"core_full_longest_secs":84"#).unwrap(),
            "Game: 1 core full for 3 m 10 s"
        );
        assert_eq!(
            of(r#","ram_growth_bytes":524288000,"ram_growth_secs":600"#).unwrap(),
            "Game: memory grew by 500 MB"
        );
        let short_of = |what: &str, bytes: u64| {
            let rest = format!(
                r#","shortages":{{"{what}":{{"secs":45,"now":false,"used_by":{{"app:game":{bytes}}}}}}}"#
            );
            finding(&session("", &rest), &rules)
        };
        assert_eq!(
            short_of("disk", 50 << 20).unwrap(),
            "Programs waited for the disk for 45 s (Game)"
        );
        // The largest user of next to nothing isn't the reason.
        assert_eq!(short_of("disk", 2 << 20), None);
        assert_eq!(
            short_of("memory", 9).unwrap(),
            "Memory nearly full for 45 s (Game)"
        );
        let brief = r#","shortages":{"disk":{"secs":2,"now":false,"used_by":{"app:game":9}}}"#;
        assert_eq!(finding(&session("", brief), &rules), None);
    }

    #[test]
    fn times_are_written_as_in_the_pop_up() {
        let times = [45.0, 60.0, 190.0, 1030.0, 3600.0, 3900.0].map(fmt_time);
        assert_eq!(
            times,
            ["45 s", "1 min", "3 m 10 s", "17 min", "1 h", "1 h 5 m"]
        );
    }

    #[test]
    fn rules_from_before_quiet_sessions_had_their_own_time() {
        let days = |text: &str| {
            let r = Rules::from_json(&json::parse(text).unwrap());
            (r.retention_days, r.quiet_days)
        };
        assert_eq!(days(r#"{"retention_days":7}"#), (30, 2), "was the default");
        assert_eq!(days(r#"{"retention_days":14}"#), (14, 2));
        assert_eq!(days(r#"{"retention_days":0}"#), (0, 0), "keep everything");
        assert_eq!(days(r#"{"retention_days":7,"quiet_days":1}"#), (7, 1));
    }

    #[test]
    fn ignored_apps_and_very_short_runs_are_never_important() {
        let mut s = session(r#","spike_count":9"#, "");
        s.session_ignored.insert("app:game".into());
        assert_eq!(finding(&s, &Rules::default()), None);
        s.session_ignored.clear();
        assert!(finding(&s, &Rules::default()).is_some());
        s.segments[0].active_secs = 15.0;
        assert_eq!(finding(&s, &Rules::default()), None);
    }
}
