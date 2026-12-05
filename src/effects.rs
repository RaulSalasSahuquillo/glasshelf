//! Compositor effects (Hyprland's own blur behind the dock and behind the 3D overview).
//!
//! The two options of the settings window ("Compositor effects") become layer rules in a small
//! file, `~/.config/hypr/dock-effects.conf`, which `hyprland.conf` pulls in with
//! `source = ~/.config/hypr/dock-effects.conf`. The dock rewrites that file atomically and asks
//! Hyprland to `reload`, debounced. Because the rules live in a sourced file they survive every
//! later reload of the configuration (themes, `hyprctl reload`...) without the dock having to
//! reapply anything, and no `hyprctl keyword layerrule` is ever sent: Hyprland 0.53 can abort
//! when layer rules are changed live while layer surfaces are mapped.
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Wait this long after the last change before touching the file (a burst of toggles = one reload).
pub const DEBOUNCE: Duration = Duration::from_millis(600);
/// Never reload more often than this.
pub const MIN_RELOAD_GAP: Duration = Duration::from_secs(2);

/// Pixels of the dock whose alpha is below this are not blurred, so the soft shadow around the
/// capsule does not leave a dark halo; only the glass itself is.
const DOCK_IGNORE_ALPHA: f32 = 0.2;
/// The overview paints its own dimming layer; blur everything that is not fully transparent.
const OVERVIEW_IGNORE_ALPHA: f32 = 0.0;

/// `$GLASSDOCK_EFFECTS_CONF`, otherwise `$XDG_CONFIG_HOME/hypr/dock-effects.conf`.
pub fn conf_path() -> PathBuf {
    if let Some(p) = std::env::var_os("GLASSDOCK_EFFECTS_CONF").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into())).join(".config"));
    base.join("hypr").join("dock-effects.conf")
}

/// Contents of the rule file for the given options. With both off it only holds comments, which
/// is what keeps a `source` line harmless.
pub fn render(ns: &str, blur_dock: bool, blur_overview: bool) -> String {
    // The namespace goes into a regex: escape anything that is not a plain word character.
    let ns: String = ns
        .chars()
        .flat_map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' {
                vec![c]
            } else {
                vec!['\\', c]
            }
        })
        .collect();
    let mut s = String::from(
        "# Generado por GlassDock (Ajustes > Efectos del compositor). No lo edites a mano: se reescribe solo.\n\
         # hyprland.conf lo incluye con:  source = ~/.config/hypr/dock-effects.conf\n",
    );
    if blur_dock {
        s += &format!(
            "\nlayerrule {{\n    name = dock-fx-blur\n    match:namespace = ^{ns}$\n    blur = on\n    ignore_alpha = {DOCK_IGNORE_ALPHA}\n}}\n"
        );
    }
    if blur_overview {
        s += &format!(
            "\nlayerrule {{\n    name = overview3d-fx-blur\n    match:namespace = ^overview3d$\n    blur = on\n    ignore_alpha = {OVERVIEW_IGNORE_ALPHA}\n}}\n"
        );
    }
    s
}

/// Whether `text` (a rendered file) turns any effect on.
pub fn has_rules(text: &str) -> bool {
    text.contains("layerrule")
}

/// Writes `text` through a temporary file + rename (a Hyprland reload never sees half a file).
/// Follows a symlink instead of replacing it.
pub fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path = resolved.as_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// What a sync has to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    /// The file already says it.
    Nothing,
    /// Write the file only: no rule is on now and none was before, a reload would change nothing.
    WriteOnly,
    /// Write the file and reload Hyprland.
    WriteAndReload,
}

pub fn plan(on_disk: Option<&str>, wanted: &str) -> Plan {
    if on_disk == Some(wanted) {
        return Plan::Nothing;
    }
    let was_on = on_disk.is_some_and(has_rules);
    if on_disk.is_none() && !has_rules(wanted) || !was_on && !has_rules(wanted) {
        Plan::WriteOnly
    } else {
        Plan::WriteAndReload
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_is_only_comments() {
        let t = render("glassdock", false, false);
        assert!(!has_rules(&t));
        assert!(t.lines().all(|l| l.is_empty() || l.starts_with('#')));
    }

    #[test]
    fn each_option_adds_its_own_rule() {
        let d = render("glassdock", true, false);
        assert!(d.contains("^glassdock$") && !d.contains("overview3d"));
        let o = render("glassdock", false, true);
        assert!(o.contains("^overview3d$") && !o.contains("glassdock$"));
        let both = render("glassdock", true, true);
        assert_eq!(both.matches("layerrule {").count(), 2);
        assert_eq!(both.matches('{').count(), both.matches('}').count());
    }

    #[test]
    fn namespace_is_escaped_for_the_regex() {
        let t = render("my.dock", true, false);
        assert!(t.contains("match:namespace = ^my\\.dock$"), "{t}");
    }

    #[test]
    fn plans() {
        let off = render("glassdock", false, false);
        let on = render("glassdock", true, false);
        assert_eq!(plan(Some(&on), &on), Plan::Nothing);
        assert_eq!(plan(None, &off), Plan::WriteOnly);
        assert_eq!(plan(Some("# old"), &off), Plan::WriteOnly);
        assert_eq!(plan(None, &on), Plan::WriteAndReload);
        assert_eq!(plan(Some(&off), &on), Plan::WriteAndReload);
        assert_eq!(plan(Some(&on), &off), Plan::WriteAndReload);
    }

    #[test]
    fn atomic_write_follows_symlinks() {
        let d = std::env::temp_dir().join(format!("glassdock-fx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let real = d.join("real.conf");
        std::fs::write(&real, "x").unwrap();
        let link = d.join("dock-effects.conf");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write_atomic(&link, "hola\n").unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "hola\n");
        let fresh = d.join("sub").join("a.conf");
        write_atomic(&fresh, "b").unwrap();
        assert_eq!(std::fs::read_to_string(&fresh).unwrap(), "b");
    }
}
