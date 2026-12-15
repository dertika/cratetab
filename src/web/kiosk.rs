//! Kiosk-Oberfläche für Mitglieder.
//!
//! Ablauf: Startseite mit allen Benutzern → Benutzer antippen → ggf. PIN
//! eingeben → Artikel antippen oder Barcode scannen. Nach Inaktivität springt
//! das Gerät (per JavaScript) zurück zur Startseite; dort wird die Sitzung beendet.
//!
//! Buchungen werden per htmx abgeschickt. Die Antwort ist der Statusbereich
//! (Guthaben, Meldung, „Rückgängig“-Knopf), der auf der Seite ersetzt wird, und
//! per „out-of-band“-Swap die Liste der letzten Buchungen unten auf der Seite.

use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use axum_extra::extract::cookie::{CookieJar, SameSite};
use chrono::Utc;
use fluent_bundle::FluentArgs;
use serde::Deserialize;

use super::{AppError, AppState, PageCtx, render};
use crate::{
    articles::{self, Article},
    i18n::Translator,
    ledger::{self, HistoryEntry, LedgerError, TxKind},
    money,
    sessions::{self, Owner},
    users::{self, PinCheck, User, UserError},
};

/// Cookie mit der Sitzung eines per PIN entsperrten Kiosk-Benutzers.
const KIOSK_COOKIE: &str = "kiosk_session";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(home))
        .route("/register", get(register_form).post(register))
        .route("/u/{id}", get(user_page))
        .route("/u/{id}/pin", get(pin_form).post(pin_submit))
        .route("/u/{id}/buy/{article}", post(buy))
        .route("/u/{id}/scan", post(scan))
        .route("/u/{id}/deposit", post(deposit))
        .route("/u/{id}/undo", post(undo))
        .route("/u/{id}/history", get(history))
        .route("/u/{id}/settings", get(settings))
        .route("/u/{id}/settings/pin", post(settings_pin))
        .route("/u/{id}/settings/language", post(settings_language))
        .route("/images/articles/{id}", get(article_image))
}

// ---------------------------------------------------------------------------
// Zugriffsschutz
// ---------------------------------------------------------------------------

/// Gültigkeit einer Kiosk-Sitzung: Inaktivitäts-Timeout plus etwas Puffer.
fn kiosk_ttl(state: &AppState) -> chrono::Duration {
    chrono::Duration::seconds(state.settings().idle_timeout_secs as i64 + 30)
}

/// Name des Headers bzw. URL-Parameters, über den eingebettete Kiosks (z. B. in
/// Home Assistant) die Sitzung mitschicken, wenn der Browser im iframe keine
/// Cookies speichert.
pub const KIOSK_SESSION_HEADER: &str = "x-kiosk-session";
const KIOSK_SESSION_PARAM: &str = "k";

/// Das Sitzungs-Token dieser Anfrage: aus dem Cookie oder, nur wenn Einbetten
/// erlaubt ist (`CRATETAB_FRAME_ANCESTORS`), aus Header oder URL (`?k=`).
fn session_token(
    state: &AppState,
    jar: &CookieJar,
    headers: &HeaderMap,
    path: &str,
) -> Option<String> {
    if let Some(c) = jar.get(KIOSK_COOKIE) {
        return Some(c.value().to_string());
    }
    if state.config.frame_ancestors.is_empty() {
        return None;
    }
    let valid =
        |t: &str| !t.is_empty() && t.len() <= 128 && t.bytes().all(|b| b.is_ascii_hexdigit());
    if let Some(t) = headers
        .get(KIOSK_SESSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .filter(|t| valid(t))
    {
        return Some(t.to_string());
    }
    let query = path.split_once('?')?.1;
    query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == KIOSK_SESSION_PARAM)
        .map(|(_, v)| v.to_string())
        .filter(|t| valid(t))
}

/// Liefert den Benutzer, wenn er aktiv ist und dieses Gerät auf ihn zugreifen
/// darf: Entweder hat er keine PIN, oder es gibt eine gültige Kiosk-Sitzung für ihn.
/// Dazu das Sitzungs-Token, falls eine Sitzung im Spiel war.
pub async fn authorized_user(
    state: &AppState,
    jar: &CookieJar,
    headers: &HeaderMap,
    path: &str,
    id: i64,
) -> Result<Option<(User, Option<String>)>, sqlx::Error> {
    let Some(user) = users::get(&state.pool, id).await? else {
        return Ok(None);
    };
    if !user.active {
        return Ok(None);
    }
    if !user.has_pin() {
        return Ok(Some((user, None)));
    }
    if let Some(token) = session_token(state, jar, headers, path)
        && sessions::validate(&state.pool, &token, kiosk_ttl(state)).await? == Some(Owner::User(id))
    {
        return Ok(Some((user, Some(token))));
    }
    Ok(None)
}

