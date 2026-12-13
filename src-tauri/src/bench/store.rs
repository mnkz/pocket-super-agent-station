//! Table `bench_results` : une ligne par exécution (tâche × CLI × variante × répétition).

use rusqlite::{Connection, params};
use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BenchResult {
    pub id: i64,
    pub run_id: i64,
    pub task_id: String,
    pub cli_id: String,
    pub variant: String,
    pub rep: u32,
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    /// Entrée + sortie + cache.
    pub tokens: i64,
    pub cost_usd: Option<f64>,
    pub duration_ms: i64,
    pub success: bool,
    /// Vérifications en échec, séparées par des retours à la ligne.
    pub detail: String,
    /// `cli` (sortie JSON), `log` (journaux), `none` ou `fake`.
    pub source: String,
    pub error: String,
    /// Modèle réellement utilisé (sortie JSON ou journaux), vide si inconnu.
    pub model: String,
    /// Lignes de code source ajoutées (diff git hors tests), suites externes.
    pub src_loc: Option<i64>,
    pub created_at: i64,
}

fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS bench_results (
            id INTEGER PRIMARY KEY,
            run_id INTEGER NOT NULL,
            task_id TEXT NOT NULL,
            cli_id TEXT NOT NULL,
            variant TEXT NOT NULL,
            rep INTEGER NOT NULL,
            input INTEGER NOT NULL,
            output INTEGER NOT NULL,
            cache_read INTEGER NOT NULL,
            cache_write INTEGER NOT NULL,
            cost_usd REAL,
            duration_ms INTEGER NOT NULL,
            success INTEGER NOT NULL,
            detail TEXT NOT NULL,
            source TEXT NOT NULL,
            error TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_bench_results_run ON bench_results(run_id);",
    )
    .map_err(db_err)?;
    // Migration : modèle utilisé, ajouté en M6.1 (anciennes lignes : inconnu).
    let has_model = conn
        .prepare("SELECT 1 FROM pragma_table_info('bench_results') WHERE name = 'model'")
        .and_then(|mut s| s.exists([]))
        .map_err(db_err)?;
    if !has_model {
        conn.execute(
            "ALTER TABLE bench_results ADD COLUMN model TEXT NOT NULL DEFAULT ''",
            [],
        )
        .map_err(db_err)?;
    }
    // Migration : lignes de code ajoutées (suites externes).
    let has_loc = conn
        .prepare("SELECT 1 FROM pragma_table_info('bench_results') WHERE name = 'src_loc'")
        .and_then(|mut s| s.exists([]))
        .map_err(db_err)?;
    if !has_loc {
        conn.execute("ALTER TABLE bench_results ADD COLUMN src_loc INTEGER", [])
            .map_err(db_err)?;
    }
    Ok(())
}

/// Enregistre une ligne et renvoie son identifiant.
pub fn insert(conn: &Connection, r: &BenchResult) -> Result<i64, String> {
    conn.execute(
        "INSERT INTO bench_results (run_id, task_id, cli_id, variant, rep, input, output,
            cache_read, cache_write, cost_usd, duration_ms, success, detail, source, error, created_at, model, src_loc)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
        params![
            r.run_id,
            r.task_id,
            r.cli_id,
            r.variant,
            r.rep,
            r.input,
            r.output,
            r.cache_read,
            r.cache_write,
            r.cost_usd,
            r.duration_ms,
            r.success,
            r.detail,
            r.source,
            r.error,
            r.created_at,
            r.model,
            r.src_loc
        ],
    )
    .map_err(db_err)?;
    Ok(conn.last_insert_rowid())
}

pub fn load(conn: &Connection, run_id: i64) -> Result<Vec<BenchResult>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, run_id, task_id, cli_id, variant, rep, input, output, cache_read,
                    cache_write, cost_usd, duration_ms, success, detail, source, error, created_at, model,
                    src_loc
             FROM bench_results WHERE run_id = ?1 ORDER BY id",
        )
        .map_err(db_err)?;
    stmt.query_map([run_id], |r| {
        let (input, output, cache_read, cache_write): (i64, i64, i64, i64) =
            (r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?);
        Ok(BenchResult {
            id: r.get(0)?,
            run_id: r.get(1)?,
            task_id: r.get(2)?,
            cli_id: r.get(3)?,
            variant: r.get(4)?,
            rep: r.get(5)?,
            input,
            output,
            cache_read,
            cache_write,
            tokens: input + output + cache_read + cache_write,
            cost_usd: r.get(10)?,
            duration_ms: r.get(11)?,
            success: r.get(12)?,
            detail: r.get(13)?,
            source: r.get(14)?,
            error: r.get(15)?,
            created_at: r.get(16)?,
            model: r.get(17)?,
            src_loc: r.get(18)?,
        })
    })
    .map_err(db_err)?
    .collect::<Result<_, _>>()
    .map_err(db_err)
}

