//! Konfiguration über Umgebungsvariablen.
//!
//! Alle Variablen beginnen mit `CRATETAB_`. Eine vollständige Liste mit
//! Erklärungen steht in der README.

use std::{net::SocketAddr, path::PathBuf};

use anyhow::{Context, Result, bail};
use chrono_tz::Tz;

use crate::money::parse_cents;

#[derive(Debug, Clone)]
pub struct Config {
    /// Name des Vereins, wird neben „Crate Tab“ angezeigt
    pub club_name: String,
    /// Währungssymbol, z. B. „€“
    pub currency_symbol: String,
    /// Tiefster erlaubter Kontostand in Cent (z. B. -1000 = bis -10 € Schulden)
    pub min_balance_cents: i64,
    /// Sprache, wenn weder Cookie noch Browser etwas Passendes liefern
    pub default_language: String,
    /// Passwort für den ersten Admin-Zugang (nur beim allerersten Start benutzt)
    pub admin_initial_password: Option<String>,
    /// Pfad zur SQLite-Datei
    pub database_path: PathBuf,
    /// Adresse, auf der der Server lauscht
    pub listen: SocketAddr,
    /// Dürfen sich neue Benutzer am Kiosk selbst anlegen?
    pub self_registration: bool,
    /// Nach so vielen Sekunden ohne Eingabe springt der Kiosk zur Startseite
    pub idle_timeout_secs: u64,
    /// So lange (Sekunden) kann die letzte Buchung am Kiosk rückgängig gemacht werden
    pub undo_window_secs: i64,
    /// Höchstbetrag einer einzelnen Aufladung am Kiosk in Cent
    pub max_deposit_cents: i64,
    /// Höchster Kontostand nach einer Aufladung in Cent (`None` = keine Grenze)
    pub max_balance_cents: Option<i64>,
    /// Schnellwahl-Beträge für die Aufladung in Cent
    pub deposit_presets_cents: Vec<i64>,
    /// Zeitzone für die Anzeige von Zeitstempeln
    pub timezone: Tz,
    /// Optionales Verzeichnis mit zusätzlichen/überschreibenden .ftl-Dateien
    pub locales_dir: Option<PathBuf>,
    /// Beim Start Demo-Daten anlegen, wenn die Datenbank leer ist
    pub seed_demo: bool,
    /// Maximale Größe eines Artikelbildes in Bytes
    pub max_image_bytes: usize,
    /// Admin-Anmeldung über OpenID Connect (z. B. Keycloak), wenn konfiguriert
    pub oidc: Option<OidcConfig>,
    /// Seiten, die den Kiosk in einem iframe einbetten dürfen (z. B. Home Assistant).
    /// Leer = Einbetten verboten.
    pub frame_ancestors: Vec<String>,
}

/// Zugangsdaten für den OIDC-Anbieter.
#[derive(Clone)]
pub struct OidcConfig {
    /// Issuer, bei Keycloak `https://<host>/realms/<realm>`
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    /// Öffentliche Adresse von Crate Tab, z. B. `https://kasse.example.org`
    /// (daraus wird die Redirect-URI `<url>/admin/oidc/callback`)
    pub public_url: String,
    /// Name des Anbieters auf dem Login-Button
    pub name: String,
    /// Zusätzliches CA-Zertifikat (PEM), falls der Anbieter ein eigenes Zertifikat hat
    pub ca_file: Option<PathBuf>,
}

impl std::fmt::Debug for OidcConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OidcConfig")
            .field("issuer", &self.issuer)
            .field("client_id", &self.client_id)
            .field("client_secret", &"***")
            .field("public_url", &self.public_url)
            .field("name", &self.name)
            .field("ca_file", &self.ca_file)
            .finish()
    }
}

impl OidcConfig {
    pub fn redirect_url(&self) -> String {
        format!("{}/admin/oidc/callback", self.public_url)
    }

    pub fn post_logout_url(&self) -> String {
        format!("{}/admin/login", self.public_url)
    }