/// Ziel nach erfolgreicher PIN-Eingabe. Im eingebetteten Betrieb steht das Token
/// zusätzlich in der URL, falls der Browser das Cookie im iframe verwirft.
fn unlocked_url(state: &AppState, id: i64, token: &str) -> String {
    if state.config.frame_ancestors.is_empty() {
        format!("/u/{id}")
    } else {
        format!("/u/{id}?{KIOSK_SESSION_PARAM}={token}")
    }
}

/// `/u/42/settings` → `Some(42)`
pub fn user_id_from_path(path: &str) -> Option<i64> {
    let rest = path.strip_prefix("/u/")?;
    let id = rest.split(['/', '?']).next()?;
    id.parse().ok()
}

/// Zugriff verweigert: zur PIN-Abfrage (bzw. Startseite) schicken.
/// Bei htmx-Anfragen per `HX-Redirect`, damit die ganze Seite wechselt.
async fn deny(state: &AppState, headers: &HeaderMap, id: i64) -> Response {
    let target = match users::get(&state.pool, id).await {
        Ok(Some(u)) if u.active && u.has_pin() => format!("/u/{id}/pin"),
        _ => "/".to_string(),
    };
    if headers.contains_key("hx-request") {
        let mut res = StatusCode::OK.into_response();
        if let Ok(v) = HeaderValue::from_str(&target) {
            res.headers_mut().insert("hx-redirect", v);
        }
        res
    } else {
        Redirect::to(&target).into_response()
    }
}

/// Prüft den Zugriff in einem Handler: `guard!(state, ctx, jar, headers, id => user);`
/// Legt `user` an und merkt sich in `ctx` die Sitzung (für eingebettete Kiosks).
macro_rules! guard {
    ($state:ident, $ctx:ident, $jar:ident, $headers:ident, $id:expr => $user:ident) => {
        let Some(($user, token)) =
            authorized_user(&$state, &$jar, &$headers, &$ctx.path, $id).await?
        else {
            return Ok(deny(&$state, &$headers, $id).await);
        };
        let $ctx = $ctx.with_kiosk_session(token);
    };
}

// ---------------------------------------------------------------------------
// Startseite
// ---------------------------------------------------------------------------

#[derive(Template)]
#[template(path = "kiosk/home.html")]
struct HomeTemplate {
    ctx: PageCtx,
    users: Vec<User>,
    /// Anfangsbuchstaben für die Buchstabenleiste
    letters: Vec<String>,
    self_registration: bool,
}

async fn home(
    State(state): State<AppState>,
    ctx: PageCtx,
    jar: CookieJar,
) -> Result<Response, AppError> {
    // Wer auf der Startseite landet, ist fertig: Kiosk-Sitzung beenden.
    if let Some(token) = session_token(&state, &jar, &HeaderMap::new(), &ctx.path) {
        sessions::delete(&state.pool, &token).await?;
    }
    let jar = match jar.get(KIOSK_COOKIE) {
        Some(_) => jar.remove(ctx.kiosk_cookie(KIOSK_COOKIE, String::new(), SameSite::Strict)),
        None => jar,
    };
    let users = users::list_active(&state.pool).await?;
    let mut letters: Vec<String> = users.iter().map(User::initial).collect();
    letters.dedup();
    let ctx = ctx.with_idle(state.settings().idle_timeout_secs);
    let page = render(&HomeTemplate {
        ctx,
        users,
        letters,
        self_registration: state.settings().self_registration,
    })?;
    Ok((jar, page).into_response())
}

// ---------------------------------------------------------------------------
// Selbstregistrierung
// ---------------------------------------------------------------------------

#[derive(Template)]
#[template(path = "kiosk/register.html")]
struct RegisterTemplate {
    ctx: PageCtx,
    name: String,
    error: Option<String>,
}

