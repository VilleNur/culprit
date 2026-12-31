//! Discovers installed OpenDeck plugins from manifest.json and matches their processes.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::json::{self, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenDeckPlugin {
    /// Folder stem without `.sdPlugin`, e.g. `dev.deckplugins.weather`.
    pub id: String,
    /// Human-readable name from manifest.json, e.g. `Weather and Warnings`.
    pub name: String,
    /// Absolute path to icon image if found, else empty.
    pub icon: String,
    /// Canonical or clean directory path of `<id>.sdPlugin`.
    pub dir: PathBuf,
    /// Expected binary path from CodePathLin / CodePath if present.
    pub code_path: Option<PathBuf>,
}

#[derive(Clone, Debug, Default)]
pub struct OpenDeckCatalog {
    pub plugins: Vec<OpenDeckPlugin>,
}

impl OpenDeckCatalog {
    pub fn discover_default() -> Self {
        if let Ok(dir) = env::var("CULPRIT_OPENDECK_DIR") {
            return Self::from_dir(Path::new(&dir));
        }
        let cfg = env::var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|_| env::var("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|_| PathBuf::from("/nonexistent"));
        Self::from_dir(&cfg.join("opendeck/plugins"))
    }

    pub fn from_dir(plugins_dir: &Path) -> Self {
        let mut plugins = Vec::new();
        let Ok(rd) = fs::read_dir(plugins_dir) else {
            return Self { plugins };
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let fname = entry.file_name().to_string_lossy().to_string();
            let Some(id) = fname.strip_suffix(".sdPlugin") else {
                continue;
            };
            if !path.is_dir() {
                continue;
            }
            let manifest_path = path.join("manifest.json");
            let manifest = fs::read_to_string(&manifest_path)
                .ok()
                .and_then(|s| json::parse(&s).ok());
            let name = manifest
                .as_ref()
                .and_then(|m| m.get("Name"))
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| short_plugin_id(id));
            let icon = manifest
                .as_ref()
                .and_then(|m| m.get("Icon"))
                .and_then(Value::as_str)
                .and_then(|rel| resolve_plugin_icon(&path, rel))
                .unwrap_or_default();
            let code_rel = manifest.as_ref().and_then(|m| {
                m.get("CodePathLin")
                    .or_else(|| m.get("CodePath"))
                    .and_then(Value::as_str)
            });
            let code_path = code_rel.map(|rel| path.join(rel));
            let dir = fs::canonicalize(&path).unwrap_or(path);
            plugins.push(OpenDeckPlugin {
                id: id.to_string(),
                name,
                icon,
                dir,
                code_path,
            });
        }
        plugins.sort_by_key(|a| a.name.to_lowercase());
        Self { plugins }
    }

    /// Match a process to an installed OpenDeck plugin.
    /// Matches by executable path inside `<id>.sdPlugin/`, OR (only when `under_opendeck` is true,
    /// i.e. the process descends from OpenDeck) by cwd/cmdline for script-based plugins (Node/Python).
    /// Unrelated editors or terminals with `.sdPlugin` in their arguments or cwd are NOT matched.
    pub fn match_process<'a>(
        &'a self,
        exe: Option<&Path>,
        cwd: Option<&Path>,
        cmdline: &[String],
        under_opendeck: bool,
    ) -> Option<&'a OpenDeckPlugin> {
        for p in &self.plugins {
            if let Some(e) = exe {
                if e.starts_with(&p.dir) {
                    return Some(p);
                }
                if let Some(cp) = &p.code_path
                    && (e == cp
                        || (e.ends_with(cp.file_name().unwrap_or_default())
                            && e.to_string_lossy().contains(&format!("{}.sdPlugin", p.id))))
                {
                    return Some(p);
                }
            }
            if under_opendeck {
                if let Some(c) = cwd
                    && c.starts_with(&p.dir)
                {
                    return Some(p);
                }
                let marker = format!("{}.sdPlugin", p.id);
                if cmdline.iter().any(|arg| arg.contains(&marker)) {
                    return Some(p);
                }
            }
        }
        None
    }

    /// Detect a plugin installed mid-session from its executable path, or (only when descended
    /// from OpenDeck) from cwd/cmdline.
    pub fn match_dynamic(
        exe: Option<&Path>,
        cwd: Option<&Path>,
        cmdline: &[String],
        under_opendeck: bool,
    ) -> Option<OpenDeckPlugin> {
        let mut candidates: Vec<String> = Vec::new();
        if let Some(e) = exe {
            candidates.push(e.to_string_lossy().to_string());
        }
        if under_opendeck {
            if let Some(c) = cwd {
                candidates.push(c.to_string_lossy().to_string());
            }
            for arg in cmdline {
                candidates.push(arg.clone());
            }
        }
        for cand in candidates {
            if let Some(end) = cand.find(".sdPlugin") {
                let prefix = &cand[..end];
                let start = prefix.rfind('/').map_or(0, |i| i + 1);
                let id = &prefix[start..];
                let valid_id = !id.is_empty()
                    && !id.contains('*')
                    && !id.contains('?')
                    && !id.contains('[')
                    && !id.contains(']')
                    && !id.chars().any(char::is_whitespace);
                if valid_id {
                    let dir = PathBuf::from(&cand[..end + ".sdPlugin".len()]);
                    let manifest = fs::read_to_string(dir.join("manifest.json"))
                        .ok()
                        .and_then(|s| json::parse(&s).ok());
                    let name = manifest
                        .as_ref()
                        .and_then(|m| m.get("Name"))
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| short_plugin_id(id));
                    let icon = manifest
                        .as_ref()
                        .and_then(|m| m.get("Icon"))
                        .and_then(Value::as_str)
                        .and_then(|rel| resolve_plugin_icon(&dir, rel))
                        .unwrap_or_default();
                    return Some(OpenDeckPlugin {
                        id: id.to_string(),
                        name,
                        icon,
                        dir,
                        code_path: None,
                    });
                }
            }
        }
        None
    }
}

