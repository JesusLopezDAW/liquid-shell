//! Cuenta de Claude Code para el panel de Configuración.
//!
//! Solo se leen datos para mostrar (correo, nombre, plan y si hay sesión). Los tokens nunca
//! salen de aquí: se mira si existen y se descartan.

use std::path::PathBuf;

use serde_json::Value;

#[derive(Clone, Debug, Default)]
pub struct Cuenta {
    /// Hay un inicio de sesión de Claude Code que liquid-shell puede renovar.
    pub sesion: bool,
    pub email: String,
    pub nombre: String,
    pub organizacion: String,
    pub plan: Option<String>,
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default())
}

fn plan_txt(sub: &str, tier: &str) -> String {
    let base = match sub {
        "max" => "Max",
        "pro" => "Pro",
        "team" => "Team",
        "enterprise" => "Enterprise",
        "free" => "Gratis",
        other => other,
    };
    let mult = if tier.contains("20x") {
        " 20×"
    } else if tier.contains("5x") {
        " 5×"
    } else {
        ""
    };
    format!("{base}{mult}")
}

pub fn leer() -> Cuenta {
    let mut c = Cuenta::default();
    if let Some(o) = std::fs::read_to_string(home().join(".claude").join(".credentials.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get("claudeAiOauth").cloned())
    {
        c.sesion = o.get("refreshToken").and_then(|r| r.as_str()).is_some_and(|r| !r.is_empty());
        if let Some(sub) = o.get("subscriptionType").and_then(|s| s.as_str()) {
            c.plan = Some(plan_txt(sub, o.get("rateLimitTier").and_then(|t| t.as_str()).unwrap_or("")));
        }
    }
    if let Some(a) = std::fs::read_to_string(home().join(".claude.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get("oauthAccount").cloned())
    {
        let st = |k: &str| a.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        c.email = st("emailAddress");
        c.nombre = st("displayName");
        if c.nombre.is_empty() {
            c.nombre = st("fullName");
        }
        c.organizacion = st("organizationName");
    }
    c
}

/// Abre una terminal con `claude auth <orden>` (login o logout), sin permisos de administrador.
pub fn terminal(orden: &str) {
    crate::apps::launch_with("cmd.exe", &format!("/k claude auth {orden}"));
}