#[derive(Deserialize)]
struct RegisterForm {
    name: String,
    #[serde(default)]
    pin: String,
    #[serde(default)]
    pin_repeat: String,
}

async fn register_form(State(state): State<AppState>, ctx: PageCtx) -> Result<Response, AppError> {
    if !state.settings().self_registration {
        return Err(AppError::NotFound);
    }
    let ctx = ctx.with_idle(state.settings().idle_timeout_secs * 3);
    Ok(render(&RegisterTemplate {
        ctx,
        name: String::new(),
        error: None,
    })?
    .into_response())
}

async fn register(
    State(state): State<AppState>,
    ctx: PageCtx,
    jar: CookieJar,
    Form(form): Form<RegisterForm>,
) -> Result<Response, AppError> {
    if !state.settings().self_registration {
        return Err(AppError::NotFound);
    }
    let pin = form.pin.trim();
    let result = if !pin.is_empty() && pin != form.pin_repeat.trim() {
        Err(UserError::PinMismatch)
    } else {
        users::create(&state.pool, &form.name, Some(pin).filter(|p| !p.is_empty())).await
    };
    match result {
        Ok(user) => {
            tracing::info!(
                "Neuer Benutzer „{}“ (#{}) am Kiosk angelegt",
                user.name,
                user.id
            );
            // Mit PIN: gleich entsperren, damit niemand die PIN zweimal tippen muss
            if user.has_pin() {
                let token =
                    sessions::create(&state.pool, Owner::User(user.id), kiosk_ttl(&state)).await?;
                let target = unlocked_url(&state, user.id, &token);
                let jar = jar.add(ctx.kiosk_cookie(KIOSK_COOKIE, token, SameSite::Strict));
                return Ok((jar, Redirect::to(&target)).into_response());
            }
            Ok((jar, Redirect::to(&format!("/u/{}", user.id))).into_response())
        }
        Err(e) => {
            let error = Some(user_error_text(&ctx.t, &e));
            let ctx = ctx.with_idle(state.settings().idle_timeout_secs * 3);
            Ok(render(&RegisterTemplate {
                ctx,
                name: form.name,
                error,
            })?
            .into_response())
        }
    }
}

/// Übersetzt Fehler bei Benutzerdaten.
fn user_error_text(t: &Translator, e: &UserError) -> String {
    match e {
        UserError::NameEmpty => t.t("error-name-empty"),
        UserError::NameTooLong => t.tn("error-name-too-long", "max", users::MAX_NAME_LEN as i64),
        UserError::NameTaken => t.t("error-name-taken"),
        UserError::PinInvalid => t.t("error-pin-invalid"),
        UserError::PinMismatch => t.t("error-pin-mismatch"),
        UserError::NotFound => t.t("error-user-not-found"),
        UserError::Db => t.t("error-internal"),
    }
}

// ---------------------------------------------------------------------------
// PIN-Abfrage
// ---------------------------------------------------------------------------

#[derive(Template)]
#[template(path = "kiosk/pin.html")]
struct PinTemplate {
    ctx: PageCtx,
    user: User,
    error: Option<String>,
}

#[derive(Deserialize)]
struct PinForm {
    pin: String,
}

async fn pin_form(
    State(state): State<AppState>,
    ctx: PageCtx,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let user = users::get(&state.pool, id)
        .await?
        .filter(|u| u.active)
        .ok_or(AppError::NotFound)?;
    if !user.has_pin() {
        return Ok(Redirect::to(&format!("/u/{id}")).into_response());
    }
    let ctx = ctx
        .for_user(&user, &state.locales)
        .with_idle(state.settings().idle_timeout_secs);
    Ok(render(&PinTemplate {
        ctx,
        user,
        error: None,
    })?
    .into_response())
}

