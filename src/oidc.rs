//! Admin-Anmeldung über OpenID Connect (getestet mit Keycloak).
//!
//! Ablauf (Authorization Code Flow mit PKCE):
//!
//! 1. [`Oidc::authorize`] erzeugt die Adresse beim Anbieter sowie `state`,
//!    `nonce` und PKCE-Verifier. Diese landen als [`PendingLogin`] in einem
//!    kurzlebigen Cookie.
//! 2. Der Anbieter leitet zurück auf `/admin/oidc/callback`. [`Oidc::finish`]
//!    tauscht den Code gegen Tokens und prüft das ID-Token (Signatur, Issuer,
//!    Audience, Ablauf, Nonce).
//! 3. Wer der Admin ist, entscheidet [`crate::admins::oidc_login`] anhand des
//!    Benutzernamens (`preferred_username`).
//!
//! Die Metadaten des Anbieters (Endpunkte, Schlüssel) werden beim ersten Login
//! geladen und eine Stunde zwischengespeichert. Ist der Anbieter nicht
//! erreichbar, startet Crate Tab trotzdem; der Passwort-Login bleibt nutzbar.

use std::{
    str::FromStr,
    sync::Mutex,
    time::{Duration, Instant},
};

use anyhow::Context;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use openidconnect::{
    AuthorizationCode, ClientId, ClientSecret, CsrfToken, EndpointMaybeSet, EndpointNotSet,
    EndpointSet, IssuerUrl, LogoutRequest, Nonce, PkceCodeChallenge, PkceCodeVerifier,
    PostLogoutRedirectUrl, ProviderMetadataWithLogout, RedirectUrl, Scope, TokenResponse,
    core::{CoreAuthenticationFlow, CoreClient, CoreIdToken},
    reqwest,
};
use serde::{Deserialize, Serialize};

use crate::config::OidcConfig;

/// So lange werden Endpunkte und Schlüssel des Anbieters zwischengespeichert
const METADATA_TTL: Duration = Duration::from_secs(60 * 60);

type Client = CoreClient<
    EndpointSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointMaybeSet,
    EndpointMaybeSet,
>;

pub struct Oidc {
    config: OidcConfig,
    http: reqwest::Client,
    metadata: Mutex<Option<(Instant, ProviderMetadataWithLogout)>>,
}

/// Was zwischen der Weiterleitung zum Anbieter und der Rückkehr im Cookie liegt.
#[derive(Debug, Serialize, Deserialize)]
pub struct PendingLogin {
    pub state: String,
    nonce: String,
    pkce_verifier: String,
    /// Seite, auf die es nach der Anmeldung weitergeht
    pub next: String,
}

impl PendingLogin {
    pub fn to_cookie(&self) -> String {
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(self).unwrap_or_default())
    }

    pub fn from_cookie(value: &str) -> Option<Self> {
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(value).ok()?).ok()
    }
}

/// Bestätigte Identität vom Anbieter.
#[derive(Debug)]
pub struct Identity {
    /// Unveränderliche Kennung des Kontos beim Anbieter (`sub`)
    pub subject: String,
    /// Benutzername (`preferred_username`)
    pub username: String,
    /// Das rohe ID-Token, für den Logout beim Anbieter
    pub id_token: String,
}

