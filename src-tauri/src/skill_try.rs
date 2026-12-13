//! « Essayer » une skill : un agent (ou deux, pour comparer) dont le worktree
//! reçoit une copie de la skill de la bibliothèque, sans toucher au dépôt
//! principal ni à `~/.claude`.

use crate::agents::{self, Agent};
use crate::git;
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

/// Ajoute `pattern` à `info/exclude` du dépôt (partagé par les worktrees :
/// git n'en lit pas d'autre), sans doublon.
fn exclude(wt: &Path, pattern: &str) -> Result<(), String> {
    let rel = git::run(wt, &["rev-parse", "--git-path", "info/exclude"])?;
    let rel = PathBuf::from(rel.trim());
    let path = if rel.is_absolute() { rel } else { wt.join(rel) };
    let before = std::fs::read_to_string(&path).unwrap_or_default();
    if before.lines().any(|l| l.trim() == pattern) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Exclusion git : {e}"))?;
    }
    let sep = if before.is_empty() || before.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    std::fs::write(&path, format!("{before}{sep}{pattern}\n"))
        .map_err(|e| format!("Exclusion git : {e}"))
}

/// Copie la skill (marqueur `.psas-skill` compris) dans le worktree et
/// l'exclut du suivi git : elle ne pollue jamais les changements de l'agent.
pub fn attach(
    lib: &Path,
    wt: &Path,
    now: i64,
    owner: &str,
    repo: &str,
    skill: &str,
) -> Result<PathBuf, String> {
    let dest = skills_lib::activate_checked(lib, wt, now, owner, repo, skill, false)?.0;
    exclude(wt, &format!("/.claude/skills/{skill}/"))?;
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
        // Idempotent : pas de doublon dans l'exclusion.
        attach(&lib, &wt, 2, "o", "r", "demo").unwrap();
        let ex = std::fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
        assert_eq!(ex.matches("/.claude/skills/demo/").count(), 1);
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