async fn pin_submit(
    State(state): State<AppState>,
    ctx: PageCtx,
    jar: CookieJar,
    Path(id): Path<i64>,
    Form(form): Form<PinForm>,
) -> Result<Response, AppError> {
    let user = users::get(&state.pool, id)
        .await?
        .filter(|u| u.active)
        .ok_or(AppError::NotFound)?;
    let ctx = ctx
        .for_user(&user, &state.locales)
        .with_idle(state.settings().idle_timeout_secs);
    // PINs bestehen nur aus Ziffern. Alles andere gar nicht erst prüfen (zählt
    // auch nicht als Fehlversuch).
    let pin = form.pin.trim();
    if pin.is_empty() || !pin.chars().all(|c| c.is_ascii_digit()) {
        let error = Some(ctx.t.t("pin-digits-only"));
        return Ok(render(&PinTemplate { ctx, user, error })?.into_response());
    }
    let error = match users::check_pin(&state.pool, id, pin).await? {
        PinCheck::Ok => {
            // Eine evtl. vorhandene Sitzung eines anderen Benutzers beenden
            if let Some(old) = jar.get(KIOSK_COOKIE) {
                sessions::delete(&state.pool, old.value()).await?;
            }
            let token = sessions::create(&state.pool, Owner::User(id), kiosk_ttl(&state)).await?;
            let target = unlocked_url(&state, id, &token);
            let jar = jar.add(ctx.kiosk_cookie(KIOSK_COOKIE, token, SameSite::Strict));
            return Ok((jar, Redirect::to(&target)).into_response());
        }
        PinCheck::Wrong => ctx.t.t("pin-wrong"),
        PinCheck::Locked => ctx.t.tn("pin-locked", "minutes", users::PIN_LOCK_MINUTES),
    };
    Ok(render(&PinTemplate {
        ctx,
        user,
        error: Some(error),
    })?
    .into_response())
}

// ---------------------------------------------------------------------------
// Benutzerseite: Artikel, Guthaben, Aufladen
// ---------------------------------------------------------------------------

/// Eine Meldung nach einer Aktion.
pub struct Flash {
    /// „ok“ oder „error“ (CSS-Klasse)
    pub kind: &'static str,
    pub text: String,
}

impl Flash {
    fn ok(text: String) -> Self {
        Flash { kind: "ok", text }
    }
    fn error(text: String) -> Self {
        Flash {
            kind: "error",
            text,
        }
    }
}

/// Rückgängig-Knopf: Beschreibung der Buchung und verbleibende Sekunden.
pub struct UndoView {
    pub label: String,
    pub seconds_left: i64,
}

/// Inhalt des Statusbereichs.
pub struct StatusView {
    pub balance_cents: i64,
    pub min_balance_cents: i64,
    pub flash: Option<Flash>,
    pub undo: Option<UndoView>,
    /// Gerade gekaufter Artikel: wird im Kiosk groß als Bestätigung gezeigt
    pub purchase: Option<PurchaseView>,
}

/// Bestätigung nach einem Kauf: Artikel mit Bild und Preis.
pub struct PurchaseView {
    pub article_id: i64,
    pub name: String,
    pub price_cents: i64,
    pub image_url: Option<String>,
}

impl StatusView {
    pub fn is_negative(&self) -> bool {
        self.balance_cents < 0
    }
}

/// Schnellwahl-Knopf für die Aufladung.
pub struct Preset {
    /// Wert für das Formular, z. B. "5.00"
    pub value: String,
    pub cents: i64,
}

#[derive(Template)]
#[template(path = "kiosk/user.html")]
struct UserTemplate {
    ctx: PageCtx,
    user: User,
    articles: Vec<Article>,
    status: StatusView,
    presets: Vec<Preset>,
    max_deposit_cents: i64,
    recent: Vec<HistoryRow>,
    history_oob: bool,
}

/// Antwort nach einer Buchung: Statusbereich und (out-of-band) letzte Buchungen.
#[derive(Template)]
#[template(path = "kiosk/status_update.html")]
struct StatusTemplate {
    ctx: PageCtx,
    user: User,
    status: StatusView,
    recent: Vec<HistoryRow>,
    history_oob: bool,
}

/// Wie viele Buchungen unten auf der Benutzerseite stehen
const RECENT_COUNT: i64 = 10;

/// Eine Buchung, fertig für die Anzeige im Kiosk.
pub struct HistoryRow {
    pub when: String,
    pub label: String,
    /// Zusatz, z. B. die Begründung einer Korrektur
    pub detail: Option<String>,
    pub amount_cents: i64,
    pub is_reversed: bool,
    pub is_reversal: bool,
}

