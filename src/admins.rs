//! Admin-Zugänge.

use sqlx::SqlitePool;

use crate::{db, password};

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Admin {
    pub id: i64,
    pub username: String,
    pub active: bool,
    pub created_at: String,
    /// Mit einem Konto beim OIDC-Anbieter verknüpft
    pub oidc: bool,
    /// Hat ein lokales Passwort (Admins, die nur per OIDC angelegt wurden, nicht)
    pub has_password: bool,
}

/// `SELECT … FROM admins <rest>` mit allen Spalten für [`Admin`]
macro_rules! select_admins {
    ($rest:literal) => {
        concat!(
            "SELECT id, username, active, created_at, oidc_subject IS NOT NULL AS oidc, ",
            "password_hash != '!' AS has_password FROM admins ",
            $rest
        )
    };
}

/// Platzhalter in `password_hash` für Admins ohne lokales Passwort. Ist kein
/// gültiger Hash, [`password::verify`] schlägt damit immer fehl.
pub const NO_PASSWORD: &str = "!";

/// Ergebnis einer Anmeldung über OIDC.
#[derive(Debug)]
pub enum OidcLogin {
    /// Freigeschaltet, Anmeldung erfolgreich
    Ok(Admin),
    /// Erste Anmeldung: Zugang wurde angelegt und muss von einem Admin
    /// freigeschaltet werden
    Requested,
    /// Zugang existiert, ist aber (noch) nicht freigeschaltet
    Inactive,
    /// Der Benutzername gehört zu einem anderen Konto beim Anbieter
    SubjectMismatch,
}

/// Mindestlänge für Admin-Passwörter.
pub const MIN_PASSWORD_LEN: usize = 8;

/// Legt beim ersten Start den Zugang `admin` an, falls es noch keinen Admin gibt.
///
/// Ist `CRATETAB_ADMIN_PASSWORD` nicht gesetzt, wird ein zufälliges Passwort
/// erzeugt und einmalig ins Log geschrieben.
pub async fn ensure_initial_admin(
    pool: &SqlitePool,
    initial_password: Option<&str>,
) -> anyhow::Result<()> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM admins")
        .fetch_one(pool)
        .await?;
    if count > 0 {
        return Ok(());
    }
    let pw = match initial_password {
        Some(pw) => pw.to_string(),
        None => {
            let pw = password::random_token(8);
            tracing::warn!(
                "Kein CRATETAB_ADMIN_PASSWORD gesetzt. Admin-Zugang: Benutzer „admin“, Passwort „{pw}“ – bitte nach dem ersten Login ändern!"
            );
            pw
        }
    };
    create(pool, "admin", &pw).await?;
    tracing::info!("Admin-Zugang „admin“ angelegt");
    Ok(())
}

pub async fn create(pool: &SqlitePool, username: &str, pw: &str) -> anyhow::Result<i64> {
    let username = username.trim();
    anyhow::ensure!(!username.is_empty(), "Benutzername fehlt");
    let hash = password::hash(pw)?;
    let id = sqlx::query_scalar(
        "INSERT INTO admins (username, password_hash, created_at) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(username)
    .bind(hash)
    .bind(db::now())
    .fetch_one(pool)
    .await?;
    Ok(id)
}

/// Prüft Benutzername und Passwort; liefert den Admin bei Erfolg.
pub async fn login(
    pool: &SqlitePool,
    username: &str,
    pw: &str,
) -> Result<Option<Admin>, sqlx::Error> {
    let row: Option<(i64, String)> =
        sqlx::query_as("SELECT id, password_hash FROM admins WHERE username = ? AND active = 1")
            .bind(username.trim())
            .fetch_optional(pool)
            .await?;
    let Some((id, hash)) = row else {
        // Trotzdem einmal hashen, damit man an der Antwortzeit nicht erkennt,
        // ob es den Benutzernamen gibt.
        static DUMMY: std::sync::LazyLock<String> =
            std::sync::LazyLock::new(|| password::hash("dummy").unwrap_or_default());
        let _ = password::verify(pw, &DUMMY);
        return Ok(None);
    };
    if !password::verify(pw, &hash) {
        return Ok(None);
    }
    get(pool, id).await
}

/// Anmeldung über OIDC: Zuordnung über den Benutzernamen.
///
/// * Unbekannter Name: Es wird ein **inaktiver** Zugang angelegt, den ein
///   bestehender Admin freischalten muss. Automatisch Admin wird niemand.
/// * Bekannter Name ohne OIDC-Verknüpfung: `subject` wird gespeichert.
/// * Bekannter Name mit anderem `subject`: abgelehnt.
pub async fn oidc_login(
    pool: &SqlitePool,
    username: &str,
    subject: &str,
) -> anyhow::Result<OidcLogin> {
    let username = username.trim();
    anyhow::ensure!(!username.is_empty(), "Benutzername fehlt");
    let row: Option<(i64, Option<String>)> =
        sqlx::query_as("SELECT id, oidc_subject FROM admins WHERE username = ?")
            .bind(username)
            .fetch_optional(pool)
            .await?;
    let id = match row {
        None => {
            sqlx::query(
                "INSERT INTO admins (username, password_hash, active, oidc_subject, created_at) \
                 VALUES (?, ?, 0, ?, ?)",
            )
            .bind(username)
            .bind(NO_PASSWORD)
            .bind(subject)
            .bind(db::now())
            .execute(pool)
            .await?;
            return Ok(OidcLogin::Requested);
        }
        Some((_, Some(known))) if known != subject => return Ok(OidcLogin::SubjectMismatch),
        Some((id, Some(_))) => id,
        Some((id, None)) => {
            let res = sqlx::query("UPDATE admins SET oidc_subject = ? WHERE id = ?")
                .bind(subject)
                .bind(id)
                .execute(pool)
                .await;
            match res {
                Ok(_) => id,
                // Dasselbe Konto ist schon mit einem anderen Admin verknüpft
                Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                    return Ok(OidcLogin::SubjectMismatch);
                }
                Err(e) => return Err(e.into()),
            }
        }
    };
    match get(pool, id).await? {
        Some(admin) if admin.active => Ok(OidcLogin::Ok(admin)),
        _ => Ok(OidcLogin::Inactive),
    }
}

pub async fn get(pool: &SqlitePool, id: i64) -> Result<Option<Admin>, sqlx::Error> {
    sqlx::query_as(select_admins!("WHERE id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await
}

pub async fn list(pool: &SqlitePool) -> Result<Vec<Admin>, sqlx::Error> {
    sqlx::query_as(select_admins!("ORDER BY active DESC, username"))
        .fetch_all(pool)
        .await
}

pub async fn set_password(pool: &SqlitePool, id: i64, pw: &str) -> anyhow::Result<()> {
    let hash = password::hash(pw)?;
    sqlx::query("UPDATE admins SET password_hash = ? WHERE id = ?")
        .bind(hash)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_active(pool: &SqlitePool, id: i64, active: bool) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE admins SET active = ? WHERE id = ?")
        .bind(active)
        .bind(id)
        .execute(pool)
        .await?;
    if !active {
        sqlx::query("DELETE FROM sessions WHERE admin_id = ?")
            .bind(id)
            .execute(pool)
            .await?;
    }
    Ok(())
}
