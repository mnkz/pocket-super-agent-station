//! Comparaison de chemins robuste (Windows : casse, séparateurs, préfixe `\\?\`).

use crate::usage::Owner;

/// Forme canonique : sans `\\?\`, séparateurs `/`, sans `/` final, minuscules si `ci`.
pub fn normalize_with(p: &str, ci: bool) -> String {
    let mut s = p.trim().replace('\\', "/");
    if let Some(r) = s.strip_prefix("//?/UNC/") {
        s = format!("//{r}");
    } else if let Some(r) = s.strip_prefix("//?/") {
        s = r.to_string();
    }
    while s.len() > 1 && s.ends_with('/') && !s.ends_with(":/") {
        s.pop();
    }
    if ci { s.to_lowercase() } else { s }
}

/// `path` est `base` ou se trouve en dessous (valeurs déjà normalisées).
pub fn is_under(path: &str, base: &str) -> bool {
    if base.is_empty() {
        return false;
    }
    if path == base {
        return true;
    }
    let b = base.trim_end_matches('/');
    path.len() > b.len() && path.starts_with(b) && path.as_bytes()[b.len()] == b'/'
}

/// Rattache un `cwd` à un agent (worktree) puis à un projet.
pub struct Resolver {
    ci: bool,
    /// (worktree normalisé, id agent, id projet)
    agents: Vec<(String, i64, i64)>,
    /// (chemin normalisé, id projet)
    projects: Vec<(String, i64)>,
}

impl Resolver {
    pub fn new(
        ci: bool,
        agents: impl IntoIterator<Item = (String, i64, i64)>,
        projects: impl IntoIterator<Item = (String, i64)>,
    ) -> Self {
        Self {
            ci,
            agents: agents
                .into_iter()
                .map(|(p, a, pr)| (normalize_with(&p, ci), a, pr))
                .collect(),
            projects: projects
                .into_iter()
                .map(|(p, id)| (normalize_with(&p, ci), id))
                .collect(),
        }
    }

    pub fn load(conn: &rusqlite::Connection) -> Result<Self, String> {
        let e = |e: rusqlite::Error| format!("Base de données : {e}");
        let agents = conn
            .prepare("SELECT worktree_path, id, project_id FROM agents")
            .map_err(e)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(e)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(e)?;
        let projects = conn
            .prepare("SELECT path, id FROM projects")
            .map_err(e)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(e)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(e)?;
        Ok(Self::new(cfg!(windows), agents, projects))
    }

    /// Agent d'abord (worktree le plus profond), sinon projet.
    pub fn owner(&self, cwd: &str) -> Owner {
        let c = normalize_with(cwd, self.ci);
        let agent = self
            .agents
            .iter()
            .filter(|(p, _, _)| is_under(&c, p))
            .max_by_key(|(p, _, _)| p.len());
        if let Some((_, a, pr)) = agent {
            return Owner {
                agent_id: Some(*a),
                project_id: Some(*pr),
            };
        }
        let project = self
            .projects
            .iter()
            .filter(|(p, _)| is_under(&c, p))
            .max_by_key(|(p, _)| p.len());
        Owner {
            agent_id: None,
            project_id: project.map(|(_, id)| *id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalisation() {
        assert_eq!(
            normalize_with(r"\\?\D:\Projets\App\", true),
            "d:/projets/app"
        );
        assert_eq!(normalize_with(r"C:\", true), "c:/");
        assert_eq!(normalize_with(r"\\?\UNC\srv\Share", true), "//srv/share");
        assert_eq!(normalize_with("/Home/X/", false), "/Home/X");
    }

    #[test]
    fn dessous() {
        assert!(is_under("d:/p/app/src", "d:/p/app"));
        assert!(is_under("d:/p/app", "d:/p/app"));
        assert!(!is_under("d:/p/app2", "d:/p/app"));
        assert!(!is_under("d:/p", "d:/p/app"));
    }

    #[test]
    fn rattachement() {
        let r = Resolver::new(
            true,
            [(r"C:\Data\worktrees\p\fix-1".to_string(), 7, 1)],
            [
                (r"D:\Projets\App".to_string(), 1),
                ("D:/Projets".to_string(), 2),
            ],
        );
        let a = r.owner(r"\\?\c:\data\WORKTREES\p\fix-1\src");
        assert_eq!((a.agent_id, a.project_id), (Some(7), Some(1)));
        let p = r.owner("d:/projets/app/sub");
        assert_eq!((p.agent_id, p.project_id), (None, Some(1)));
        let q = r.owner("D:/projets/autre");
        assert_eq!((q.agent_id, q.project_id), (None, Some(2)));
        let n = r.owner("E:/ailleurs");
        assert_eq!((n.agent_id, n.project_id), (None, None));
    }
}