impl HistoryRow {
    fn new(t: &Translator, e: &HistoryEntry) -> HistoryRow {
        let what = |kind: TxKind, article: &Option<String>| match (kind, article) {
            (TxKind::Purchase, Some(name)) if !name.is_empty() => name.clone(),
            (kind, _) => t.t(kind_key(kind)),
        };
        let label = match e.kind {
            TxKind::Reversal => t.t1(
                "history-reversal-of",
                "what",
                what(e.effective_kind(), &e.reversed_article_name),
            ),
            kind => what(kind, &e.article_name),
        };
        let detail = match e.kind {
            TxKind::Correction => e.note.clone().filter(|n| !n.trim().is_empty()),
            _ => None,
        };
        HistoryRow {
            when: t.datetime(&e.created_at),
            label,
            detail,
            amount_cents: e.amount_cents,
            is_reversed: e.is_reversed,
            is_reversal: e.kind == TxKind::Reversal,
        }
    }
}

fn kind_key(kind: TxKind) -> &'static str {
    match kind {
        TxKind::Purchase => "tx-kind-purchase",
        TxKind::Deposit => "tx-kind-deposit",
        TxKind::Correction => "tx-kind-correction",
        TxKind::Reversal => "tx-kind-reversal",
    }
}

async fn recent_rows(
    state: &AppState,
    t: &Translator,
    user_id: i64,
) -> Result<Vec<HistoryRow>, AppError> {
    let entries = ledger::user_history(&state.pool, user_id, Some(RECENT_COUNT)).await?;
    Ok(entries.iter().map(|e| HistoryRow::new(t, e)).collect())
}

/// Baut den Statusbereich aus dem aktuellen Datenbankstand.
async fn status_view(
    state: &AppState,
    t: &Translator,
    user_id: i64,
    flash: Option<Flash>,
) -> Result<StatusView, AppError> {
    let balance_cents = users::get(&state.pool, user_id)
        .await?
        .map(|u| u.balance_cents)
        .unwrap_or_default();
    let now = Utc::now();
    let window = state.settings().undo_window_secs;
    let undo = match ledger::last_undoable(&state.pool, user_id, window, now).await? {
        Some(tx) => {
            let what = match tx.kind {
                TxKind::Purchase => match tx.article_id {
                    Some(aid) => articles::get(&state.pool, aid, t.lang())
                        .await?
                        .map(|a| a.name)
                        .or(tx.article_name.clone())
                        .unwrap_or_default(),
                    None => tx.article_name.clone().unwrap_or_default(),
                },
                _ => t.t("tx-kind-deposit"),
            };
            let age = crate::db::parse_db_time(&tx.created_at)
                .map(|c| (now - c).num_seconds())
                .unwrap_or(window);
            Some(UndoView {
                label: format!("{what} ({})", t.money(tx.amount_cents)),
                seconds_left: (window - age).max(1),
            })
        }
        None => None,
    };
    Ok(StatusView {
        balance_cents,
        min_balance_cents: state.settings().min_balance_cents,
        flash,
        undo,
        purchase: None,
    })
}

async fn user_page(
    State(state): State<AppState>,
    ctx: PageCtx,
    jar: CookieJar,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    guard!(state, ctx, jar, headers, id => user);
    let ctx = ctx
        .for_user(&user, &state.locales)
        .with_idle(state.settings().idle_timeout_secs);
    let articles = articles::list_active(&state.pool, ctx.t.lang()).await?;
    let status = status_view(&state, &ctx.t, id, None).await?;
    let recent = recent_rows(&state, &ctx.t, id).await?;
    let presets = state
        .settings()
        .deposit_presets_cents
        .iter()
        .map(|&cents| Preset {
            value: money::format_plain(cents),
            cents,
        })
        .collect();
    Ok(render(&UserTemplate {
        ctx,
        user,
        articles,
        status,
        presets,
        max_deposit_cents: state.settings().max_deposit_cents,
        recent,
        history_oob: false,
    })?
    .into_response())
}

/// Antwort für htmx: nur den Statusbereich neu rendern.
async fn respond_status(
    state: &AppState,
    ctx: PageCtx,
    user: User,
    flash: Flash,
) -> Result<Response, AppError> {
    respond_status_with(state, ctx, user, flash, None).await
}

/// Wie [`respond_status`], optional mit Kaufbestätigung.
async fn respond_status_with(
    state: &AppState,
    ctx: PageCtx,
    user: User,
    flash: Flash,
    purchase: Option<PurchaseView>,
) -> Result<Response, AppError> {
    let mut status = status_view(state, &ctx.t, user.id, Some(flash)).await?;
    status.purchase = purchase;
    let recent = recent_rows(state, &ctx.t, user.id).await?;
    Ok(render(&StatusTemplate {
        ctx,
        user,
        status,
        recent,
        history_oob: true,
    })?
    .into_response())
}

