//! # Crate Tab
//!
//! Die Getränkekasse für euren Verein – geschrieben in Rust 🦀
//!
//! Überblick über die Module:
//!
//! | Modul        | Aufgabe                                                   |
//! |--------------|-----------------------------------------------------------|
//! | [`config`]   | Einstellungen aus Umgebungsvariablen                      |
//! | [`db`]       | SQLite-Verbindung, Migrationen, Backup, Zeitstempel       |
//! | [`money`]    | Beträge in Cent einlesen und formatieren                  |
//! | [`ledger`]   | Buchungslogik: Kauf, Aufladung, Korrektur, Storno         |
//! | [`users`]    | Mitglieder und PINs                                       |
//! | [`articles`] | Artikel, Übersetzungen, Barcodes, Bilder                  |
//! | [`admins`]   | Admin-Zugänge                                             |
//! | [`sessions`] | Anmeldesitzungen (Cookies)                                |
//! | [`oidc`]     | Admin-Anmeldung über OpenID Connect (Keycloak)            |
//! | [`password`] | argon2-Hashing                                            |
//! | [`i18n`]     | Übersetzungen (Fluent) und sprachabhängige Formate        |
//! | [`assets`]   | eingebettete statische Dateien                            |
//! | [`web`]      | HTTP-Routen und Seiten                                    |
//! | [`seed`]     | Demo-Daten                                                |
//! | [`settings`] | im Admin-Bereich änderbare Einstellungen                  |
//! | [`fnordcredit`] | Import aus dem alten fnordcredit (RethinkDB-Export)    |
//! | [`lxc`]      | Skripte und systemd-Units des Proxmox-LXC-Containers      |

pub mod admins;
pub mod articles;
pub mod assets;
pub mod config;
pub mod db;
pub mod fnordcredit;
pub mod i18n;
pub mod ledger;
#[cfg(unix)]
pub mod lxc;
pub mod money;
pub mod oidc;
pub mod password;
pub mod seed;
pub mod sessions;
pub mod settings;
pub mod users;
pub mod web;

use std::sync::Arc;

/// Baut den Anwendungszustand: Datenbank öffnen, Sprachen laden, Admin anlegen.
pub async fn build_state(config: config::Config) -> anyhow::Result<web::AppState> {
    let pool = db::connect(&config.database_path).await?;
    state_with_pool(config, pool).await
}

/// Wie [`build_state`], aber mit einer vorhandenen Datenbankverbindung (für Tests).
pub async fn state_with_pool(
    config: config::Config,
    pool: sqlx::SqlitePool,
) -> anyhow::Result<web::AppState> {
    let locales = i18n::Locales::load(
        &config.default_language,
        &config.currency_symbol,
        config.timezone,
        config.locales_dir.as_deref(),
    )?;
    for problem in locales.check_completeness() {
        tracing::warn!("Übersetzung unvollständig: {problem}");
    }
    admins::ensure_initial_admin(&pool, config.admin_initial_password.as_deref()).await?;
    if config.seed_demo {
        seed::seed_if_empty(&pool).await?;
    }
    let settings = settings::load(&pool, &config).await?;
    if !locales.is_available(&settings.default_language) {
        tracing::warn!(
            "Gespeicherte Standardsprache „{}“ gibt es nicht, es gilt „{}“",
            settings.default_language,
            config.default_language
        );
    }
    let oidc = match &config.oidc {
        Some(c) => {
            tracing::info!("Admin-Anmeldung über OIDC aktiv ({})", c.issuer);
            Some(Arc::new(oidc::Oidc::new(c.clone())?))
        }
        None => None,
    };
    Ok(web::AppState {
        pool,
        oidc,
        config: Arc::new(config),
        locales: Arc::new(locales),
        settings: Arc::new(std::sync::RwLock::new(settings)),
        pending_import: Default::default(),
    })
}
