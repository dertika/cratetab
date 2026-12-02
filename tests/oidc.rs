//! Admin-Anmeldung über OIDC gegen einen kleinen Schein-Anbieter, der sich
//! wie Keycloak verhält (Discovery, JWKS, Token-Endpunkt, End-Session).
//!
//! Der RSA-Schlüssel in `fixtures/oidc-test-key.pem` ist nur für diese Tests
//! erzeugt worden und schützt nichts.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{
    Form, Json, Router,
    body::Body,
    extract::State,
    http::{Request, StatusCode, header},
    routing::{get, post},
};
use cratetab::{
    admins,
    config::{Config, OidcConfig},
    db,
    web::{self, AppState},
};
use http_body_util::BodyExt;
use openidconnect::{
    Audience, EndUserUsername, IssuerUrl, JsonWebKeyId, Nonce, PrivateSigningKey, StandardClaims,
    SubjectIdentifier,
    core::{CoreIdToken, CoreIdTokenClaims, CoreJwsSigningAlgorithm, CoreRsaPrivateSigningKey},
};
use tower::ServiceExt;

const KEY_PEM: &str = include_str!("fixtures/oidc-test-key.pem");
const CLIENT_ID: &str = "cratetab";

/// Was der Schein-Anbieter beim Eintauschen eines Codes ausgibt
#[derive(Clone)]
struct Grant {
    nonce: String,
    username: String,
    subject: String,
}

#[derive(Clone)]
struct Idp {
    issuer: String,
    grants: Arc<Mutex<HashMap<String, Grant>>>,
}

async fn discovery(State(idp): State<Idp>) -> Json<serde_json::Value> {
    let i = &idp.issuer;
    Json(serde_json::json!({
        "issuer": i,
        "authorization_endpoint": format!("{i}/auth"),
        "token_endpoint": format!("{i}/token"),
        "jwks_uri": format!("{i}/certs"),
        "end_session_endpoint": format!("{i}/logout"),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["RS256"],
    }))
}

fn signing_key() -> CoreRsaPrivateSigningKey {
    CoreRsaPrivateSigningKey::from_pem(KEY_PEM, Some(JsonWebKeyId::new("test".into()))).unwrap()
}

async fn certs() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "keys": [signing_key().as_verification_key()] }))
}

async fn token(
    State(idp): State<Idp>,
    Form(form): Form<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    assert_eq!(
        form.get("grant_type").map(String::as_str),
        Some("authorization_code")
    );
    assert!(form.contains_key("code_verifier"), "PKCE fehlt");
    let code = form.get("code").ok_or(StatusCode::BAD_REQUEST)?;
    let grant = idp
        .grants
        .lock()
        .unwrap()
        .remove(code)
        .ok_or(StatusCode::BAD_REQUEST)?;
    let now = chrono::Utc::now();
    let claims = CoreIdTokenClaims::new(
        IssuerUrl::new(idp.issuer.clone()).unwrap(),
        vec![Audience::new(CLIENT_ID.into())],
        now + chrono::Duration::minutes(5),
        now,
        StandardClaims::new(SubjectIdentifier::new(grant.subject))
            .set_preferred_username(Some(EndUserUsername::new(grant.username))),
        Default::default(),
    )
    .set_nonce(Some(Nonce::new(grant.nonce)));
    let id_token = CoreIdToken::new(
        claims,
        &signing_key(),
        CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256,
        None,
        None,
    )
    .unwrap();
    Ok(Json(serde_json::json!({
        "access_token": "at",
        "token_type": "Bearer",
        "expires_in": 300,
        "id_token": id_token.to_string(),
    })))
}

async fn start_idp() -> Idp {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}/realms/test", listener.local_addr().unwrap());
    let idp = Idp {
        issuer,
        grants: Default::default(),
    };
    let router = Router::new()
        .route(
            "/realms/test/.well-known/openid-configuration",
            get(discovery),
        )
        .route("/realms/test/certs", get(certs))
        .route("/realms/test/token", post(token))
        .with_state(idp.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    idp
}

async fn app(issuer: &str) -> (Router, AppState) {
    let pool = db::connect_memory().await.unwrap();
    let config = Config {
        admin_initial_password: Some("admin-passwort".into()),
        oidc: Some(OidcConfig {
            issuer: issuer.into(),
            client_id: CLIENT_ID.into(),
            client_secret: "geheim".into(),
            public_url: "https://kasse.example.org".into(),
            name: "Keycloak".into(),
            ca_file: None,
        }),
        ..Config::default()
    };
    let state = cratetab::state_with_pool(config, pool).await.unwrap();
    (web::router(state.clone()), state)
}