/// Übersetzt Buchungsfehler in eine verständliche Meldung.
fn ledger_error_text(t: &Translator, e: &LedgerError, min_balance: i64) -> Option<String> {
    Some(match e {
        LedgerError::InsufficientBalance { .. } => {
            t.t1("error-insufficient-balance", "min", t.money(min_balance))
        }
        LedgerError::ArticleNotFound | LedgerError::ArticleInactive => {
            t.t("error-article-unavailable")
        }
        LedgerError::UserInactive | LedgerError::UserNotFound => t.t("error-user-not-found"),
        LedgerError::InvalidAmount => t.t("error-amount-invalid"),
        LedgerError::AmountTooLarge => t.t("error-amount-too-large"),
        LedgerError::BalanceTooHigh { max, .. } => t.t1("error-balance-max", "max", t.money(*max)),
        LedgerError::NothingToUndo | LedgerError::AlreadyReversed | LedgerError::NotReversible => {
            t.t("error-nothing-to-undo")
        }
        LedgerError::ReasonRequired => t.t("error-reason-required"),
        LedgerError::TransactionNotFound => t.t("error-internal"),
        LedgerError::Db(_) => return None,
    })
}

/// Kauf eines Artikels durchführen und Statusbereich zurückgeben.
async fn do_purchase(
    state: &AppState,
    ctx: PageCtx,
    user: User,
    article_id: i64,
) -> Result<Response, AppError> {
    let min = state.settings().min_balance_cents;
    let (flash, purchase) = match ledger::purchase(&state.pool, user.id, article_id, min).await {
        Ok(tx) => {
            let article = articles::get(&state.pool, article_id, ctx.t.lang()).await?;
            let name = article
                .as_ref()
                .map(|a| a.name.clone())
                .or(tx.article_name.clone())
                .unwrap_or_default();
            let price_cents = -tx.amount_cents;
            let mut args = FluentArgs::new();
            args.set("article", name.clone());
            args.set("price", ctx.t.money(price_cents));
            let purchase = PurchaseView {
                article_id,
                name,
                price_cents,
                image_url: article.as_ref().and_then(|a| a.image_url()),
            };
            (
                Flash::ok(ctx.t.ta("purchase-ok", Some(&args))),
                Some(purchase),
            )
        }
        Err(e) => (
            Flash::error(ledger_error_text(&ctx.t, &e, min).ok_or(e)?),
            None,
        ),
    };
    respond_status_with(state, ctx, user, flash, purchase).await
}

async fn buy(
    State(state): State<AppState>,
    ctx: PageCtx,
    jar: CookieJar,
    headers: HeaderMap,
    Path((id, article_id)): Path<(i64, i64)>,
) -> Result<Response, AppError> {
    guard!(state, ctx, jar, headers, id => user);
    let ctx = ctx.for_user(&user, &state.locales);
    do_purchase(&state, ctx, user, article_id).await
}

#[derive(Deserialize)]
struct ScanForm {
    code: String,
}

async fn scan(
    State(state): State<AppState>,
    ctx: PageCtx,
    jar: CookieJar,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Form(form): Form<ScanForm>,
) -> Result<Response, AppError> {
    guard!(state, ctx, jar, headers, id => user);
    let ctx = ctx.for_user(&user, &state.locales);
    let code = articles::normalize_barcode(&form.code);
    match articles::find_by_barcode(&state.pool, &code).await? {
        Some(article_id) => do_purchase(&state, ctx, user, article_id).await,
        None => {
            let text = ctx.t.t1(
                "scan-unknown",
                "code",
                code.chars().take(64).collect::<String>(),
            );
            respond_status(&state, ctx, user, Flash::error(text)).await
        }
    }
}

#[derive(Deserialize)]
struct DepositForm {
    amount: String,
}

