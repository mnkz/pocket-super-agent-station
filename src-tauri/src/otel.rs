//! Récepteur OTLP/HTTP local (JSON) pour le coût en direct (M6.2).
//!
//! Claude Code exporte ses métriques (`CLAUDE_CODE_ENABLE_TELEMETRY=1`,
//! exporteur `otlp`, protocole `http/json`) vers `POST /v1/metrics` du serveur
//! local de la station (le même `tiny_http` que le MCP, 127.0.0.1 seulement).
//! Seules les métriques sont activées : jamais les journaux ni les événements,
//! qui peuvent contenir les prompts (`OTEL_LOG_USER_PROMPTS` n'est jamais posé).
//!
//! Le flux OTLP ne sert qu'au « direct » : il n'est écrit nulle part. Les
//! journaux des CLI restent la source de vérité de l'historique, d'où l'absence
//! de double comptage (les budgets prennent la plus grande des deux mesures
//! d'un même agent, jamais leur somme).
//!
//! Rattachement à l'agent : l'attribut de ressource `psas.agent=<id>` posé par
//! `OTEL_RESOURCE_ATTRIBUTES` (repris sur chaque point de mesure) ; une fois
//! vu, le couple `session.id` vers agent est mémorisé pour les points qui n'ont
//! que `session.id`. Les métriques n'ont pas de dossier de travail : pas de
//! rattachement par cwd.

use crate::mcp::{HttpResp, McpState};
use crate::projects::Db;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;
use tauri::{Emitter, Manager};

pub const METRICS_PATH: &str = "/v1/metrics";
/// Attribut de ressource qui porte l'identifiant de l'agent.
pub const ATTR_AGENT: &str = "psas.agent";
const METRIC_COST: &str = "claude_code.cost.usage";
const METRIC_TOKENS: &str = "claude_code.token.usage";
/// Intervalle d'export des métriques (ms) : court pour un affichage vivant.
const EXPORT_INTERVAL_MS: u32 = 10_000;

// ---------------------------------------------------------------------------
// Décodage OTLP JSON

#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub metric: String,
    pub value: f64,
    /// Attributs de ressource puis du point (le point l'emporte).
    pub attrs: BTreeMap<String, String>,
    /// Vrai pour une somme cumulative (sinon delta ou jauge).
    pub cumulative: bool,
}

fn any_value(v: &Value) -> Option<String> {
    let o = v.as_object()?;
    for key in ["stringValue", "intValue", "doubleValue", "boolValue"] {
        if let Some(x) = o.get(key) {
            return match x {
                Value::String(s) => Some(s.clone()),
                other => Some(other.to_string()),
            };
        }
    }
    None
}

fn read_attrs(v: Option<&Value>, out: &mut BTreeMap<String, String>) {
    let Some(list) = v.and_then(Value::as_array) else {
        return;
    };
    for kv in list {
        if let (Some(k), Some(val)) = (
            kv.get("key").and_then(Value::as_str),
            kv.get("value").and_then(any_value),
        ) {
            out.insert(k.to_string(), val);
        }
    }
}

fn number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        // OTLP/JSON encode les entiers 64 bits en chaînes.
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

fn is_cumulative(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Number(n)) => n.as_i64() == Some(2),
        Some(Value::String(s)) => s == "2" || s.ends_with("CUMULATIVE"),
        _ => false,
    }
}