/// Identifiants des runs, du plus récent au plus ancien.
pub fn run_ids(conn: &Connection) -> Result<Vec<i64>, String> {
    let mut stmt = conn
        .prepare("SELECT DISTINCT run_id FROM bench_results ORDER BY run_id DESC")
        .map_err(db_err)?;
    stmt.query_map([], |r| r.get(0))
        .map_err(db_err)?
        .collect::<Result<_, _>>()
        .map_err(db_err)
}

/// Supprime toutes les lignes d'un run ; renvoie leur nombre.
pub fn delete_run(conn: &Connection, run_id: i64) -> Result<usize, String> {
    conn.execute("DELETE FROM bench_results WHERE run_id = ?1", [run_id])
        .map_err(db_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn sample(run_id: i64, variant: &str, tokens: i64, ok: bool) -> BenchResult {
        BenchResult {
            id: 0,
            run_id,
            task_id: "fix-bug".into(),
            cli_id: "claude".into(),
            variant: variant.into(),
            rep: 1,
            input: tokens,
            output: 0,
            cache_read: 0,
            cache_write: 0,
            tokens,
            cost_usd: Some(0.1),
            duration_ms: 1000,
            success: ok,
            detail: String::new(),
            source: "cli".into(),
            error: String::new(),
            model: "claude-haiku".into(),
            src_loc: None,
            created_at: 5,
        }
    }

    #[test]
    fn suppression_d_un_run() {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        insert(&c, &sample(1, "baseline", 10, true)).unwrap();
        insert(&c, &sample(1, "optimized", 8, true)).unwrap();
        insert(&c, &sample(2, "baseline", 10, true)).unwrap();
        assert_eq!(delete_run(&c, 1).unwrap(), 2);
        assert_eq!(run_ids(&c).unwrap(), vec![2]);
        assert_eq!(delete_run(&c, 1).unwrap(), 0);
    }

    #[test]
    fn migration_ajoute_la_colonne_modele() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE bench_results (id INTEGER PRIMARY KEY, run_id INTEGER NOT NULL,
             task_id TEXT NOT NULL, cli_id TEXT NOT NULL, variant TEXT NOT NULL, rep INTEGER NOT NULL,
             input INTEGER NOT NULL, output INTEGER NOT NULL, cache_read INTEGER NOT NULL,
             cache_write INTEGER NOT NULL, cost_usd REAL, duration_ms INTEGER NOT NULL,
             success INTEGER NOT NULL, detail TEXT NOT NULL, source TEXT NOT NULL,
             error TEXT NOT NULL, created_at INTEGER NOT NULL);
             INSERT INTO bench_results VALUES (1, 9, 't', 'claude', 'baseline', 1, 5, 5, 0, 0,
             NULL, 10, 1, '', 'cli', '', 3);",
        )
        .unwrap();
        init(&c).unwrap();
        init(&c).unwrap();
        let rows = load(&c, 9).unwrap();
        assert_eq!((rows.len(), rows[0].model.as_str()), (1, ""));
    }

    #[test]
    fn aller_retour_et_liste_des_runs() {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        init(&c).unwrap();
        insert(&c, &sample(10, "baseline", 100, true)).unwrap();
        insert(&c, &sample(10, "optimized", 60, false)).unwrap();
        insert(&c, &sample(20, "baseline", 90, true)).unwrap();
        let rows = load(&c, 10).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].variant, "optimized");
        assert!(!rows[1].success && rows[0].success);
        assert_eq!(rows[0].tokens, 100);
        assert_eq!(rows[0].model, "claude-haiku");
        assert_eq!(run_ids(&c).unwrap(), vec![20, 10]);
    }
}