struct Resp {
    status: StatusCode,
    location: Option<String>,
    cookies: Vec<String>,
    body: String,
}

async fn send(app: &Router, uri: &str, method: &str, cookie: Option<&str>) -> Resp {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, c);
    }
    let res = app
        .clone()
        .oneshot(b.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let location = res
        .headers()
        .get(header::LOCATION)
        .map(|v| v.to_str().unwrap().to_string());
    let cookies = res
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect();
    let body =
        String::from_utf8_lossy(&res.into_body().collect().await.unwrap().to_bytes()).into_owned();
    Resp {
        status,
        location,
        cookies,
        body,
    }
}

fn cookie_value(r: &Resp, name: &str) -> Option<String> {
    r.cookies.iter().find_map(|c| {
        let pair = c.split(';').next().unwrap();
        let (n, v) = pair.split_once('=')?;
        (n == name && !v.is_empty()).then(|| pair.to_string())
    })
}

fn query_param(url: &str, name: &str) -> String {
    let url = openidconnect::url::Url::parse(url).unwrap();
    url.query_pairs()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
        .unwrap_or_else(|| panic!("{name} fehlt in {url}"))
}

/// Spielt einen kompletten Login durch: Start, Anmeldung beim Anbieter,
/// Rückkehr. Liefert die Antwort des Callbacks.
async fn oidc_login(app: &Router, idp: &Idp, username: &str, subject: &str) -> Resp {
    let r = send(app, "/admin/oidc/start?next=/admin/users", "GET", None).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
    let auth_url = r.location.clone().unwrap();
    assert!(auth_url.starts_with(&format!("{}/auth?", idp.issuer)));
    assert_eq!(query_param(&auth_url, "code_challenge_method"), "S256");
    assert_eq!(
        query_param(&auth_url, "redirect_uri"),
        "https://kasse.example.org/admin/oidc/callback"
    );
    let set_cookie = r
        .cookies
        .iter()
        .find(|c| c.starts_with("admin_oidc="))
        .unwrap();
    assert!(set_cookie.contains("SameSite=Lax"));
    assert!(set_cookie.contains("Path=/admin/oidc"));
    let flow_cookie = cookie_value(&r, "admin_oidc").unwrap();

    let state = query_param(&auth_url, "state");
    let code = format!("code-{username}-{}", rand_suffix());
    idp.grants.lock().unwrap().insert(
        code.clone(),
        Grant {
            nonce: query_param(&auth_url, "nonce"),
            username: username.into(),
            subject: subject.into(),
        },
    );
    send(
        app,
        &format!("/admin/oidc/callback?code={code}&state={state}"),
        "GET",
        Some(&flow_cookie),
    )
    .await
}

fn rand_suffix() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
}

async fn password_session(app: &Router) -> String {
    let res = app
        .clone()
        .oneshot(
            Request::post("/admin/login")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("username=admin&password=admin-passwort"))
                .unwrap(),
        )
        .await
        .unwrap();
    let c = res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    c.split(';').next().unwrap().to_string()
}

#[tokio::test]
async fn login_page_offers_oidc() {
    let idp = start_idp().await;
    let (app, _) = app(&idp.issuer).await;
    let r = send(&app, "/admin/login?next=/admin/stats", "GET", None).await;
    assert!(r.body.contains("Anmelden mit Keycloak"));
    assert!(r.body.contains("/admin/oidc/start?next=/admin/stats"));
    // Passwort-Login bleibt
    assert!(r.body.contains("name=\"password\""));
}