async fn deposit(
    State(state): State<AppState>,
    ctx: PageCtx,
    jar: CookieJar,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Form(form): Form<DepositForm>,
) -> Result<Response, AppError> {
    guard!(state, ctx, jar, headers, id => user);
    let ctx = ctx.for_user(&user, &state.locales);
    let flash = match money::parse_cents(&form.amount) {
        Err(_) => Flash::error(ctx.t.t("error-amount-invalid")),
        Ok(cents) => {
            match ledger::deposit(
                &state.pool,
                id,
                cents,
                state.settings().max_deposit_cents,
                state.settings().max_balance_cents,
            )
            .await
            {
                Ok(tx) => Flash::ok(
                    ctx.t
                        .t1("deposit-ok", "amount", ctx.t.money(tx.amount_cents)),
                ),
                Err(LedgerError::AmountTooLarge) => Flash::error(ctx.t.t1(
                    "error-deposit-max",
                    "max",
                    ctx.t.money(state.settings().max_deposit_cents),
                )),
                Err(e) => Flash::error(
                    ledger_error_text(&ctx.t, &e, state.settings().min_balance_cents).ok_or(e)?,
                ),
            }
        }
    };
    respond_status(&state, ctx, user, flash).await
}

async fn undo(
    State(state): State<AppState>,
    ctx: PageCtx,
    jar: CookieJar,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    guard!(state, ctx, jar, headers, id => user);
    let ctx = ctx.for_user(&user, &state.locales);
    let flash = match ledger::undo_last(
        &state.pool,
        id,
        state.settings().undo_window_secs,
        Utc::now(),
    )
    .await
    {
        Ok(tx) => Flash::ok(ctx.t.t1("undo-ok", "amount", ctx.t.money(tx.amount_cents))),
        Err(e) => Flash::error(
            ledger_error_text(&ctx.t, &e, state.settings().min_balance_cents).ok_or(e)?,
        ),
    };
    respond_status(&state, ctx, user, flash).await
}

// ---------------------------------------------------------------------------
// Einstellungen: PIN und Sprache
// ---------------------------------------------------------------------------

#[derive(Template)]
#[template(path = "kiosk/settings.html")]
struct SettingsTemplate {
    ctx: PageCtx,
    user: User,
    message: Option<Flash>,
}

async fn render_settings(
    state: &AppState,
    ctx: PageCtx,
    user_id: i64,
    message: Option<Flash>,
) -> Result<Response, AppError> {
    let user = users::get(&state.pool, user_id)
        .await?
        .ok_or(AppError::NotFound)?;
    let ctx = ctx
        .for_user(&user, &state.locales)
        .with_idle(state.settings().idle_timeout_secs * 2);
    Ok(render(&SettingsTemplate { ctx, user, message })?.into_response())
}

// ---------------------------------------------------------------------------
// Alle Buchungen, nach Monat gruppiert
// ---------------------------------------------------------------------------

/// Buchungen eines Monats mit Summen.
pub struct MonthGroup {
    pub label: String,
    pub rows: Vec<HistoryRow>,
    /// Ausgegeben für Käufe (abzüglich stornierter Käufe), positiv
    pub spent_cents: i64,
    /// Aufgeladen (abzüglich stornierter Aufladungen)
    pub deposited_cents: i64,
}

/// Gruppiert Buchungen (neueste zuerst) nach Monat in Ortszeit.
fn group_by_month(t: &Translator, entries: &[HistoryEntry]) -> Vec<MonthGroup> {
    let mut groups: Vec<(Option<(i32, u32)>, MonthGroup)> = Vec::new();
    for e in entries {
        let key = t.local_month(&e.created_at);
        if groups.last().is_none_or(|(k, _)| *k != key) {
            let label = match key {
                Some((y, m)) => t.month_name(y, m),
                None => "?".to_string(),
            };
            groups.push((
                key,
                MonthGroup {
                    label,
                    rows: Vec::new(),
                    spent_cents: 0,
                    deposited_cents: 0,
                },
            ));
        }
        let (_, g) = groups.last_mut().expect("eben angelegt");
        match e.effective_kind() {
            TxKind::Purchase => g.spent_cents -= e.amount_cents,
            TxKind::Deposit => g.deposited_cents += e.amount_cents,
            TxKind::Correction | TxKind::Reversal => {}
        }
        g.rows.push(HistoryRow::new(t, e));
    }
    groups.into_iter().map(|(_, g)| g).collect()
}

#[derive(Template)]
#[template(path = "kiosk/history.html")]
struct HistoryTemplate {
    ctx: PageCtx,
    user: User,
    months: Vec<MonthGroup>,
}

