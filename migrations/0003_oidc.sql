-- Anmeldung über OpenID Connect (z. B. Keycloak).
--
-- Ein Admin wird über den Benutzernamen zugeordnet. Beim ersten OIDC-Login
-- wird zusätzlich das `sub` des Anbieters gespeichert; danach wird nur noch
-- genau dieses Konto akzeptiert (schützt davor, dass ein Benutzername beim
-- Anbieter später neu vergeben wird).
ALTER TABLE admins ADD COLUMN oidc_subject TEXT;
CREATE UNIQUE INDEX idx_admins_oidc_subject ON admins(oidc_subject);

-- ID-Token der Anmeldung, damit beim Abmelden auch die Sitzung beim Anbieter
-- beendet werden kann (RP-initiated Logout).
ALTER TABLE sessions ADD COLUMN oidc_id_token TEXT;
