//! Skills : lecture seule des `SKILL.md` installés (globaux et du projet).

use crate::projects::Db;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::Manager;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// `global` ou `project`.
    pub source: String,
    /// Dossier du skill (pour l'audit).
    pub dir: String,
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    let b = v.as_bytes();
    if b.len() >= 2 && (b[0] == b'"' || b[0] == b'\'') && b[b.len() - 1] == b[0] {
        v[1..v.len() - 1].to_string()
    } else {
        v.to_string()
    }
}

/// Lit `name` et `description` du frontmatter YAML (bloc entre deux `---`).
/// Gère les valeurs simples, entre guillemets et multilignes (`>`, `|`, ou
/// lignes indentées).
pub fn parse_frontmatter(text: &str) -> (Option<String>, Option<String>) {
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, None);
    }
    let mut block: Vec<&str> = Vec::new();
    for l in lines {
        if l.trim() == "---" {
            break;
        }
        block.push(l);
    }
    let mut name = None;
    let mut description = None;
    let mut i = 0;
    while i < block.len() {
        let line = block[i];
        i += 1;
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if line.starts_with(char::is_whitespace) {
            continue;
        }
        let key = key.trim();
        if key != "name" && key != "description" {
            continue;
        }
        let mut value = value.trim().to_string();
        let folded = matches!(value.as_str(), ">" | "|" | ">-" | "|-" | ">+" | "|+");
        if folded {
            value.clear();
        }
        // Lignes de continuation indentées.
        let mut parts: Vec<String> = Vec::new();
        while i < block.len()
            && (block[i].starts_with(char::is_whitespace) || block[i].trim().is_empty())
        {
            if !block[i].trim().is_empty() {
                parts.push(block[i].trim().to_string());
            }
            i += 1;
        }
        let mut out = unquote(&value);
        for p in parts {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&p);
        }
        match key {
            "name" => name = Some(out),
            _ => description = Some(out),
        }
    }
    (name, description)
}

fn scan_dir(dir: &Path, source: &str, out: &mut Vec<Skill>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut found: Vec<Skill> = Vec::new();
    for e in entries.flatten() {
        let folder = e.file_name().to_string_lossy().into_owned();
        if folder.starts_with('.') {
            continue;
        }
        let file = e.path().join("SKILL.md");
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let (name, description) = parse_frontmatter(&text);
        let name = name.filter(|n| !n.is_empty()).unwrap_or(folder);
        found.push(Skill {
            name,
            description: description.unwrap_or_default(),
            source: source.to_string(),
            dir: e.path().to_string_lossy().into_owned(),
        });
    }
    found.sort_by_key(|a| a.name.to_lowercase());
    out.extend(found);
}

/// Skills visibles : globales (`~/.claude/skills`, `~/.codex/skills`) puis
/// celles du projet ; à nom égal, celle du projet l'emporte.
pub fn collect(home: Option<&Path>, project: Option<&Path>) -> Vec<Skill> {
    let mut all = Vec::new();
    if let Some(h) = home {
        scan_dir(&h.join(".claude").join("skills"), "global", &mut all);
        scan_dir(&h.join(".codex").join("skills"), "global", &mut all);
    }
    if let Some(p) = project {
        scan_dir(&p.join(".claude").join("skills"), "project", &mut all);
    }
    let mut out: Vec<Skill> = Vec::new();
    for s in all {
        match out.iter().position(|o| o.name == s.name) {
            Some(i) if s.source == "project" => out[i] = s,
            Some(_) => {}
            None => out.push(s),
        }
    }
    out
}

#[tauri::command]
pub async fn list_skills(
    app: tauri::AppHandle,
    project_id: Option<i64>,
) -> Result<Vec<Skill>, String> {
    crate::blocking(move || {
        let project: Option<PathBuf> = match project_id {
            Some(pid) => {
                let db = app.state::<Db>();
                let conn = db.0.lock().map_err(|e| e.to_string())?;
                crate::projects::list(&conn)?
                    .into_iter()
                    .find(|p| p.id == pid)
                    .map(|p| PathBuf::from(p.path))
            }
            None => None,
        };
        Ok(collect(
            crate::clis::home_dir().as_deref(),
            project.as_deref(),
        ))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_simple_et_guillemets() {
        let t = "---\nname: revue\ndescription: \"Relit un diff\"\n---\n# Corps\nname: ignoré";
        let (n, d) = parse_frontmatter(t);
        assert_eq!(n.as_deref(), Some("revue"));
        assert_eq!(d.as_deref(), Some("Relit un diff"));
    }

    #[test]
    fn frontmatter_multiligne_et_bom() {
        let t = "\u{feff}---\r\nname: x\r\ndescription: >\r\n  première ligne\r\n  seconde\r\nother: 1\r\n---\r\n";
        let (n, d) = parse_frontmatter(t);
        assert_eq!(n.as_deref(), Some("x"));
        assert_eq!(d.as_deref(), Some("première ligne seconde"));
    }

    #[test]
    fn sans_frontmatter() {
        assert_eq!(parse_frontmatter("# titre\nname: a"), (None, None));
    }

    #[test]
    fn collecte_globales_et_projet() {
        let root = std::env::temp_dir().join(format!("psas-skills-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mk = |base: &Path, folder: &str, body: &str| {
            let d = base.join(folder);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("SKILL.md"), body).unwrap();
        };
        let home = root.join("home");
        let proj = root.join("proj");
        mk(
            &home.join(".claude/skills"),
            "a",
            "---\nname: alpha\ndescription: global\n---\n",
        );
        mk(
            &home.join(".claude/skills"),
            "sans-nom",
            "---\ndescription: d\n---\n",
        );
        mk(
            &home.join(".codex/skills"),
            ".system",
            "---\nname: cache\n---\n",
        );
        mk(
            &proj.join(".claude/skills"),
            "a",
            "---\nname: alpha\ndescription: projet\n---\n",
        );
        let v = collect(Some(&home), Some(&proj));
        assert_eq!(v.len(), 2);
        let alpha = v.iter().find(|s| s.name == "alpha").unwrap();
        assert_eq!(
            (alpha.description.as_str(), alpha.source.as_str()),
            ("projet", "project")
        );
        assert!(
            v.iter()
                .any(|s| s.name == "sans-nom" && s.source == "global")
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