/// Points de somme et de jauge d'un corps `ExportMetricsServiceRequest`.
pub fn decode(body: &str) -> Result<Vec<Point>, String> {
    let root: Value = serde_json::from_str(body).map_err(|e| format!("JSON invalide : {e}"))?;
    let mut out = Vec::new();
    let resources = root
        .get("resourceMetrics")
        .and_then(Value::as_array)
        .ok_or("resourceMetrics absent")?;
    for rm in resources {
        let mut resource = BTreeMap::new();
        read_attrs(
            rm.get("resource").and_then(|r| r.get("attributes")),
            &mut resource,
        );
        let scopes = rm.get("scopeMetrics").and_then(Value::as_array);
        for sm in scopes.into_iter().flatten() {
            for m in sm
                .get("metrics")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(name) = m.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let Some(data) = m.get("sum").or_else(|| m.get("gauge")) else {
                    continue;
                };
                let cumulative = is_cumulative(data.get("aggregationTemporality"));
                for dp in data
                    .get("dataPoints")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let Some(value) =
                        number(dp.get("asDouble")).or_else(|| number(dp.get("asInt")))
                    else {
                        continue;
                    };
                    let mut attrs = resource.clone();
                    read_attrs(dp.get("attributes"), &mut attrs);
                    out.push(Point {
                        metric: name.to_string(),
                        value,
                        attrs,
                        cumulative,
                    });
                }
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// État en direct

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentLive {
    pub agent_id: i64,
    /// Coût cumulé depuis le démarrage de l'app (dollars).
    pub cost_usd: f64,
    /// Tokens cumulés depuis le démarrage (entrée, sortie, cache).
    pub tokens: i64,
    /// Dernière réception, millisecondes depuis l'epoch.
    pub updated_at: i64,
    /// Modèle réel vu dans l'attribut `model` des métriques, le plus récent.
    pub model: Option<String>,
}

#[derive(Default)]
struct Inner {
    agents: HashMap<i64, AgentLive>,
    /// Coût par (agent, jour local).
    days: HashMap<(i64, i64), f64>,
    /// `session.id` de Claude Code vers agent.
    sessions: HashMap<String, i64>,
    /// Dernière valeur d'une série cumulative.
    last: HashMap<String, f64>,
}

#[derive(Default)]
pub struct OtelState {
    inner: Mutex<Inner>,
}

impl OtelState {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Intègre des points ; renvoie les agents dont le direct a changé.
    /// `known` : agents existants (le reste est ignoré), `day` : jour local.
    pub fn ingest(&self, points: &[Point], now: i64, day: i64, known: &HashSet<i64>) -> Vec<i64> {
        let mut g = self.lock();
        let mut changed = Vec::new();
        for p in points {
            if p.metric != METRIC_COST && p.metric != METRIC_TOKENS {
                continue;
            }
            let session = p.attrs.get("session.id");
            let agent = p
                .attrs
                .get(ATTR_AGENT)
                .and_then(|a| a.trim().parse::<i64>().ok())
                .or_else(|| session.and_then(|s| g.sessions.get(s).copied()));
            let Some(agent) = agent.filter(|a| known.contains(a)) else {
                continue;
            };
            if let Some(s) = session {
                g.sessions.insert(s.clone(), agent);
            }
            let delta = if p.cumulative {
                let key = format!(
                    "{}|{agent}|{}",
                    p.metric,
                    p.attrs
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join(",")
                );
                let before = g.last.insert(key, p.value);
                match before {
                    Some(b) if p.value >= b => p.value - b,
                    // Première mesure ou compteur remis à zéro : la valeur entière.
                    _ => p.value,
                }
            } else {
                p.value
            };
            if delta <= 0.0 || !delta.is_finite() {
                continue;
            }
            let entry = g.agents.entry(agent).or_insert_with(|| AgentLive {
                agent_id: agent,
                ..AgentLive::default()
            });
            entry.updated_at = now;
            if let Some(m) = p
                .attrs
                .get("model")
                .map(|m| m.trim())
                .filter(|m| !m.is_empty())
            {
                entry.model = Some(m.to_string());
            }
            if p.metric == METRIC_COST {
                entry.cost_usd += delta;
                *g.days.entry((agent, day)).or_default() += delta;
            } else {
                entry.tokens += delta.round() as i64;
            }
            if !changed.contains(&agent) {
                changed.push(agent);
            }
        }
        // Garde aujourd'hui et la veille seulement.
        g.days.retain(|(_, d), _| *d >= day - 1);
        changed
    }

    pub fn all(&self) -> Vec<AgentLive> {
        let mut v: Vec<AgentLive> = self.lock().agents.values().cloned().collect();
        v.sort_by_key(|a| a.agent_id);
        v
    }

    pub fn totals(&self) -> HashMap<i64, f64> {
        self.lock()
            .agents
            .iter()
            .map(|(k, v)| (*k, v.cost_usd))
            .collect()
    }

    /// Coût du jour local par agent.
    pub fn day_costs(&self, day: i64) -> HashMap<i64, f64> {
        self.lock()
            .days
            .iter()
            .filter(|((_, d), _)| *d == day)
            .map(|((a, _), c)| (*a, *c))
            .collect()
    }

    pub fn forget_agent(&self, agent: i64) {
        let mut g = self.lock();
        g.agents.remove(&agent);
        g.days.retain(|(a, _), _| *a != agent);
        g.sessions.retain(|_, a| *a != agent);
    }
}

// ---------------------------------------------------------------------------
// Couche HTTP (pure)

fn reply(status: u16, body: &str) -> HttpResp {
    HttpResp {
        status,
        body: Some(body.to_string()),
    }
}

#[allow(clippy::too_many_arguments)]
/// Traite une requête OTLP ; renvoie la réponse et les agents modifiés.
pub fn handle(
    state: &OtelState,
    method: &str,
    path: &str,
    origin: Option<&str>,
    body: &str,
    now: i64,
    day: i64,
    known: &dyn Fn() -> HashSet<i64>,
) -> (HttpResp, Vec<i64>) {
    if path.split('?').next() != Some(METRICS_PATH) {
        return (reply(404, "{\"error\":\"Not found\"}"), Vec::new());
    }
    if !crate::mcp::origin_ok(origin) {
        return (
            reply(403, "{\"error\":\"Origin non autorisée\"}"),
            Vec::new(),
        );
    }
    if method != "POST" {
        return (reply(405, "{\"error\":\"POST uniquement\"}"), Vec::new());
    }
    match decode(body) {
        Ok(points) => {
            let changed = state.ingest(&points, now, day, &known());
            (reply(200, "{}"), changed)
        }
        Err(e) => (
            reply(400, &serde_json::json!({"error": e}).to_string()),
            Vec::new(),
        ),
    }
}

// ---------------------------------------------------------------------------
// Injection dans l'environnement des terminaux claude

/// Variables à poser pour qu'un `claude` exporte ses métriques (jamais les
/// journaux) vers le récepteur local. Source : documentation Claude Code,
/// « Monitoring usage » (OpenTelemetry).
pub fn build_env(port: u16, agent_id: i64) -> Vec<(String, String)> {
    let v = |k: &str, val: String| (k.to_string(), val);
    vec![
        v("CLAUDE_CODE_ENABLE_TELEMETRY", "1".into()),
        v("OTEL_METRICS_EXPORTER", "otlp".into()),
        // Explicite : aucun journal ni événement (ils peuvent porter les prompts).
        v("OTEL_LOGS_EXPORTER", "none".into()),
        v("OTEL_EXPORTER_OTLP_PROTOCOL", "http/json".into()),
        v(
            "OTEL_EXPORTER_OTLP_ENDPOINT",
            format!("http://127.0.0.1:{port}"),
        ),
        v(
            "OTEL_METRIC_EXPORT_INTERVAL",
            EXPORT_INTERVAL_MS.to_string(),
        ),
        v(
            "OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE",
            "delta".into(),
        ),
        v(
            "OTEL_RESOURCE_ATTRIBUTES",
            format!("{ATTR_AGENT}={agent_id}"),
        ),
    ]
}

/// Variables d'un agent, vides si l'injection est désactivée ou le serveur
/// local indisponible.
pub fn env_for(app: &tauri::AppHandle, agent_id: i64) -> Vec<(String, String)> {
    let enabled = {
        let db = app.state::<Db>();
        db.0.lock()
            .ok()
            .and_then(|c| crate::settings::load(&c).ok())
            .is_none_or(|s| s.telemetry.inject_otel)
    };
    if !enabled {
        return Vec::new();
    }
    match app.state::<McpState>().port() {
        Some(port) => build_env(port, agent_id),
        None => Vec::new(),
    }
}

/// Appelé par le serveur local pour tout chemin `/v1/…`.
pub fn serve(
    app: &tauri::AppHandle,
    method: &str,
    path: &str,
    origin: Option<&str>,
    body: &str,
) -> HttpResp {
    let now = crate::usage::ingest::now_ms();
    let day = crate::budget::day_index(now);
    let known = || {
        let db = app.state::<Db>();
        let Ok(conn) = db.0.lock() else {
            return HashSet::new();
        };
        let Ok(mut stmt) = conn.prepare("SELECT id FROM agents") else {
            return HashSet::new();
        };
        stmt.query_map([], |r| r.get::<_, i64>(0))
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default()
    };
    let (resp, changed) = handle(
        &app.state::<OtelState>(),
        method,
        path,
        origin,
        body,
        now,
        day,
        &known,
    );
    if !changed.is_empty() {
        let live = app.state::<OtelState>().all();
        let _ = app.emit("live-changed", live);
        let app = app.clone();
        std::thread::spawn(move || crate::budget::check(&app));
    }
    resp
}

#[tauri::command]
pub fn live_costs(state: tauri::State<OtelState>) -> Vec<AgentLive> {
    state.all()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(agent: Option<&str>, session: &str, cost: f64, temporality: u8) -> String {
        let mut resource = vec![serde_json::json!({"key": "service.name",
            "value": {"stringValue": "claude-code"}})];
        if let Some(a) = agent {
            resource.push(serde_json::json!({"key": "psas.agent", "value": {"stringValue": a}}));
        }
        serde_json::json!({"resourceMetrics": [{
            "resource": {"attributes": resource},
            "scopeMetrics": [{"scope": {"name": "com.anthropic.claude_code"}, "metrics": [
                {"name": "claude_code.cost.usage", "unit": "USD",
                 "sum": {"aggregationTemporality": temporality, "isMonotonic": true,
                   "dataPoints": [{"asDouble": cost, "timeUnixNano": "1700000000000000000",
                     "attributes": [
                       {"key": "session.id", "value": {"stringValue": session}},
                       {"key": "model", "value": {"stringValue": "claude-sonnet-5"}}]}]}},
                {"name": "claude_code.token.usage", "unit": "tokens",
                 "sum": {"aggregationTemporality": temporality, "isMonotonic": true,
                   "dataPoints": [
                     {"asInt": "1200", "attributes": [
                       {"key": "session.id", "value": {"stringValue": session}},
                       {"key": "type", "value": {"stringValue": "input"}}]},
                     {"asInt": 300, "attributes": [
                       {"key": "session.id", "value": {"stringValue": session}},
                       {"key": "type", "value": {"stringValue": "output"}}]}]}},
                {"name": "claude_code.session.count", "sum": {"dataPoints": [{"asInt": "1"}]}}
            ]}]
        }]})
        .to_string()
    }

    fn known(ids: &[i64]) -> HashSet<i64> {
        ids.iter().copied().collect()
    }

    #[test]
    fn decode_d_un_payload_otlp_json() {
        let pts = decode(&payload(Some("7"), "s1", 0.25, 1)).unwrap();
        assert_eq!(pts.len(), 4);
        let cost = &pts[0];
        assert_eq!(cost.metric, "claude_code.cost.usage");
        assert_eq!(cost.value, 0.25);
        assert!(!cost.cumulative);
        // Attributs de ressource et de point fusionnés.
        assert_eq!(cost.attrs.get("psas.agent").map(String::as_str), Some("7"));
        assert_eq!(cost.attrs.get("session.id").map(String::as_str), Some("s1"));
        assert_eq!(
            cost.attrs.get("model").map(String::as_str),
            Some("claude-sonnet-5")
        );
        // Entier en chaîne et entier en nombre.
        assert_eq!(pts[1].value, 1200.0);
        assert_eq!(pts[2].value, 300.0);
        assert!(decode("pas du json").is_err());
        assert!(decode("{}").is_err());
    }

    #[test]
    fn rattachement_a_l_agent_et_cumul_des_deltas() {
        let st = OtelState::default();
        let k = known(&[7]);
        let ch = st.ingest(
            &decode(&payload(Some("7"), "s1", 0.25, 1)).unwrap(),
            1000,
            5,
            &k,
        );
        assert_eq!(ch, vec![7]);
        st.ingest(
            &decode(&payload(Some("7"), "s1", 0.5, 1)).unwrap(),
            2000,
            5,
            &k,
        );
        let live = st.all();
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].agent_id, 7);
        assert!((live[0].cost_usd - 0.75).abs() < 1e-9);
        assert_eq!(live[0].tokens, 3000);
        assert_eq!(live[0].updated_at, 2000);
        assert!((st.day_costs(5)[&7] - 0.75).abs() < 1e-9);
        assert!(st.day_costs(6).is_empty());
        // session.id seul : retrouvé par la correspondance mémorisée.
        st.ingest(&decode(&payload(None, "s1", 0.25, 1)).unwrap(), 3000, 5, &k);
        assert!((st.totals()[&7] - 1.0).abs() < 1e-9);
        // Session inconnue sans attribut : ignorée.
        let none = st.ingest(
            &decode(&payload(None, "autre", 9.0, 1)).unwrap(),
            4000,
            5,
            &k,
        );
        assert!(none.is_empty());
        // Agent inexistant : ignoré.
        let ghost = st.ingest(
            &decode(&payload(Some("99"), "s9", 9.0, 1)).unwrap(),
            4000,
            5,
            &k,
        );
        assert!(ghost.is_empty());
        assert!((st.totals()[&7] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn somme_cumulative_convertie_en_deltas() {
        let st = OtelState::default();
        let k = known(&[3]);
        for (cost, now) in [(0.2, 1), (0.5, 2), (0.5, 3)] {
            st.ingest(
                &decode(&payload(Some("3"), "s", cost, 2)).unwrap(),
                now,
                1,
                &k,
            );
        }
        assert!((st.totals()[&3] - 0.5).abs() < 1e-9);
        // Remise à zéro du compteur : la nouvelle valeur s'ajoute.
        st.ingest(&decode(&payload(Some("3"), "s", 0.1, 2)).unwrap(), 4, 1, &k);
        assert!((st.totals()[&3] - 0.6).abs() < 1e-9);
    }

    #[test]
    fn couche_http() {
        let st = OtelState::default();
        let body = payload(Some("1"), "s", 1.0, 1);
        let ids = || known(&[1]);
        let go = |m: &str, p: &str, o: Option<&str>, b: &str| handle(&st, m, p, o, b, 1, 1, &ids);
        assert_eq!(go("POST", "/v1/metrics", None, &body).0.status, 200);
        assert_eq!(go("POST", "/v1/logs", None, &body).0.status, 404);
        assert_eq!(go("GET", "/v1/metrics", None, "").0.status, 405);
        assert_eq!(
            go("POST", "/v1/metrics", Some("https://evil.example"), &body)
                .0
                .status,
            403
        );
        assert_eq!(go("POST", "/v1/metrics", None, "{").0.status, 400);
        assert_eq!(
            go("POST", "/v1/metrics", Some("http://localhost:1420"), &body)
                .0
                .status,
            200
        );
    }

    #[test]
    fn variables_injectees_sans_journaux() {
        let env = build_env(4242, 12);
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("CLAUDE_CODE_ENABLE_TELEMETRY"), Some("1"));
        assert_eq!(get("OTEL_METRICS_EXPORTER"), Some("otlp"));
        assert_eq!(get("OTEL_LOGS_EXPORTER"), Some("none"));
        assert_eq!(get("OTEL_EXPORTER_OTLP_PROTOCOL"), Some("http/json"));
        assert_eq!(
            get("OTEL_EXPORTER_OTLP_ENDPOINT"),
            Some("http://127.0.0.1:4242")
        );
        assert_eq!(get("OTEL_METRIC_EXPORT_INTERVAL"), Some("10000"));
        assert_eq!(get("OTEL_RESOURCE_ATTRIBUTES"), Some("psas.agent=12"));
        // Rien qui n'active les prompts, les détails d'outils ou les corps d'API.
        assert!(env.iter().all(|(n, _)| !n.starts_with("OTEL_LOG_")));
    }
}