    /// Liest `CRATETAB_OIDC_*`; `None`, wenn kein Issuer gesetzt ist.
    fn from_env() -> Result<Option<Self>> {
        let Some(issuer) = var("CRATETAB_OIDC_ISSUER") else {
            return Ok(None);
        };
        let required = |name: &str| {
            var(name).with_context(|| {
                format!("{name} fehlt (nötig, weil CRATETAB_OIDC_ISSUER gesetzt ist)")
            })
        };
        let client_secret = match var("CRATETAB_OIDC_CLIENT_SECRET_FILE") {
            Some(path) => std::fs::read_to_string(&path)
                .with_context(|| format!("CRATETAB_OIDC_CLIENT_SECRET_FILE: {path}"))?
                .trim()
                .to_string(),
            None => required("CRATETAB_OIDC_CLIENT_SECRET")?,
        };
        let public_url = required("CRATETAB_PUBLIC_URL")?;
        if !(public_url.starts_with("https://") || public_url.starts_with("http://")) {
            bail!("CRATETAB_PUBLIC_URL: „{public_url}“ muss mit https:// (oder http://) beginnen");
        }
        Ok(Some(Self {
            issuer: issuer.trim_end_matches('/').to_string(),
            client_id: required("CRATETAB_OIDC_CLIENT_ID")?,
            client_secret,
            public_url: public_url.trim_end_matches('/').to_string(),
            name: var("CRATETAB_OIDC_NAME").unwrap_or_else(|| "Keycloak".into()),
            ca_file: var("CRATETAB_OIDC_CA_FILE").map(PathBuf::from),
        }))
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            club_name: "Mein Verein e. V.".into(),
            currency_symbol: "€".into(),
            min_balance_cents: -1000,
            default_language: "de".into(),
            admin_initial_password: None,
            database_path: PathBuf::from("data/cratetab.db"),
            listen: SocketAddr::from(([0, 0, 0, 0], 8080)),
            self_registration: true,
            idle_timeout_secs: 60,
            undo_window_secs: 60,
            max_deposit_cents: 10_000,
            max_balance_cents: None,
            deposit_presets_cents: vec![500, 1000, 2000],
            timezone: chrono_tz::Europe::Berlin,
            locales_dir: None,
            seed_demo: false,
            max_image_bytes: 2 * 1024 * 1024,
            oidc: None,
            frame_ancestors: Vec::new(),
        }
    }
}

/// Liest eine Umgebungsvariable; leere Werte zählen als „nicht gesetzt“.
fn var(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn parse_bool(name: &str, value: &str) -> Result<bool> {
    match value.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "ja" | "on" => Ok(true),
        "0" | "false" | "no" | "nein" | "off" => Ok(false),
        _ => bail!("{name}: „{value}“ ist kein Wahrheitswert (true/false)"),
    }
}

fn parse_amount(name: &str, value: &str) -> Result<i64> {
    parse_cents(value).map_err(|e| anyhow::anyhow!("{name}: „{value}“: {e}"))
}

/// Liest `CRATETAB_FRAME_ANCESTORS`: Adressen wie `https://ha.example.org`
/// oder `http://192.168.1.10:8123`, getrennt durch Leerzeichen oder Komma.
pub fn parse_frame_ancestors(value: &str) -> Result<Vec<String>> {
    value
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(|s| {
            let s = s.trim_end_matches('/');
            let rest = s
                .strip_prefix("https://")
                .or_else(|| s.strip_prefix("http://"));
            match rest {
                Some(host)
                    if !host.is_empty()
                        && host
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || ".-:*[]".contains(c)) =>
                {
                    Ok(s.to_string())
                }
                _ => bail!(
                    "CRATETAB_FRAME_ANCESTORS: „{s}“ ist keine Adresse wie https://ha.example.org"
                ),
            }
        })
        .collect()
}