#[tokio::test]
async fn new_account_needs_approval() {
    let idp = start_idp().await;
    let (app, state) = app(&idp.issuer).await;

    // Erste Anmeldung: Zugang wird angefragt, aber nicht freigeschaltet
    let r = oidc_login(&app, &idp, "erika", "sub-erika").await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(
        r.body.contains("Zugang für „erika“ angefragt"),
        "{}",
        r.body
    );
    assert!(cookie_value(&r, "admin_session").is_none());
    let erika = admins::list(&state.pool)
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.username == "erika")
        .unwrap();
    assert!(!erika.active && erika.oidc && !erika.has_password);

    // Zweiter Versuch: immer noch nicht freigeschaltet
    let r = oidc_login(&app, &idp, "erika", "sub-erika").await;
    assert!(r.body.contains("ist nicht freigeschaltet"));
    assert!(cookie_value(&r, "admin_session").is_none());

    // Bestehender Admin sieht die Anfrage und schaltet frei
    let admin = password_session(&app).await;
    let r = send(&app, "/admin/admins", "GET", Some(&admin)).await;
    assert!(r.body.contains("Nicht freigeschaltet"));
    let r = send(
        &app,
        &format!("/admin/admins/{}/toggle", erika.id),
        "POST",
        Some(&admin),
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);

    // Jetzt klappt es; Weiterleitung per Meta-Refresh (wegen SameSite=Strict)
    let r = oidc_login(&app, &idp, "erika", "sub-erika").await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.contains("http-equiv=\"refresh\""));
    assert!(r.body.contains("/admin/users"));
    let session = cookie_value(&r, "admin_session").unwrap();
    let r = send(&app, "/admin/users", "GET", Some(&session)).await;
    assert_eq!(r.status, StatusCode::OK);
    // Ohne lokales Passwort kein Formular „Passwort ändern“
    let r = send(&app, "/admin/admins", "GET", Some(&session)).await;
    assert!(!r.body.contains("/admin/admins/password"));

    // Abmelden meldet auch beim Anbieter ab
    let r = send(&app, "/admin/logout", "POST", Some(&session)).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.contains(&format!("{}/logout?", idp.issuer)));
    assert!(r.body.contains("id_token_hint="));
    let r = send(&app, "/admin/users", "GET", Some(&session)).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn existing_admin_is_matched_by_username() {
    let idp = start_idp().await;
    let (app, state) = app(&idp.issuer).await;

    // „admin“ gibt es schon (Passwort) -> direkt angemeldet, Konto verknüpft
    let r = oidc_login(&app, &idp, "admin", "sub-admin").await;
    assert!(cookie_value(&r, "admin_session").is_some(), "{}", r.body);
    let admin = admins::get(&state.pool, 1).await.unwrap().unwrap();
    assert!(admin.oidc && admin.has_password);

    // Passwort-Login funktioniert weiterhin
    let _ = password_session(&app).await;

    // Ein anderes Konto beim Anbieter mit demselben Namen wird abgelehnt
    let r = oidc_login(&app, &idp, "admin", "sub-jemand-anders").await;
    assert!(cookie_value(&r, "admin_session").is_none());
    assert!(r.body.contains("mit einem anderen Konto verknüpft"));
}

#[tokio::test]
async fn callback_rejects_wrong_state_and_missing_cookie() {
    let idp = start_idp().await;
    let (app, _) = app(&idp.issuer).await;

    let r = send(&app, "/admin/oidc/start", "GET", None).await;
    let flow_cookie = cookie_value(&r, "admin_oidc").unwrap();
    let auth_url = r.location.unwrap();
    idp.grants.lock().unwrap().insert(
        "c1".into(),
        Grant {
            nonce: query_param(&auth_url, "nonce"),
            username: "admin".into(),
            subject: "sub-admin".into(),
        },
    );

    // Falscher state
    let r = send(
        &app,
        "/admin/oidc/callback?code=c1&state=falsch",
        "GET",
        Some(&flow_cookie),
    )
    .await;
    assert!(r.body.contains("fehlgeschlagen"));
    assert!(cookie_value(&r, "admin_session").is_none());

    // Richtiger state, aber ohne Cookie
    let state = query_param(&auth_url, "state");
    let r = send(
        &app,
        &format!("/admin/oidc/callback?code=c1&state={state}"),
        "GET",
        None,
    )
    .await;
    assert!(r.body.contains("fehlgeschlagen"));
    assert!(cookie_value(&r, "admin_session").is_none());

    // Fehler vom Anbieter (z. B. abgebrochen)
    let r = send(
        &app,
        "/admin/oidc/callback?error=access_denied",
        "GET",
        Some(&flow_cookie),
    )
    .await;
    assert!(r.body.contains("fehlgeschlagen"));
}

#[tokio::test]
async fn unreachable_provider_falls_back_to_password() {
    // Port 9 (discard) – hier antwortet niemand
    let (app, _) = app("http://127.0.0.1:9/realms/test").await;
    let r = send(&app, "/admin/oidc/start", "GET", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.contains("nicht erreichbar"));
    let _ = password_session(&app).await;
}
