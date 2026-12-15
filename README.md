<p align="center">
  <img src="assets/img/logo.svg" alt="Crate Tab Logo" width="140">
</p>

<h1 align="center">Crate Tab</h1>

<p align="center"><strong>Die Getränkekasse für euren Verein – geschrieben in Rust 🦀</strong></p>

Mitglieder buchen Getränke selbst von ihrem Guthaben ab, entweder an einem Tablet
oder Raspberry Pi im Kiosk-Modus oder am eigenen Handy. Ein Admin-Bereich verwaltet Artikel,
Benutzer und Buchungen. Crate Tab ersetzt das alte *fnordcredit* (RethinkDB) und
besteht aus **einer einzigen Programmdatei** mit **einer SQLite-Datei** als Datenbank.

<p align="center">
  <img src="docs/img/kiosk-tablet.png" alt="Kiosk auf dem Tablet" width="520">
  <img src="docs/img/kiosk-phone-dark.png" alt="Kiosk am Handy im Dark Mode" width="180">
</p>

## Inhalt

- [Funktionen](#funktionen)
- [Schnellstart](#schnellstart)
- [Konfiguration](#konfiguration)
- [Installation auf Proxmox](#installation-auf-proxmox)
- [Reverse Proxy mit HTTPS](#reverse-proxy-mit-https)
- [Admin-Anmeldung mit Keycloak (OIDC)](#admin-anmeldung-mit-keycloak-oidc)
- [Kiosk auf dem Raspberry Pi](#kiosk-auf-dem-raspberry-pi)
- [Kiosk in Home Assistant einbetten](#kiosk-in-home-assistant-einbetten)
- [Backup und Wiederherstellung](#backup-und-wiederherstellung)
- [Update](#update)
- [Umzug von fnordcredit](#umzug-von-fnordcredit)
- [Neue Sprache hinzufügen](#neue-sprache-hinzufügen)
- [Hilfsbefehle](#hilfsbefehle)
- [Entwicklung](#entwicklung)

## Funktionen

**Kiosk (touch-optimiert)**
- Startseite mit Kacheln aller Mitglieder, Suche und Buchstabenleiste
- Optionale PIN pro Mitglied (4–8 Ziffern), mit Ziffernblock auf dem Bildschirm.
  Nach 5 Fehlversuchen ist die PIN 5 Minuten gesperrt
- Artikel als Kacheln mit Bild und Preis, oder per Barcode:
  - **USB-Scanner**: einfach scannen, es muss kein Feld ausgewählt sein
  - **Kamera**: im Browser über den eingebauten `BarcodeDetector` oder, falls nicht vorhanden,
    über das mitgelieferte zxing (EAN-13, EAN-8, UPC, Code 128)
- Guthaben aufladen mit Schnellwahl (5/10/20 €) oder freiem Betrag (auf Vertrauensbasis:
  Geld in die Kasse legen, Betrag buchen)
- Nach jedem Kauf ein kurzer Bestätigungsdialog mit Bild, Preis und neuem Guthaben,
  dazu ein „Katsching“-Kassensound (im Browser erzeugt, ohne Audiodatei)
- Letzte Buchung 60 Sekunden lang rückgängig machen
- Die letzten 10 Buchungen unten auf der eigenen Seite, dazu „Alle Buchungen“ nach Monat
  gruppiert (aufklappbar, mit Summen „Ausgegeben“ und „Aufgeladen“ je Monat)
- Selbst registrieren (abschaltbar), eigene PIN setzen und ändern, bevorzugte Sprache wählen
- Nach Inaktivität automatisch zurück zur Startseite
- Konfigurierbares Minimalguthaben (Standard: bis −10 € erlaubt)
- Das Guthaben ist erst nach Auswahl des Namens (bzw. nach Eingabe der PIN) sichtbar

**Admin-Bereich** (`/admin`, eigenes Login mit Passwort, optional per Keycloak/OIDC)
- Artikel: anlegen, bearbeiten, Bild hochladen, mehrere Barcodes, aktiv/inaktiv,
  Sortierung, Namen pro Sprache (Fallback Deutsch)
- Benutzer: anlegen, bearbeiten, deaktivieren, PIN zurücksetzen, Guthaben korrigieren
  (Begründung ist Pflicht)
- Buchungsübersicht mit Filtern (Benutzer, Zeitraum, Artikel, Art), Storno und CSV-Export
- Statistik: Umsatz pro Artikel und Monat, Summe aller Guthaben, Guthaben und Schulden
- Weitere Admin-Zugänge anlegen und eigenes Passwort ändern

**Sprachen:** Deutsch (Standard), Englisch, Französisch. Umschalten per Flagge auf jeder Seite.
Die Wahl wird per Cookie gespeichert, ohne Cookie gilt die Browsersprache. Beträge und
Datumsangaben werden je Sprache formatiert (`1,50 €` / `€1.50` / `1,50 €`).

**Technik:** Rust, Axum, SQLx + SQLite, Askama-Templates und htmx. Alle Assets stecken in der
Programmdatei, es wird kein CDN genutzt. Das Layout ist responsiv und hat einen Dark Mode.
Das Docker-Image gibt es für amd64 und arm64.

**Sicherheit und Daten:**
- Beträge werden als Ganzzahl in Cent gespeichert.
- Buchungen werden nie gelöscht. Ein Storno ist eine Gegenbuchung.
- Das Guthaben lässt sich jederzeit aus den Buchungen nachrechnen.
- PINs und Passwörter werden nur als argon2-Hash gespeichert.
- Eine strenge Content-Security-Policy ist gesetzt.

## Schnellstart

Voraussetzung: ein Rechner mit Docker und Docker Compose.

```sh
mkdir cratetab && cd cratetab
curl -O https://raw.githubusercontent.com/dertika/cratetab/main/docker-compose.yml
mkdir -p data && sudo chown 65532:65532 data   # Container läuft als Benutzer 65532
nano docker-compose.yml                         # Vereinsname, Admin-Passwort … anpassen
docker compose up -d
```

Danach ist Crate Tab unter <http://localhost:8080> erreichbar, der Admin-Bereich unter
<http://localhost:8080/admin> (Benutzer `admin`, Passwort aus `CRATETAB_ADMIN_PASSWORD`).

Zum Ausprobieren gibt es Demo-Daten: `CRATETAB_SEED_DEMO: "true"` setzen, solange die
Datenbank noch leer ist. Dann entstehen 10 Mitglieder, 8 Artikel mit Barcodes und eine kleine
Buchungshistorie. Ben und Emma haben die PIN `1234`.

> Ohne Docker: `cargo build --release` erzeugt `target/release/cratetab`. Diese eine Datei
> genügt, sie braucht keine weiteren Dateien.

## Konfiguration

Die meisten Einstellungen ändert ihr bequem im **Admin-Bereich unter „Einstellungen“**. Sie
gelten sofort und liegen in der Datenbank, sind also im Backup enthalten. Die
Umgebungsvariablen (in `docker-compose.yml` unter `environment:` bzw. im LXC-Template in
`/etc/cratetab/cratetab.env`) liefern dafür nur die **Startwerte**. Ein im Admin-Bereich
gespeicherter Wert hat Vorrang. Die Seite zeigt bei jedem Feld, woher der Wert stammt, und
kann alles auf die Konfiguration zurücksetzen.

**Im Admin-Bereich änderbar** (Umgebungsvariable = Startwert):

| Variable | Standard | Bedeutung |
|---|---|---|
| `CRATETAB_CLUB_NAME` | `Mein Verein e. V.` | Vereinsname, steht neben „Crate Tab“ in der Kopfzeile |
| `CRATETAB_DEFAULT_LANGUAGE` | `de` | Sprache, wenn Browser/Cookie nichts Passendes liefern |
| `CRATETAB_MIN_BALANCE` | `-10` | Tiefster erlaubter Kontostand (`0` = keine Schulden) |
| `CRATETAB_MAX_BALANCE` | – | Höchster Kontostand nach einer Aufladung am Kiosk (leer = keine Grenze) |
| `CRATETAB_MAX_DEPOSIT` | `100` | Höchstbetrag einer Aufladung am Kiosk |
| `CRATETAB_DEPOSIT_PRESETS` | `5 10 20` | Schnellwahl-Beträge, durch Leerzeichen getrennt |
| `CRATETAB_SELF_REGISTRATION` | `true` | Dürfen sich neue Mitglieder am Kiosk selbst anlegen? |
| `CRATETAB_IDLE_TIMEOUT` | `60` | Sekunden ohne Eingabe, bis der Kiosk zur Startseite springt |
| `CRATETAB_UNDO_WINDOW` | `60` | Sekunden, in denen die letzte Buchung rückgängig gemacht werden kann (`0` = aus) |

Korrekturen im Admin-Bereich sind von Minimal- und Höchstguthaben ausgenommen.

**Nur über die Konfiguration** (Änderung erfordert einen Neustart):

| Variable | Standard | Bedeutung |
|---|---|---|
| `CRATETAB_ADMIN_PASSWORD` | – | Passwort des ersten Admins `admin`, wird **nur beim allerersten Start** benutzt. Ohne diese Variable wird ein zufälliges Passwort erzeugt und ins Log geschrieben |
| `CRATETAB_DATABASE` | `data/cratetab.db` (Docker: `/data/cratetab.db`) | Pfad zur SQLite-Datei |
| `CRATETAB_LISTEN` | `0.0.0.0:8080` | Adresse und Port |
| `CRATETAB_CURRENCY` | `€` | Währungssymbol |
| `CRATETAB_TIMEZONE` | `Europe/Berlin` | Zeitzone für Anzeige, Filter und Statistik |
| `CRATETAB_MAX_IMAGE_KB` | `2048` | Maximale Größe eines Artikelbildes |
| `CRATETAB_LOCALES_DIR` | – | Verzeichnis mit zusätzlichen `.ftl`-Dateien (siehe [Neue Sprache](#neue-sprache-hinzufügen)) |
| `CRATETAB_SEED_DEMO` | `false` | Demo-Daten anlegen, wenn noch keine Benutzer existieren |
| `CRATETAB_LOG` | `info` | Log-Level (`debug`, `info`, `warn` …) |
| `CRATETAB_OIDC_ISSUER` | – | Admin-Anmeldung über OIDC einschalten, z. B. `https://sso.example.org/realms/verein` (siehe [Keycloak](#admin-anmeldung-mit-keycloak-oidc)) |
| `CRATETAB_OIDC_CLIENT_ID` | – | Client-ID beim Anbieter |
| `CRATETAB_OIDC_CLIENT_SECRET` | – | Client-Secret (alternativ `CRATETAB_OIDC_CLIENT_SECRET_FILE` mit Pfad zu einer Datei) |
| `CRATETAB_PUBLIC_URL` | – | Öffentliche Adresse von Crate Tab, z. B. `https://getraenke.example.org` (nötig für OIDC) |
| `CRATETAB_OIDC_NAME` | `Keycloak` | Name auf dem Button „Anmelden mit …“ |
| `CRATETAB_FRAME_ANCESTORS` | – | Seiten, die den Kiosk in einem iframe zeigen dürfen, z. B. `https://ha.example.org` (siehe [Home Assistant](#kiosk-in-home-assistant-einbetten)). Ohne Angabe ist Einbetten verboten |
| `CRATETAB_OIDC_CA_FILE` | – | Eigenes CA-Zertifikat (PEM), falls Keycloak kein öffentlich vertrauenswürdiges Zertifikat hat |

Beträge dürfen mit Komma oder Punkt geschrieben werden (`-10`, `-7,50`, `100.00`).

## Installation auf Proxmox

Empfohlen ist **Variante A**: ein fertiges LXC-Template mit Crate Tab als systemd-Dienst, ganz
ohne Docker. Ein Container mit 1 Kern, 512 MB RAM und 4 GB Disk reicht.

### Variante A: Fertiges LXC-Template (ohne Docker, empfohlen)

Zu jedem Release baut GitHub ein Template `cratetab-lxc-debian-13-amd64.tar.zst`. Es beruht auf
dem offiziellen Proxmox-Template *debian-13-standard* und enthält zusätzlich:

| Was | Wo |
|---|---|
| Programm | `/usr/local/lib/cratetab/cratetab`, Dienst `cratetab.service` (startet automatisch) |
| Konfiguration | `/etc/cratetab/cratetab.env` |
| Datenbank | `/var/lib/cratetab/cratetab.db` (Benutzer `cratetab`) |
| Tägliches Backup | `cratetab-backup.timer` → `/var/lib/cratetab/backups/` (30 Tage) |
| Update | `cratetab-update` |

**Automatisch per Skript** (auf der Proxmox-Shell als root):

```sh
bash -c "$(curl -fsSL https://raw.githubusercontent.com/dertika/cratetab/main/scripts/proxmox-install.sh)"
```

Das Skript lädt das Template, prüft die Prüfsumme, legt einen unprivilegierten Container an,
startet ihn und zeigt am Ende Adresse und Admin-Passwort an. Einstellungen gehen per
Umgebungsvariable, z. B. feste IP und eigener Vereinsname:

```sh
CTID=120 IP=192.168.1.50/24 GATEWAY=192.168.1.1 CLUB_NAME="Hackspace e. V." \
  bash -c "$(curl -fsSL https://raw.githubusercontent.com/dertika/cratetab/main/scripts/proxmox-install.sh)"
```

Alle Optionen stehen oben in [`scripts/proxmox-install.sh`](scripts/proxmox-install.sh).

**Von Hand:**

1. Template in den Template-Speicher laden:
   ```sh
   cd /var/lib/vz/template/cache
   wget https://github.com/dertika/cratetab/releases/latest/download/cratetab-lxc-debian-13-amd64.tar.zst
   ```
   (Alternativ im Webinterface: *local → CT Templates → Upload*.)
2. Container anlegen, im Webinterface (*Create CT*, Template auswählen, **Unprivileged** und
   unter *Options → Features* **nesting** anhaken) oder auf der Shell:
   ```sh
   pct create 120 local:vztmpl/cratetab-lxc-debian-13-amd64.tar.zst \
     --hostname cratetab --ostype debian --unprivileged 1 --features nesting=1 \
     --cores 1 --memory 512 --rootfs local-lvm:4 \
     --net0 name=eth0,bridge=vmbr0,ip=dhcp --onboot 1 --start 1
   ```
3. Admin-Passwort setzen und Vereinsnamen eintragen:
   ```sh
   pct exec 120 -- cratetab set-admin-password admin 'ein-gutes-passwort'
   pct exec 120 -- nano /etc/cratetab/cratetab.env
   pct exec 120 -- systemctl restart cratetab
   ```

Crate Tab läuft dann auf Port 8080 des Containers. Davor gehört ein
[Reverse Proxy mit HTTPS](#reverse-proxy-mit-https). Für Port 80 direkt
`CRATETAB_LISTEN="0.0.0.0:80"` in die Konfiguration schreiben.

**Im Container** (`pct enter 120`):

```sh
systemctl status cratetab          # läuft es?
journalctl -u cratetab -f          # Logs
cratetab-backup                    # sofort ein Backup anlegen
cratetab-update                    # auf die neueste Version aktualisieren
cratetab check-balances            # Guthaben prüfen
```

`cratetab-update` lädt die neue Programmdatei von GitHub und prüft die Prüfsumme. Vorher legt
es ein Backup an. Startet die neue Version nicht, stellt das Skript die alte Programmdatei und
die Datenbank von vor dem Update wieder her. Automatische Updates: siehe [Update](#update).
Betriebssystem-Updates laufen wie in jedem Debian-Container mit `apt update && apt upgrade`.

### Variante B: LXC-Container mit Docker

1. Im Proxmox-Webinterface **Create CT**:
   - Template: *Debian 13* (vorher unter *local → CT Templates → Templates* herunterladen)
   - Ressourcen: 1 CPU-Kern, 512 MB RAM, 4 GB Disk reichen
   - **Unprivileged container** angehakt lassen
2. Vor dem ersten Start unter *Options → Features* **nesting** und **keyctl** aktivieren,
   damit Docker im Container läuft:
   ```sh
   pct set <CTID> --features nesting=1,keyctl=1
   ```
3. Container starten, Konsole öffnen und Docker installieren:
   ```sh
   apt update && apt install -y curl
   curl -fsSL https://get.docker.com | sh
   ```
4. Weiter wie im [Schnellstart](#schnellstart).

### Variante C: VM mit Docker

Wenn ihr ohnehin eine Docker-VM habt (z. B. Debian oder Ubuntu Server), installiert Docker dort
wie gewohnt und folgt dem [Schnellstart](#schnellstart). Eine VM ist stärker isoliert, braucht
aber mehr RAM als ein LXC.

### Proxmox-Backups

Proxmox-Backups (vzdump) des Containers bzw. der VM sichern Crate Tab mit. Für eine sichere,
konsistente Sicherung der Datenbank zusätzlich den Abschnitt [Backup](#backup-und-wiederherstellung)
beachten. Beim LXC-Template (Variante A) liegen die täglichen Backups im Container und sind damit
im vzdump enthalten.

### Release veröffentlichen (für Maintainer)

Ein Git-Tag `v*` startet den Workflow *Release*. Er baut die Programmdateien für amd64 und arm64
sowie das LXC-Template, testet das Template und hängt alles an ein GitHub-Release:

Reihenfolge:

1. Version in `Cargo.toml` anheben (z. B. `0.2.2`, `Cargo.lock` mit `cargo update -w`), per PR nach `main`
2. **Danach** den Tag auf `main` setzen, im Browser unter *Releases → Draft a new release* oder so:

```sh
git tag v0.2.2 && git push origin v0.2.2
```

Passt der Tag nicht zur Version in `Cargo.toml`, bricht der Workflow ab. Sonst würde sich das
Programm mit der alten Version melden, und `cratetab-update` würde es in LXC-Containern jede
Nacht erneut installieren.

## Reverse Proxy mit HTTPS

Crate Tab selbst spricht nur HTTP. Ein Reverse Proxy davor übernimmt HTTPS. Das ist nicht
optional: **Browser erlauben den Kamerazugriff nur über HTTPS** (Ausnahme `localhost`).

Der Proxy muss den Header `X-Forwarded-Proto: https` setzen. Crate Tab markiert Cookies dann
als `Secure`. Caddy, nginx und Traefik machen das standardmäßig bzw. mit einer Zeile.

**Caddy** (holt sich automatisch ein Let's-Encrypt-Zertifikat):
```
getraenke.example.org {
    reverse_proxy 127.0.0.1:8080
}
```

**nginx:**
```nginx
server {
    listen 443 ssl http2;
    server_name getraenke.example.org;
    ssl_certificate     /etc/letsencrypt/live/getraenke.example.org/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/getraenke.example.org/privkey.pem;
    client_max_body_size 64m;  # für Artikelbilder und den fnordcredit-Import

    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
    }
}
```

Läuft der Proxy auf einem anderen Rechner (z. B. ein zentraler nginx-Proxy-Manager),
ändert ihr in `docker-compose.yml` die Port-Zeile auf `"8080:8080"`.

Ein reines LAN ohne öffentliche Domain ist auch möglich. Dann braucht ihr ein eigenes Zertifikat,
z. B. von Caddy mit `tls internal`, dem die Geräte vertrauen müssen.

## Admin-Anmeldung mit Keycloak (OIDC)

Admins können sich statt mit Passwort über Keycloak (oder einen anderen OpenID-Connect-Anbieter)
anmelden. Der Passwort-Login bleibt als Notzugang immer erhalten, falls Keycloak ausfällt.

**So funktioniert die Zuordnung:**

- Ein Keycloak-Benutzer gehört zu dem Admin mit **demselben Benutzernamen**
  (`preferred_username`). Gibt es z. B. schon den Admin `admin`, ist der Keycloak-Benutzer
  `admin` derselbe Zugang. Das Passwort funktioniert dann weiterhin.
- **Niemand wird automatisch Admin.** Wer sich zum ersten Mal mit einem unbekannten
  Benutzernamen anmeldet, landet unter **Admins** als „Nicht freigeschaltet“. Ein bestehender
  Admin klickt auf „Aktivieren“, danach klappt die Anmeldung.
- Beim ersten Login wird die interne Keycloak-ID (`sub`) gespeichert. Später akzeptiert Crate
  Tab für diesen Admin nur noch genau dieses Keycloak-Konto. Wird ein Benutzername in Keycloak
  gelöscht und neu vergeben, kommt der neue Benutzer also nicht hinein.
- Beim Abmelden wird auch die Keycloak-Sitzung beendet. Sonst wäre man auf einem gemeinsam
  genutzten Gerät mit einem Klick wieder angemeldet.

**In Keycloak** (im Realm eures Vereins) unter *Clients → Create client*:

1. *Client type* `OpenID Connect`, *Client ID* z. B. `cratetab`.
2. *Client authentication* **an**, *Standard flow* an, alles andere aus.
3. *Valid redirect URIs*: `https://getraenke.example.org/admin/oidc/callback`
4. *Valid post logout redirect URIs*: `https://getraenke.example.org/admin/login`
5. Unter *Credentials* das *Client secret* kopieren.

Benutzer sollten ihren Benutzernamen in Keycloak nicht selbst ändern dürfen (*Realm settings →
Login → Edit username* aus, das ist der Standard).

**In Crate Tab** (in `docker-compose.yml` bzw. `/etc/cratetab/cratetab.env`), danach neu starten:

```
CRATETAB_PUBLIC_URL="https://getraenke.example.org"
CRATETAB_OIDC_ISSUER="https://sso.example.org/realms/verein"
CRATETAB_OIDC_CLIENT_ID="cratetab"
CRATETAB_OIDC_CLIENT_SECRET="…"
```

Auf der Admin-Anmeldung erscheint dann „Anmelden mit Keycloak“. Ist Keycloak nicht erreichbar,
startet Crate Tab trotzdem, und die Anmeldung per Passwort funktioniert weiter. Probleme stehen
im Log (`journalctl -u cratetab` bzw. `docker compose logs`).

## Kiosk auf dem Raspberry Pi

Die Anleitung bezieht sich auf **Raspberry Pi OS (Bookworm, mit Desktop)** auf einem Pi 4/5 mit
Touchscreen. Ein USB-Barcodescanner funktioniert ohne Einrichtung, weil er sich wie eine
Tastatur verhält.

1. **Bildschirmschoner aus:** `sudo raspi-config` → *Display Options* → *Screen Blanking* → *No*.
2. **Bildschirmtastatur** für die Selbstregistrierung (Namen eintippen):
   `sudo raspi-config` → *Display Options* → *On-screen Keyboard* → *Always on* bzw.
   *Enabled if no keyboard*. Für Buchungen und PINs braucht es keine Tastatur, dafür gibt es
   einen eigenen Ziffernblock.
3. **Chromium im Kiosk-Modus automatisch starten.** Unter Bookworm mit Wayland (labwc) die
   Datei `~/.config/labwc/autostart` anlegen:
   ```sh
   chromium-browser --kiosk --noerrdialogs --disable-infobars --disable-session-crashed-bubble \
     --overscroll-history-navigation=0 --check-for-update-interval=31536000 \
     https://getraenke.example.org/ &
   ```
   Auf älteren Systemen mit X11 kommt dieselbe Zeile mit `@` davor in
   `~/.config/lxsession/LXDE-pi/autostart`. Bei neueren Images heißt der Befehl nur
   `chromium`.
   Den Inkognito-Modus bitte **nicht** verwenden, sonst vergisst der Kiosk die gewählte Sprache.
4. **Kamera ohne Nachfrage erlauben** (optional, für eine Kamera am Pi). Die Datei
   `/etc/chromium/policies/managed/cratetab.json` anlegen:
   ```json
   { "VideoCaptureAllowedUrls": ["https://getraenke.example.org"] }
   ```
5. **Automatische Anmeldung** des Desktop-Benutzers aktivieren
   (`raspi-config` → *System Options* → *Boot / Auto Login*) und neu starten.

Zum Verlassen des Kiosk-Modus `Alt+F4` drücken (mit angeschlossener Tastatur) oder per SSH
`pkill chromium` ausführen.

Tipp: Der Kiosk springt nach `CRATETAB_IDLE_TIMEOUT` Sekunden ohne Eingabe zur Startseite. Dort
endet die PIN-Sitzung, damit niemand auf fremde Rechnung bucht, wenn jemand „Fertig“ vergisst.

## Kiosk in Home Assistant einbetten

Crate Tab läuft auch als Karte oder Seitenleisten-Eintrag in Home Assistant, etwa auf einem
Wandtablet mit dem HA-Dashboard. Aus Sicherheitsgründen verbietet Crate Tab das Einbetten
standardmäßig. Die Adresse, unter der Home Assistant aufgerufen wird, muss deshalb erlaubt
werden:

```bash
CRATETAB_FRAME_ANCESTORS="https://ha.example.org"
```

Mehrere Adressen werden durch Leerzeichen getrennt, z. B. zusätzlich
`http://homeassistant.local:8123`. Danach Crate Tab neu starten.

In Home Assistant eine **Webseiten-Karte** anlegen:

```yaml
type: iframe
url: https://getraenke.example.org/
aspect_ratio: 75%
```

Oder als eigener Eintrag in der Seitenleiste: *Einstellungen → Dashboards → Dashboard
hinzufügen → Webseite*.

Gut zu wissen:

- **Gleiches Protokoll:** Läuft Home Assistant über HTTPS, muss Crate Tab ebenfalls über HTTPS
  erreichbar sein, sonst blockiert der Browser die Seite als „gemischte Inhalte“.
- **PIN-Anmeldung:** Liegen Home Assistant und Crate Tab unter verschiedenen Domains,
  schicken Browser Cookies im iframe nur mit, wenn Crate Tab über HTTPS läuft (der Reverse
  Proxy muss `X-Forwarded-Proto: https` setzen). Crate Tab setzt die Kiosk-Cookies dann
  passend (`SameSite=None; Partitioned`). Am einfachsten sind zwei Subdomains derselben Domain,
  z. B. `ha.verein.de` und `getraenke.verein.de`. Mitglieder ohne PIN brauchen gar kein Cookie.
- **Kamera:** Das Scannen per Kamera funktioniert im iframe meist nicht, weil Home Assistant
  der eingebetteten Seite keinen Kamerazugriff erlaubt. Ein USB-Barcodescanner geht problemlos.
- **Admin-Bereich:** Der Link öffnet sich im eingebetteten Betrieb in einem neuen Tab.

## Backup und Wiederherstellung

Alle Daten stecken in **einer** SQLite-Datei, auch die Artikelbilder. Die Datei darf aber
**nicht einfach kopiert werden, während Crate Tab läuft**. SQLite schreibt im WAL-Modus
zusätzlich in `cratetab.db-wal`, und eine Kopie im falschen Moment kann unvollständig sein.

### Konsistente Sicherung im laufenden Betrieb

Crate Tab hat dafür einen eigenen Befehl. Er nutzt SQLites `VACUUM INTO` und erzeugt eine
in sich stimmige Kopie, auch während gebucht wird.

**LXC-Template:** Das passiert schon automatisch jede Nacht (`cratetab-backup.timer`), die Kopien
liegen in `/var/lib/cratetab/backups/`. Von dort holt man sie z. B. auf den Proxmox-Host:
`pct pull 120 /var/lib/cratetab/backups/<datei>.db /srv/backups/<datei>.db`.

**Docker:**

```sh
docker compose exec cratetab cratetab backup /data/backup-$(date +%F).db
```

Die Sicherung landet in `./data/` auf dem Host und sollte von dort an einen anderen Ort
(NAS, Cloud …) wandern. Ein Beispiel für ein tägliches Backup per Cronjob auf dem Host
(`crontab -e`), das 30 Tage aufhebt:

```cron
15 3 * * * cd /opt/cratetab && docker compose exec -T cratetab cratetab backup /data/backup-$(date +\%F).db && mv data/backup-*.db /srv/backups/cratetab/ && find /srv/backups/cratetab -name 'backup-*.db' -mtime +30 -delete
```

Alternativen mit gleicher Sicherheit:
- `sqlite3 data/cratetab.db ".backup /pfad/backup.db"` (wenn `sqlite3` auf dem Host installiert ist)
- Container kurz stoppen (`docker compose stop`), Datei kopieren, wieder starten

### Wiederherstellen

LXC-Template (im Container):

```sh
systemctl stop cratetab
cp /var/lib/cratetab/backups/cratetab-2026-10-01_031500.db /var/lib/cratetab/cratetab.db
rm -f /var/lib/cratetab/cratetab.db-wal /var/lib/cratetab/cratetab.db-shm
chown cratetab:cratetab /var/lib/cratetab/cratetab.db
systemctl start cratetab
```

Docker:

```sh
docker compose stop
cp /srv/backups/cratetab/backup-2026-10-01.db data/cratetab.db
rm -f data/cratetab.db-wal data/cratetab.db-shm
sudo chown 65532:65532 data/cratetab.db
docker compose start
```

Nach einer Wiederherstellung (oder jederzeit) prüft
`docker compose exec cratetab cratetab check-balances`, ob alle Guthaben zu den Buchungen passen.

## Update

### LXC-Template

Von Hand, auf dem Proxmox-Host:

```sh
pct exec 120 -- cratetab-update            # neueste Version
pct exec 120 -- cratetab-update v0.2.0     # bestimmte Version (auch zurück)
```

Ist die neueste Version schon installiert, tut der Befehl nichts. Sonst läuft er so ab:

1. Programmdatei laden und Prüfsumme kontrollieren
2. Backup anlegen (`/var/lib/cratetab/backups/…-vor-update.db`)
3. Dienst neu starten; Migrationen laufen dabei automatisch
4. Bis zu einer Minute auf den Start warten. Startet die neue Version nicht, kommen alte
   Programmdatei und Datenbank zurück, und der Befehl endet mit einem Fehler.
5. Skripte und systemd-Units im Container auf den Stand der neuen Version bringen
   (`cratetab install-lxc-tools`). Die Konfiguration `/etc/cratetab/cratetab.env` bleibt dabei
   unverändert.

**Automatisch:** Ein Timer prüft jede Nacht zwischen 4:30 und 5:00 Uhr, ob es eine neue Version
gibt, und installiert sie mit demselben Ablauf. Er ist aus, bis man ihn einschaltet:

```sh
pct exec 120 -- systemctl enable --now cratetab-update.timer   # einschalten
pct exec 120 -- systemctl list-timers cratetab-update.timer    # nächster Lauf
pct exec 120 -- journalctl -u cratetab-update                  # was ist passiert?
pct exec 120 -- systemctl disable --now cratetab-update.timer  # ausschalten
```

Container mit Version 0.2.0 oder älter kennen den Timer noch nicht. Dort einmal von Hand
aktualisieren und die neuen Dateien holen:

```sh
pct exec 120 -- cratetab-update
pct exec 120 -- /usr/local/lib/cratetab/cratetab install-lxc-tools
pct exec 120 -- systemctl enable --now cratetab-update.timer
```

### Docker

```sh
cd /opt/cratetab
docker compose exec cratetab cratetab backup /data/vor-update-$(date +%F).db   # Sicherheitskopie
docker compose pull
docker compose up -d
```

Datenbank-Änderungen (Migrationen) laufen beim Start automatisch. Was im Container passiert,
zeigt `docker compose logs -f`.

Image-Tags: `latest` ist die neueste veröffentlichte Version, `1.2` bzw. `1.2.3` eine feste
Version, `edge` der aktuelle Stand von `main`.

## Umzug von fnordcredit

Crate Tab übernimmt aus dem alten fnordcredit (RethinkDB) Benutzer, Guthaben, PINs, Produkte mit
Barcodes und die komplette Buchungshistorie mit Original-Zeitstempeln:

```sh
node fnordcredit-export.js fnordcredit-export                           # auf dem alten Server, siehe Doku
cratetab import-fnordcredit fnordcredit-export --dry-run                # Probelauf mit Bericht
cratetab import-fnordcredit fnordcredit-export                          # Import
```

Statt auf der Kommandozeile geht der Import auch im Browser: Admin-Bereich → **Import**,
`fnordcredit-export.tar.gz` hochladen, Bericht des Probelaufs prüfen, **Jetzt importieren**.

Der Import läuft in eine leere Datenbank (ohne Demo-Daten) oder ersetzt mit `--replace` bzw.
„Vorhandene Daten ersetzen“ die vorhandenen Benutzer, Artikel und Buchungen, nach einer
automatischen Sicherung. Alles läuft in einer Datenbank-Transaktion. Passt die Summe der Buchungen eines Benutzers nicht zu seinem alten
Kontostand, gleicht eine Korrekturbuchung die Differenz aus. Alte PINs bleiben gültig und werden
beim ersten Login auf argon2 umgestellt. Die Schritt-für-Schritt-Anleitung für LXC und Docker
und die Bedeutung aller Hinweise im Bericht stehen in
[docs/fnordcredit-import.md](docs/fnordcredit-import.md).

## Neue Sprache hinzufügen

Alle Texte stehen in `locales/<sprachcode>.ftl` im [Fluent-Format](https://projectfluent.org/).
So kommt z. B. Niederländisch dazu:

1. `locales/de.ftl` nach `locales/nl.ftl` kopieren und alle Texte rechts vom `=` übersetzen.
   Platzhalter wie `{ $name }` bleiben stehen. Die Einträge `fmt-*` oben legen das Format
   für Beträge und Daten fest.
2. Optional eine Flagge als `assets/flags/nl.svg` ablegen. Ohne Flagge erscheint nur das
   Kürzel „NL“.
3. Neu bauen (`cargo build --release` bzw. Docker-Image bauen). Die Sprache erscheint dann
   automatisch in der Flaggenleiste.
4. `cargo test` prüft, ob die neue Datei alle Schlüssel enthält und keine unbekannten
   Platzhalter benutzt.

**Ohne Neubauen:** Die `.ftl`-Datei in einen Ordner legen, diesen in den Container einhängen
und `CRATETAB_LOCALES_DIR` darauf setzen. Dateien dort ergänzen neue Sprachen oder
überschreiben einzelne Texte der eingebauten Sprachen. Fehlende Schlüssel stehen beim Start
als Warnung im Log.

## Hilfsbefehle

```sh
cratetab                                    # Server starten (Standard)
cratetab healthcheck                        # Gesundheitscheck (nutzt Docker automatisch)
cratetab backup <ziel.db>                   # konsistente Sicherung
cratetab seed-demo                          # Demo-Daten in leere Datenbank
cratetab check-balances [--repair]          # Guthaben aus Buchungen nachrechnen
cratetab set-admin-password <name> <pw>     # Admin-Passwort vergessen? Hiermit neu setzen
cratetab import-fnordcredit <ordner> [--dry-run] [--replace]   # Daten aus fnordcredit übernehmen
cratetab --version                          # Version anzeigen
```

Nur im LXC-Container und als root (macht `cratetab-update` nach jedem Update selbst):

```sh
/usr/local/lib/cratetab/cratetab install-lxc-tools   # Skripte und systemd-Units auffrischen
```

Im Docker-Container wird `docker compose exec cratetab` davorgesetzt, im LXC-Template läuft `cratetab …` direkt
in der Container-Konsole (`pct enter <id>`). Der Endpunkt `/health`
liefert `ok`, solange die Datenbank erreichbar ist.

## Entwicklung

Voraussetzung ist Rust (stable, mindestens 1.88): <https://rustup.rs>

```sh
CRATETAB_SEED_DEMO=true CRATETAB_ADMIN_PASSWORD=admin123 cargo run
cargo test                                   # Tests (Buchungslogik, Übersetzungen, HTTP)
cargo clippy --all-targets -- -D warnings    # Linter
cargo fmt                                    # Formatierung
```

### Wo finde ich was?

```
src/
  main.rs        Start und Hilfsbefehle (backup, healthcheck …)
  lib.rs         Überblick über die Module, Aufbau des Anwendungszustands
  config.rs      Umgebungsvariablen
  db.rs          Datenbankverbindung, Migrationen, Backup, Zeitstempel
  money.rs       Beträge (immer Cent!) einlesen und formatieren
  ledger.rs      Buchungslogik: Kauf, Aufladung, Korrektur, Storno ← das Herzstück
  users.rs       Mitglieder und PINs
  articles.rs    Artikel, Barcodes, Übersetzungen, Bilder
  admins.rs      Admin-Zugänge
  sessions.rs    Anmeldesitzungen
  oidc.rs        Admin-Anmeldung über OpenID Connect (Keycloak)
  password.rs    argon2
  i18n.rs        Übersetzungen (Fluent)
  seed.rs        Demo-Daten
  fnordcredit.rs Import aus fnordcredit (RethinkDB-Export)
  web/
    mod.rs       Router, Seitenkontext, Fehlerbehandlung, Sicherheits-Header
    kiosk.rs     Kiosk-Seiten
    admin.rs     Admin-Bereich
    lang.rs      Sprachumschaltung
templates/       HTML-Templates (Askama, Jinja-ähnliche Syntax)
locales/         Übersetzungen (*.ftl)
assets/          CSS, JavaScript, Logo, Flaggen, htmx, zxing
migrations/      Datenbankschema (SQL, wird beim Start automatisch eingespielt)
tests/           Tests
packaging/lxc/   Bau des Proxmox-LXC-Templates (systemd-Dienst, Backup, Update, Auto-Update-Timer)
scripts/         proxmox-install.sh: Container auf dem Proxmox-Host anlegen
docs/            weitere Doku, u. a. zum Umzug von fnordcredit
```

Eine Datenbankänderung bekommt eine neue Datei `migrations/0002_beschreibung.sql`.
Bereits veröffentlichte Migrationen werden nie geändert.

## Drittanbieter

- [htmx](https://htmx.org) 2.0.11 (BSD-0-Clause), `assets/vendor/htmx.min.js`
- [@zxing/browser](https://github.com/zxing-js/browser) 0.2.1 (MIT, enthält @zxing/library, Apache-2.0),
  `assets/vendor/zxing-browser.min.js`

Die Lizenztexte liegen jeweils daneben in `assets/vendor/`.
