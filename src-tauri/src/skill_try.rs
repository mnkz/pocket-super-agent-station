//! « Essayer » une skill : un agent (ou deux, pour comparer) dont le worktree
//! reçoit une copie de la skill de la bibliothèque, sans toucher au dépôt
//! principal ni à `~/.claude`.

use crate::agents::{self, Agent};
use crate::projects::Db;
use crate::skills_lib;
use rusqlite::{Connection, params};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::Manager;

/// CLI pour lesquelles une skill copiée dans `.claude/skills` est lue.
pub fn supports_cli(cli_id: Option<&str>) -> bool {
    cli_id == Some("claude")
}

/// Fait ignorer tout le dossier de la skill par git, sans état partagé : un
/// `.gitignore` commençant par `*` dans le dossier lui-même (il s'ignore aussi).
/// Un `.gitignore` déjà fourni par la skill est conservé, `*` en première ligne.
fn ignore_dir(dir: &Path) -> Result<(), String> {
    let path = dir.join(".gitignore");
    let body = match std::fs::read_to_string(&path) {
        Ok(old) => format!("*\n{old}"),
        Err(_) => "*\n".to_string(),
    };
    std::fs::write(&path, body).map_err(|e| format!("Exclusion git : {e}"))
}

/// Copie la skill (marqueur `.psas-skill` compris) dans le worktree et
/// l'ignore dans git : elle ne pollue jamais les changements de l'agent.
pub fn attach(
    lib: &Path,
    wt: &Path,
    now: i64,
    owner: &str,
    repo: &str,
    skill: &str,
) -> Result<PathBuf, String> {
    attach_with(lib, wt, now, owner, repo, skill, false)
}

/// Comme `attach`, avec la confirmation d'un risque élevé déjà donnée.
pub fn attach_with(
    lib: &Path,
    wt: &Path,
    now: i64,
    owner: &str,
    repo: &str,
    skill: &str,
    confirm_high: bool,
) -> Result<PathBuf, String> {
    let dest = skills_lib::activate_checked(lib, wt, now, owner, repo, skill, confirm_high)?.0;
    ignore_dir(&dest)?;
    Ok(dest)
}