impl Oidc {
    pub fn new(config: OidcConfig) -> anyhow::Result<Self> {
        // Keine Weiterleitungen folgen (Schutz vor SSRF, empfohlen von openidconnect)
        let mut http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10));
        if let Some(path) = &config.ca_file {
            let pem = std::fs::read(path)
                .with_context(|| format!("CRATETAB_OIDC_CA_FILE: {}", path.display()))?;
            for cert in reqwest::Certificate::from_pem_bundle(&pem)
                .context("CRATETAB_OIDC_CA_FILE: kein gültiges PEM-Zertifikat")?
            {
                http = http.add_root_certificate(cert);
            }
        }
        let http = http.build().context("HTTP-Client für OIDC")?;
        // Adressen früh prüfen, damit Tippfehler schon beim Start auffallen
        IssuerUrl::new(config.issuer.clone()).context("CRATETAB_OIDC_ISSUER")?;
        RedirectUrl::new(config.redirect_url()).context("CRATETAB_PUBLIC_URL")?;
        Ok(Self {
            config,
            http,
            metadata: Mutex::new(None),
        })
    }

    /// Name des Anbieters für den Login-Button
    pub fn name(&self) -> &str {
        &self.config.name
    }

    async fn metadata(&self) -> anyhow::Result<ProviderMetadataWithLogout> {
        if let Ok(guard) = self.metadata.lock()
            && let Some((loaded, meta)) = guard.as_ref()
            && loaded.elapsed() < METADATA_TTL
        {
            return Ok(meta.clone());
        }
        let issuer = IssuerUrl::new(self.config.issuer.clone())?;
        let meta = ProviderMetadataWithLogout::discover_async(issuer, &self.http)
            .await
            .with_context(|| format!("Discovery bei {}", self.config.issuer))?;
        if let Ok(mut guard) = self.metadata.lock() {
            *guard = Some((Instant::now(), meta.clone()));
        }
        Ok(meta)
    }

    /// Verwirft die zwischengespeicherten Metadaten (z. B. nach Schlüsselwechsel).
    fn forget_metadata(&self) {
        if let Ok(mut guard) = self.metadata.lock() {
            *guard = None;
        }
    }

    fn client(&self, meta: ProviderMetadataWithLogout) -> anyhow::Result<Client> {
        Ok(CoreClient::from_provider_metadata(
            meta,
            ClientId::new(self.config.client_id.clone()),
            Some(ClientSecret::new(self.config.client_secret.clone())),
        )
        .set_redirect_uri(RedirectUrl::new(self.config.redirect_url())?))
    }

    /// Schritt 1: Adresse beim Anbieter und die Werte für das Cookie.
    pub async fn authorize(&self, next: String) -> anyhow::Result<(String, PendingLogin)> {
        let client = self.client(self.metadata().await?)?;
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let (url, state, nonce) = client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                CsrfToken::new_random,
                Nonce::new_random,
            )
            .add_scope(Scope::new("profile".into()))
            .set_pkce_challenge(challenge)
            .url();
        let pending = PendingLogin {
            state: state.secret().clone(),
            nonce: nonce.secret().clone(),
            pkce_verifier: verifier.secret().clone(),
            next,
        };
        Ok((url.to_string(), pending))
    }

    /// Schritt 2: Code eintauschen und ID-Token prüfen. `state` muss der
    /// Aufrufer vorher mit [`PendingLogin::state`] verglichen haben.
    pub async fn finish(&self, pending: &PendingLogin, code: String) -> anyhow::Result<Identity> {
        let client = self.client(self.metadata().await?)?;
        let response = client
            .exchange_code(AuthorizationCode::new(code))?
            .set_pkce_verifier(PkceCodeVerifier::new(pending.pkce_verifier.clone()))
            .request_async(&self.http)
            .await
            .context("Token-Abruf beim Anbieter")?;
        let id_token = response
            .id_token()
            .context("Antwort des Anbieters enthält kein ID-Token")?;
        let claims = match id_token.claims(
            &client.id_token_verifier(),
            &Nonce::new(pending.nonce.clone()),
        ) {
            Ok(claims) => claims,
            Err(e) => {
                // Evtl. hat der Anbieter seine Schlüssel gewechselt
                self.forget_metadata();
                return Err(anyhow::anyhow!("ID-Token ungültig: {e}"));
            }
        };
        let username = claims
            .preferred_username()
            .context("ID-Token enthält keinen Benutzernamen (preferred_username)")?
            .as_str()
            .to_string();
        Ok(Identity {
            subject: claims.subject().as_str().to_string(),
            username,
            id_token: id_token.to_string(),
        })
    }

    /// Adresse zum Abmelden beim Anbieter (RP-initiated Logout), falls er das
    /// unterstützt. Danach geht es zurück zur Login-Seite.
    pub async fn logout_url(&self, id_token: &str) -> Option<String> {
        let meta = match self.metadata().await {
            Ok(meta) => meta,
            Err(e) => {
                tracing::warn!("OIDC-Logout nicht möglich: {e:#}");
                return None;
            }
        };
        let endpoint = meta.additional_metadata().end_session_endpoint.clone()?;
        let mut request = LogoutRequest::from(endpoint)
            .set_client_id(ClientId::new(self.config.client_id.clone()))
            .set_post_logout_redirect_uri(
                PostLogoutRedirectUrl::new(self.config.post_logout_url()).ok()?,
            );
        if let Ok(token) = CoreIdToken::from_str(id_token) {
            request = request.set_id_token_hint(&token);
        }
        Some(request.http_get_url().to_string())
    }
}