async fn history(
    State(state): State<AppState>,
    ctx: PageCtx,
    jar: CookieJar,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    guard!(state, ctx, jar, headers, id => user);
    // Etwas mehr Zeit zum Lesen
    let ctx = ctx
        .for_user(&user, &state.locales)
        .with_idle(state.settings().idle_timeout_secs * 2);
    let entries = ledger::user_history(&state.pool, id, None).await?;
    let months = group_by_month(&ctx.t, &entries);
    Ok(render(&HistoryTemplate { ctx, user, months })?.into_response())
}

async fn settings(
    State(state): State<AppState>,
    ctx: PageCtx,
    jar: CookieJar,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    guard!(state, ctx, jar, headers, id => _user);
    render_settings(&state, ctx, id, None).await
}

#[derive(Deserialize)]
struct PinChangeForm {
    #[serde(default)]
    pin: String,
    #[serde(default)]
    pin_repeat: String,
    /// gesetzt, wenn der Knopf „PIN entfernen“ gedrückt wurde
    remove: Option<String>,
}

async fn settings_pin(
    State(state): State<AppState>,
    ctx: PageCtx,
    jar: CookieJar,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Form(form): Form<PinChangeForm>,
) -> Result<Response, AppError> {
    guard!(state, ctx, jar, headers, id => user);
    let mut ctx = ctx;
    let t = ctx.clone().for_user(&user, &state.locales).t;
    let result = if form.remove.is_some() {
        users::set_pin(&state.pool, id, None).await
    } else if form.pin.trim() != form.pin_repeat.trim() {
        Err(UserError::PinMismatch)
    } else {
        users::set_pin(&state.pool, id, Some(form.pin.trim())).await
    };
    let mut jar = jar;
    let message = match result {
        Ok(()) => {
            if form.remove.is_none() {
                // Neue PIN: Gerät bleibt für diesen Benutzer entsperrt
                if let Some(old) = &ctx.kiosk_session {
                    sessions::delete(&state.pool, old).await?;
                } else if let Some(old) = jar.get(KIOSK_COOKIE) {
                    sessions::delete(&state.pool, old.value()).await?;
                }
                let token =
                    sessions::create(&state.pool, Owner::User(id), kiosk_ttl(&state)).await?;
                ctx = ctx.with_kiosk_session(Some(token.clone()));
                jar = jar.add(ctx.kiosk_cookie(KIOSK_COOKIE, token, SameSite::Strict));
            }
            Flash::ok(t.t(if form.remove.is_some() {
                "pin-removed"
            } else {
                "pin-saved"
            }))
        }
        Err(e) => Flash::error(user_error_text(&t, &e)),
    };
    let page = render_settings(&state, ctx, id, Some(message)).await?;
    Ok((jar, page).into_response())
}

#[derive(Deserialize)]
struct LanguageForm {
    /// Sprachcode oder leer für „Sprache des Geräts“
    language: String,
}

async fn settings_language(
    State(state): State<AppState>,
    ctx: PageCtx,
    jar: CookieJar,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Form(form): Form<LanguageForm>,
) -> Result<Response, AppError> {
    guard!(state, ctx, jar, headers, id => _user);
    let lang = Some(form.language.as_str()).filter(|l| state.locales.is_available(l));
    users::set_language(&state.pool, id, lang).await?;
    let user = users::get(&state.pool, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let t = ctx.clone().for_user(&user, &state.locales).t;
    render_settings(&state, ctx, id, Some(Flash::ok(t.t("language-saved")))).await
}

// ---------------------------------------------------------------------------
// Artikelbilder
// ---------------------------------------------------------------------------

async fn article_image(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let (mime, data) = articles::get_image(&state.pool, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let mut res = data.into_response();
    let h = res.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&mime) {
        h.insert(header::CONTENT_TYPE, v);
    }
    // Die URL enthält eine Version (?v=...), daher darf lange gecacht werden
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::user_id_from_path;

    #[test]
    fn parses_user_paths() {
        assert_eq!(user_id_from_path("/u/42"), Some(42));
        assert_eq!(user_id_from_path("/u/7/settings"), Some(7));
        assert_eq!(user_id_from_path("/u/7?x=1"), Some(7));
        assert_eq!(user_id_from_path("/admin"), None);
        assert_eq!(user_id_from_path("/u/abc"), None);
    }
}