/// Crée l'agent testé et, si `compare`, un agent témoin sans la skill ; les deux
/// forment un groupe Best-of-N (même écran de comparaison).
#[allow(clippy::too_many_arguments)]
pub fn try_skill(
    db: &Mutex<Connection>,
    worktrees_root: &Path,
    lib: &Path,
    now: i64,
    project_id: i64,
    name: &str,
    cli_id: Option<&str>,
    profile_id: Option<i64>,
    (owner, repo, skill): (&str, &str, &str),
    compare: bool,
) -> Result<Vec<Agent>, String> {
    if !supports_cli(cli_id) {
        return Err("Cette CLI ne lit pas les skills par agent".into());
    }
    let name = name.trim();
    let with_name = if compare {
        format!("{name} · avec {skill}")
    } else {
        name.to_string()
    };
    let mut created: Vec<Agent> = Vec::new();
    let mut group: Option<i64> = None;
    let result = (|| -> Result<(), String> {
        let tested = agents::create(
            db,
            worktrees_root,
            project_id,
            &with_name,
            cli_id,
            profile_id,
        )?;
        created.push(tested.clone());
        attach(
            lib,
            Path::new(&tested.worktree_path),
            now,
            owner,
            repo,
            skill,
        )?;
        if compare {
            let control = agents::create(
                db,
                worktrees_root,
                project_id,
                &format!("{name} · sans"),
                cli_id,
                profile_id,
            )?;
            created.push(control.clone());
            let conn = db.lock().map_err(|e| e.to_string())?;
            let g = crate::bestof::new_group(&conn, project_id, name)?;
            group = Some(g.id);
            for a in &created {
                conn.execute(
                    "UPDATE agents SET bestof_group = ?1 WHERE id = ?2",
                    params![g.id, a.id],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        for a in &created {
            let _ = agents::remove(db, a.id, true);
        }
        if let (Some(g), Ok(conn)) = (group, db.lock()) {
            let _ = conn.execute("DELETE FROM bestof_groups WHERE id = ?1", params![g]);
        }
        return Err(e);
    }
    Ok(created)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn skills_lib_try(
    app: tauri::AppHandle,
    project_id: i64,
    name: String,
    cli_id: Option<String>,
    profile_id: Option<i64>,
    owner: String,
    repo: String,
    skill: String,
    compare: bool,
) -> Result<Vec<Agent>, String> {
    let data = app.path().app_data_dir().map_err(|e| e.to_string())?;
    crate::blocking(move || {
        let db = app.state::<Db>();
        let agents = try_skill(
            &db.0,
            &data.join("worktrees"),
            &skills_lib::library_root(&data),
            skills_lib::now_secs(),
            project_id,
            &name,
            cli_id.as_deref(),
            profile_id,
            (&owner, &repo, &skill),
            compare,
        )?;
        Ok(agents)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git;
    use crate::git::test_util::temp_repo;
    use crate::projects;

    fn lib_with_skill(name: &str) -> PathBuf {
        let lib = std::env::temp_dir().join(format!("psas-try-lib-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        let dir = skills_lib::skill_dir(&lib, "o", "r", "demo");
        std::fs::create_dir_all(dir.join("scripts")).unwrap();
        std::fs::write(dir.join("SKILL.md"), "---\nname: demo\n---\nx").unwrap();
        std::fs::write(dir.join("scripts/a.sh"), "echo").unwrap();
        lib
    }

    #[test]
    fn copie_dans_le_worktree_exclue_de_git_et_rien_dans_le_depot() {
        let repo = temp_repo("try-attach");
        let lib = lib_with_skill("attach");
        let wt = std::env::temp_dir().join(format!("psas-try-wt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&wt);
        git::worktree_add(&repo, &wt, "psas/try", "HEAD").unwrap();
        let ex_path = repo.join(".git/info/exclude");
        let ex_before = std::fs::read_to_string(&ex_path).unwrap_or_default();
        let dest = attach(&lib, &wt, 1, "o", "r", "demo").unwrap();
        assert!(dest.join("SKILL.md").is_file());
        assert!(dest.join("scripts/a.sh").is_file());
        assert!(dest.join(skills_lib::MARKER).is_file());
        // Exclue : ni statut, ni fichier non suivi, ni commit.
        assert_eq!(git::run(&wt, &["status", "--porcelain"]).unwrap(), "");
        assert!(!git::commit_all(&wt, "x").unwrap());
        // Dépôt principal : aucune copie.
        assert!(!repo.join(".claude").exists());
        assert_eq!(git::run(&repo, &["status", "--porcelain"]).unwrap(), "");
        // État partagé intact.
        assert_eq!(
            std::fs::read_to_string(&ex_path).unwrap_or_default(),
            ex_before
        );
        // Idempotent après réactivation (le dossier est remplacé).
        attach(&lib, &wt, 2, "o", "r", "demo").unwrap();
        let gi = std::fs::read_to_string(dest.join(".gitignore")).unwrap();
        assert_eq!(gi, "*\n");
        assert_eq!(git::run(&wt, &["status", "--porcelain"]).unwrap(), "");
    }

    #[test]
    fn comparaison_cree_deux_agents_groupes_dont_un_seul_a_la_skill() {
        let repo = temp_repo("try-cmp");
        git::run(&repo, &["config", "user.name", "t"]).unwrap();
        let c = Connection::open_in_memory().unwrap();
        projects::init(&c).unwrap();
        agents::init(&c).unwrap();
        crate::station::init(&c).unwrap();
        crate::bestof::init(&c).unwrap();
        let p = projects::add(&c, &repo.to_string_lossy()).unwrap();
        let db = Mutex::new(c);
        let root = std::env::temp_dir().join(format!("psas-try-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let lib = lib_with_skill("cmp");
        let made = try_skill(
            &db,
            &root,
            &lib,
            1,
            p.id,
            "Tâche",
            Some("claude"),
            None,
            ("o", "r", "demo"),
            true,
        )
        .unwrap();
        assert_eq!(made.len(), 2);
        assert_eq!(made[0].name, "Tâche · avec demo");
        assert_eq!(made[1].name, "Tâche · sans");
        let has = |a: &Agent| {
            Path::new(&a.worktree_path)
                .join(".claude/skills/demo")
                .exists()
        };
        assert!(has(&made[0]) && !has(&made[1]));
        let conn = db.lock().unwrap();
        let groups = crate::bestof::list_groups(&conn, p.id).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].candidates, 2);
        assert!(!repo.join(".claude").exists());
        drop(conn);
        // CLI sans lecture des skills par agent : refusé.
        assert!(
            try_skill(
                &db,
                &root,
                &lib,
                1,
                p.id,
                "x",
                Some("codex"),
                None,
                ("o", "r", "demo"),
                false
            )
            .is_err()
        );
    }
}