impl Config {
    /// Baut die Konfiguration aus den Umgebungsvariablen; nicht gesetzte Werte
    /// bekommen die Vorgaben aus [`Config::default`].
    pub fn from_env() -> Result<Self> {
        let mut c = Config::default();

        if let Some(v) = var("CRATETAB_FRAME_ANCESTORS") {
            c.frame_ancestors = parse_frame_ancestors(&v)?;
        }
        if let Some(v) = var("CRATETAB_CLUB_NAME") {
            c.club_name = v;
        }
        if let Some(v) = var("CRATETAB_CURRENCY") {
            c.currency_symbol = v;
        }
        if let Some(v) = var("CRATETAB_MIN_BALANCE") {
            c.min_balance_cents = parse_amount("CRATETAB_MIN_BALANCE", &v)?;
            if c.min_balance_cents > 0 {
                bail!("CRATETAB_MIN_BALANCE darf nicht positiv sein (z. B. -10 oder 0)");
            }
        }
        if let Some(v) = var("CRATETAB_DEFAULT_LANGUAGE") {
            c.default_language = v.to_ascii_lowercase();
        }
        c.admin_initial_password = var("CRATETAB_ADMIN_PASSWORD");
        if let Some(v) = var("CRATETAB_DATABASE") {
            c.database_path = PathBuf::from(v);
        }
        if let Some(v) = var("CRATETAB_LISTEN") {
            c.listen = v.parse().with_context(|| {
                format!("CRATETAB_LISTEN: „{v}“ ist keine Adresse wie 0.0.0.0:8080")
            })?;
        }
        if let Some(v) = var("CRATETAB_SELF_REGISTRATION") {
            c.self_registration = parse_bool("CRATETAB_SELF_REGISTRATION", &v)?;
        }
        if let Some(v) = var("CRATETAB_IDLE_TIMEOUT") {
            c.idle_timeout_secs = v
                .parse()
                .context("CRATETAB_IDLE_TIMEOUT: Sekunden als Zahl")?;
        }
        if let Some(v) = var("CRATETAB_UNDO_WINDOW") {
            c.undo_window_secs = v
                .parse()
                .context("CRATETAB_UNDO_WINDOW: Sekunden als Zahl")?;
        }
        if let Some(v) = var("CRATETAB_MAX_DEPOSIT") {
            c.max_deposit_cents = parse_amount("CRATETAB_MAX_DEPOSIT", &v)?;
        }
        if let Some(v) = var("CRATETAB_MAX_BALANCE") {
            let max = parse_amount("CRATETAB_MAX_BALANCE", &v)?;
            if max <= 0 {
                bail!("CRATETAB_MAX_BALANCE muss positiv sein (oder leer für keine Grenze)");
            }
            c.max_balance_cents = Some(max);
        }
        if let Some(v) = var("CRATETAB_DEPOSIT_PRESETS") {
            c.deposit_presets_cents = v
                .split([';', ' '])
                .filter(|s| !s.is_empty())
                .map(|s| parse_amount("CRATETAB_DEPOSIT_PRESETS", s))
                .collect::<Result<_>>()?;
        }
        if let Some(v) = var("CRATETAB_TIMEZONE") {
            c.timezone = v
                .parse()
                .map_err(|_| anyhow::anyhow!("CRATETAB_TIMEZONE: unbekannte Zeitzone „{v}“"))?;
        }
        c.locales_dir = var("CRATETAB_LOCALES_DIR").map(PathBuf::from);
        if let Some(v) = var("CRATETAB_SEED_DEMO") {
            c.seed_demo = parse_bool("CRATETAB_SEED_DEMO", &v)?;
        }
        if let Some(v) = var("CRATETAB_MAX_IMAGE_KB") {
            let kb: usize = v
                .parse()
                .context("CRATETAB_MAX_IMAGE_KB: Zahl in Kilobyte")?;
            c.max_image_bytes = kb * 1024;
        }
        c.oidc = OidcConfig::from_env()?;

        Ok(c)
    }
}
