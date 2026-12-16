//! Finding the `.desktop` file for an app name, so `open` can launch it. Pure parsing and matching;
//! the Linux host reads the real files and runs `gio launch`.

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// File name without `.desktop`, such as `org.gnome.Calculator`.
    pub id: String,
    pub name: String,
    pub generic_name: String,
    pub exec: String,
    pub startup_wm_class: String,
    pub hidden: bool,
    pub path: PathBuf,
}

/// Parse the `[Desktop Entry]` group of a `.desktop` file. Unlocalised keys only.
pub fn parse(id: &str, path: PathBuf, text: &str) -> Option<Entry> {
    let mut in_main = false;
    let mut e = Entry {
        id: id.trim_end_matches(".desktop").to_owned(),
        name: String::new(),
        generic_name: String::new(),
        exec: String::new(),
        startup_wm_class: String::new(),
        hidden: false,
        path,
    };
    let mut is_app = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        match k.trim() {
            "Type" => is_app = v.trim() == "Application",
            "Name" => e.name = v.trim().to_owned(),
            "GenericName" => e.generic_name = v.trim().to_owned(),
            "Exec" => e.exec = v.trim().to_owned(),
            "StartupWMClass" => e.startup_wm_class = v.trim().to_owned(),
            "NoDisplay" | "Hidden" => e.hidden |= v.trim() == "true",
            _ => {}
        }
    }
    (is_app && !e.name.is_empty() && !e.exec.is_empty()).then_some(e)
}

/// How well `query` names this entry: 0 means no match, higher is better.
pub fn score(e: &Entry, query: &str) -> u32 {
    let q = query.trim().trim_end_matches(".desktop").to_lowercase();
    if q.is_empty() {
        return 0;
    }
    let name = e.name.to_lowercase();
    let id = e.id.to_lowercase();
    let last = id.rsplit('.').next().unwrap_or(&id).to_owned();
    let class = e.startup_wm_class.to_lowercase();
    if name == q || id == q {
        100
    } else if last == q || class == q {
        90
    } else if name.starts_with(&q) {
        70
    } else if name.contains(&q) || last.contains(&q) {
        50
    } else if e.generic_name.to_lowercase().contains(&q) {
        30
    } else {
        0
    }
}

/// The best entry for `query`, ignoring hidden entries. Ties go to the shorter name.
pub fn best_match<'a>(entries: &'a [Entry], query: &str) -> Option<&'a Entry> {
    entries
        .iter()
        .filter(|e| !e.hidden)
        .map(|e| (score(e, query), e))
        .filter(|(s, _)| *s > 0)
        .max_by(|(sa, a), (sb, b)| sa.cmp(sb).then(b.name.len().cmp(&a.name.len())))
        .map(|(_, e)| e)
}

/// The `Exec` line with field codes (`%U`, `%f`...) removed, split into words.
pub fn exec_words(exec: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' if quoted => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    words.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words.retain(|w| !(w.len() == 2 && w.starts_with('%')));
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    const CALC: &str = "[Desktop Entry]\nType=Application\nName=Calculator\nName[de]=Rechner\nGenericName=Calculator\nExec=gnome-calculator %U\nStartupWMClass=gnome-calculator\n\n[Desktop Action new]\nName=New\nExec=other\n";
    const GEDIT: &str = "[Desktop Entry]\nType=Application\nName=Text Editor\nExec=gedit --new-window %F\n";
    const HIDDEN: &str = "[Desktop Entry]\nType=Application\nName=Calc Helper\nExec=helper\nNoDisplay=true\n";

    fn entries() -> Vec<Entry> {
        vec![
            parse("org.gnome.Calculator.desktop", "/usr/share/applications/org.gnome.Calculator.desktop".into(), CALC).unwrap(),
            parse("org.gnome.gedit.desktop", "/usr/share/applications/org.gnome.gedit.desktop".into(), GEDIT).unwrap(),
            parse("calc-helper.desktop", "/x".into(), HIDDEN).unwrap(),
        ]
    }

    #[test]
    fn parses_main_group_only() {
        let e = &entries()[0];
        assert_eq!(e.name, "Calculator");
        assert_eq!(e.exec, "gnome-calculator %U");
        assert_eq!(e.id, "org.gnome.Calculator");
    }

    #[test]
    fn matches_by_name_id_and_class() {
        let es = entries();
        assert_eq!(best_match(&es, "calculator").unwrap().id, "org.gnome.Calculator");
        assert_eq!(best_match(&es, "gnome-calculator").unwrap().id, "org.gnome.Calculator");
        assert_eq!(best_match(&es, "text editor").unwrap().id, "org.gnome.gedit");
        assert_eq!(best_match(&es, "gedit").unwrap().id, "org.gnome.gedit");
        assert!(best_match(&es, "photoshop").is_none());
    }

    #[test]
    fn hidden_entries_never_match() {
        assert_ne!(best_match(&entries(), "calc").unwrap().id, "calc-helper");
    }

    #[test]
    fn exec_field_codes_are_dropped() {
        assert_eq!(exec_words("gedit --new-window %F"), ["gedit", "--new-window"]);
        assert_eq!(exec_words("\"/opt/my app/run\" --flag \"a b\" %u"), ["/opt/my app/run", "--flag", "a b"]);
    }
}