fn short_plugin_id(id: &str) -> String {
    let tail = id.rsplit('.').next().unwrap_or(id);
    let mut chars = tail.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => id.to_string(),
    }
}

fn resolve_plugin_icon(plugin_dir: &Path, rel: &str) -> Option<String> {
    let base = plugin_dir.join(rel);
    if base.is_file() {
        return Some(base.to_string_lossy().to_string());
    }
    for ext in ["svg", "png", "@2x.png"] {
        let cand = if ext.starts_with('@') {
            PathBuf::from(format!("{}{ext}", base.to_string_lossy()))
        } else {
            PathBuf::from(format!("{}.{ext}", base.to_string_lossy()))
        };
        if cand.is_file() {
            return Some(cand.to_string_lossy().to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn discovers_and_matches_plugin_manifest() {
        let tmp = env::temp_dir().join(format!(
            "culprit-od-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pdir = tmp.join("dev.deckplugins.weather.sdPlugin");
        fs::create_dir_all(pdir.join("icons")).unwrap();
        fs::write(pdir.join("icons/plugin.svg"), "<svg/>").unwrap();
        fs::write(
            pdir.join("manifest.json"),
            r#"{"Name":"Weather and Warnings","Icon":"icons/plugin","CodePathLin":"weather"}"#,
        )
        .unwrap();

        let cat = OpenDeckCatalog::from_dir(&tmp);
        assert_eq!(cat.plugins.len(), 1);
        assert_eq!(cat.plugins[0].name, "Weather and Warnings");
        assert!(cat.plugins[0].icon.ends_with("plugin.svg"));

        let exe = cat.plugins[0].dir.join("weather");
        let matched = cat.match_process(Some(&exe), None, &[], false);
        assert_eq!(
            matched.map(|p| p.id.as_str()),
            Some("dev.deckplugins.weather")
        );

        // An unrelated editor with `.sdPlugin` in cwd or args must NOT match as the plugin (bug #20).
        let editor = Path::new("/usr/bin/vim");
        let arg = pdir.join("manifest.json").to_string_lossy().to_string();
        assert!(
            cat.match_process(Some(editor), Some(&pdir), std::slice::from_ref(&arg), false)
                .is_none()
        );
        assert!(
            OpenDeckCatalog::match_dynamic(
                Some(editor),
                Some(&pdir),
                std::slice::from_ref(&arg),
                false
            )
            .is_none()
        );

        // A script plugin descended from OpenDeck DOES match via cmdline/cwd.
        let node = Path::new("/usr/bin/node");
        assert_eq!(
            cat.match_process(Some(node), Some(&pdir), &[arg], true)
                .map(|p| p.id.as_str()),
            Some("dev.deckplugins.weather")
        );

        // Glob patterns like `*.sdPlugin` must never match as a plugin ID.
        assert!(
            OpenDeckCatalog::match_dynamic(
                Some(node),
                None,
                &["/home/user/.config/opendeck/plugins/*.sdPlugin".into()],
                true
            )
            .is_none()
        );

        let _ = fs::remove_dir_all(&tmp);
    }
}
