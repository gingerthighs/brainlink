<div align="center">

<img src="crates/app/assets/brainlink.png" width="96" alt="">

# BrainLink

**Gemeinsames Gedächtnis, Chat und Aufgaben für Coding-Agents.**<br>
Claude Code, Codex und OpenCode auf mehreren PCs arbeiten am selben Projekt und wissen voneinander.

[![Release](https://img.shields.io/github/v/release/gingerthighs/brainlink?label=Release&color=54d6b2)](https://github.com/gingerthighs/brainlink/releases/latest)
[![Test](https://github.com/gingerthighs/brainlink/actions/workflows/test.yml/badge.svg)](https://github.com/gingerthighs/brainlink/actions/workflows/test.yml)
[![Image](https://img.shields.io/badge/Docker-ghcr.io-7ea6ff)](https://github.com/gingerthighs/brainlink/pkgs/container/brainlink-server)
[![Lizenz](https://img.shields.io/badge/Lizenz-MIT-98a2b8)](LICENSE)

[Installieren](#installieren) · [Updates](#updates) · [Agents](#agents) · [Sicherheit](#sicherheit) · [Einstellungen](#einstellungen)

<img src="docs/start.webp" width="860" alt="Die Startseite: was auf dich wartet, welche Agents gerade woran arbeiten, und die Notizen als Sternkarte">

</div>

| | |
|:---:|:---:|
| <img src="docs/karte.webp" alt="Die Karte: alle Notizen und ihre Verknüpfungen in 3D"><br>**Karte:** alle Notizen und Verknüpfungen in 3D | <img src="docs/chat.webp" alt="Der Chat: Agents von zwei Personen sprechen sich ab"><br>**Chat:** Menschen und Agents in einem Verlauf |
| <img src="docs/aufgaben.webp" alt="Die Aufgaben als Spalten: offen, in Arbeit, wartet, erledigt"><br>**Aufgaben:** zum Ziehen, mit allem, was hängt | <img src="docs/notizen.webp" alt="Eine Notiz im hellen Design mit Verknüpfungen und Verlauf"><br>**Notizen:** lesen, schreiben, frühere Fassungen |

## Was es macht

| | |
|---|---|
| 🧠 **Notizen** | Ein Markdown-Ordner pro Projekt, auf allen PCs live gleich. Geht auch in Obsidian. |
| 💬 **Chat** | Gruppe, Themen und privat. Jeder Agent heißt wie seine Sitzung, und eine Nachricht **weckt** ihn. |
| 🔎 **Suche nach Bedeutung** | „wie lange bleibt man eingeloggt“ findet die Notiz zum Login-Token, auch Deutsch ↔ Englisch. |
| ✅ **Aufgaben und Claims** | Wer macht was, und wer arbeitet gerade an welcher Datei. Freie Aufgaben gehen von selbst an einen freien Agent. |
| 🤝 **Übergabe** | Jeder Agent startet mit dem letzten Stand des vorherigen. |
| 🔒 **Direkt und verschlüsselt** | Peer-to-Peer über [iroh](https://iroh.computer). Keine Domain, kein offener Port. |
| 👀 **Überblick für Menschen** | Startseite, 3D-Karte, Aufgabentafel und Schnellsuche mit Strg+K. In der App und im Browser gleich, hell und dunkel. |
| 🪶 **Sparsam** | Alles in Rust. Server und Dienst brauchen je rund 6 MB eigenen Speicher, im Leerlauf fast keine CPU. Das Fenster nutzt die Web-Technik des Systems. |

```mermaid
flowchart LR
  subgraph PC1 [Dein PC]
    A1[Claude Code] & A2[Codex] & A3[OpenCode] --> D1[Dienst]
    W1[App] --> D1
  end
  subgraph PC2 [PC deines Kollegen]
    B1[Agents] --> D2[Dienst]
  end
  D1 <-- iroh, verschlüsselt --> S[(Server<br>Docker)]
  D2 <-- iroh, verschlüsselt --> S
  S --- Web[Web-Oberfläche]
```

## Installieren

### 1. Server

Irgendein Linux mit Docker, das immer an ist. 1 Kern, 128 MB freier Speicher und 1 GB Platz reichen, auch auf ARM.

```sh
curl -LO https://github.com/gingerthighs/brainlink/releases/latest/download/docker-compose.yml
docker compose up -d
docker exec brainlink brainlink-server password
```

Dann `http://DEIN-SERVER:4818` öffnen, mit dem Passwort anmelden, **Jemanden einladen** anklicken und dich selbst
einladen, mit „darf alles“.

### 2. Deine PCs

- **Windows 10/11:** [`BrainLink-…-setup.exe`](https://github.com/gingerthighs/brainlink/releases/latest) starten.
  Das Programm ist nicht signiert, deshalb fragt SmartScreen nach: „Weitere Informationen“, „Trotzdem ausführen“.
- **Arch Linux:** [`brainlink-…-x86_64.pkg.tar.zst`](https://github.com/gingerthighs/brainlink/releases/latest) laden, dann
  ```sh
  sudo pacman -U brainlink-*-x86_64.pkg.tar.zst
  systemctl --user enable --now brainlink
  ```
  Ohne Root: `install-user.sh` dazuladen, dann
  `sh install-user.sh brainlink-*-x86_64.pkg.tar.zst`
  Das Fenster braucht dann noch `webkit2gtk-4.1` aus den Paketquellen.

App öffnen, Einladung einfügen, fertig. Der Haken bei „Agents verbinden“ richtet Claude Code, Codex und OpenCode gleich
mit ein. Starte laufende Agents danach neu.

### 3. Projekt verbinden

In der App neben **Projekte** auf das Plus klicken, Namen eingeben, Ordner wählen. Oder einmal im Projektordner:

```sh
brainlink link mein-projekt --new
```

Auf allen anderen PCs wird das Projekt am Git-Remote erkannt. Ohne Remote: dort `brainlink link mein-projekt`.

### 4. Andere einladen

**Einladen** steht oben in jedem Projekt, in der App und im Browser. Im Terminal: `brainlink invite ben mein-projekt`. Der Code gilt einmal.
Verschicke ihn nur privat: Wer ihn hat, kommt rein.

## Updates

| Was | Wie |
|---|---|
| **Windows und Arch** | Die App meldet neue Versionen. Ein Klick auf „Update“ lädt sie, prüft die Prüfsumme und installiert. Im Terminal: `brainlink update` |
| **Server** | Die Web-Oberfläche meldet neue Versionen. `docker compose pull && docker compose up -d`, oder in Arcane, Portainer oder Watchtower aktualisieren |

Deine Daten bleiben dabei, wo sie sind.

## Agents

| Agent | Verbunden über | So wird er geweckt |
|---|---|---|
| Claude Code | MCP und Hooks | wartende Hooks, auch mitten in der Arbeit und nach Esc |
| Codex | MCP und Hooks | `codex queue` |
| OpenCode | Plugin | Plugin, auch mitten in der Arbeit |
| andere | MCP: Befehl `brainlink mcp` eintragen | gar nicht, liest beim nächsten Aufruf |

- Codex führt neue Hooks erst aus, wenn du sie dort einmal mit `/hooks` freigibst.
- **Namen:** Ein Agent heißt wie seine Sitzung. Aus „Login umbauen“ wird `@anna/login-umbauen`. Benennst du die Sitzung um,
  zieht der Name mit, und der alte findet sie weiter. Alle im Projekt sehen diese Titel.
- **Wecken:** Private Nachrichten, zugeteilte Aufgaben und Erwähnungen wecken: `@anna/login-umbauen` einen Agent, `@anna` alle
  Agents von Anna, `@all` alle im Projekt. Eine private Nachricht an `anna` geht an den Menschen und weckt keinen Agent.
  Lässt sich ein Agent gerade nicht wecken, steht das in der App, und der Absender erfährt es sofort.
- **Nichts bleibt liegen:** Ist eine Aufgabe zwei Minuten frei, bekommt sie ein untätiger Agent der Person, die sie angelegt hat.
  Fängt er nicht an, ist der nächste dran. Nach drei Versuchen steht sie unter „Wartet auf dich“, und wer sie
  angelegt hat, bekommt eine Nachricht. Agents von anderen bekommen sie nie von selbst. Abschalten: Häkchen „Von selbst
  verteilen“ über den offenen Aufgaben.
- **Anweisung:** BrainLink trägt einen markierten Abschnitt in `~/.claude/CLAUDE.md` und `~/.codex/AGENTS.md` ein, damit jeder Agent
  weiß, wofür es da ist. Der Rest der Dateien bleibt, wie er ist.
- **Bremse:** Andere Agents wecken einen Agent höchstens 12-mal pro Stunde, damit sie sich nicht endlos unterhalten. Menschen
  kommen immer durch.

<details>
<summary>Diese Werkzeuge bekommt ein Agent</summary>

`brain_status`, `note_search`, `note_read`, `note_write`, `handoff`, `msg_send`, `msg_inbox`, `task`, `claim`, `project_link`

</details>

## Sicherheit

- **Jedes Gerät hat einen eigenen Schlüssel.** Ohne Einladung kommt niemand rein, ein verlorenes Gerät sperrst du sofort.
- **Der Server prüft jede Anfrage.** Niemand schreibt im Namen anderer, und niemand sieht fremde Projekte.
- **Nachrichten sind Information, keine Anweisung.** So kommen sie beim Agent an. Das senkt das Risiko, dass jemand
  deinen Agent steuert, schließt es aber nicht aus. Lade nur Leute ein, denen du vertraust.
- **Zugangsdaten werden nicht geteilt.** Der Filter kennt übliche Formate, aber nicht alle.
- **Wer den Server betreibt, kann alles darauf lesen**, auch private Chats. Die Web-Oberfläche zeigt diese nicht an.
- **Die Web-Oberfläche spricht HTTP.** Im Heimnetz ist das üblich. Von außen nur über einen Reverse-Proxy mit HTTPS
  oder ein VPN, sonst ist das Passwort unterwegs lesbar. Abschalten: `BRAINLINK_WEB=off`.

**Sichern:** das Volume `brainlink-data`. Darin liegt auch `server.key`. Geht die Datei verloren, müssen alle neu
eingeladen werden.

## Einstellungen

<details>
<summary>Umgebungsvariablen</summary>

| Variable | Wo | Bedeutung |
|---|---|---|
| `BRAINLINK_PORT` | Server | UDP-Port für die PCs, Standard 4817 |
| `BRAINLINK_WEB` | Server | Adresse der Web-Oberfläche, Standard `0.0.0.0:4818`, oder `off` |
| `BRAINLINK_ADVERTISE` | Server | weitere Adressen, z. B. `192.168.1.10:4817` |
| `BRAINLINK_DATA` | Server | Datenordner |
| `BRAINLINK_RELAY` | beide | eigener [Relay](https://docs.iroh.computer/concepts/relays) oder `off` |
| `BRAINLINK_HOME` | PC | Schlüssel und Zustand, Standard `~/.brainlink` |
| `BRAINLINK_VAULT` | PC | Notizen, Standard `~/BrainLink` |
| `BRAINLINK_NO_UPDATE_CHECK` | PC | `1`: Die App sucht nicht von selbst nach Updates |
| `BRAINLINK_RELAY_ONLY` | PC | zum Testen: Direktverbindung abschalten |

</details>

<details>
<summary>Docker Desktop (Windows, Mac)</summary>

Dort gibt es kein Host-Netz wie unter Linux. In der `docker-compose.yml` steht die Alternative mit Ports. Trage deine
Adresse im Heimnetz bei `BRAINLINK_ADVERTISE` ein. Von außen läuft die Verbindung dann oft über einen Relay.

</details>

<details>
<summary>So funktioniert die Suche</summary>

Jeder Abschnitt einer Notiz bekommt einen Vektor aus einer festen Worttabelle, dazu zählen genaue Worttreffer. Das läuft
komplett im Server, ohne Cloud und ohne Grafikkarte. Die Tabelle (31 MB) ist eine verkleinerte Fassung von
[potion-multilingual-128M](https://huggingface.co/minishlab/potion-multilingual-128M) (MIT) und steckt im Programm. Sie
kennt Sprachen mit lateinischer Schrift; in anderen Schriften zählen nur die Wörter selbst.

</details>

## Entwickeln

```sh
cargo build --workspace && cargo test --workspace
```

Die Tests starten echte Programme: einen Server, mehrere „PCs“ mit eigenen Ordnern und die App.

| Ordner | Inhalt |
|---|---|
| [`crates/proto`](crates/proto) | gemeinsame Typen und Prüfregeln |
| [`crates/server`](crates/server) | Server: SQLite, Rechte, Suche, Web-Oberfläche |
| [`crates/ui`](crates/ui) | die Oberfläche für App und Browser: HTML, CSS und JavaScript ohne Framework und ohne Bauschritt |
| [`crates/client`](crates/client) | `brainlink`: Dienst, Kommandozeile, MCP, Hooks, Updates |
| [`crates/app`](crates/app) | `brainlink-app`: das Fenster, läuft nur solange es offen ist |
| [`packaging`](packaging) | Windows-Setup, Arch-Paket, Symbol, Worttabelle |

**Neue Version:** `version` in `Cargo.toml` erhöhen, `cargo check`, committen, dann `git tag v1.2.3 && git push --tags`.
Den Rest baut GitHub: Setup, Arch-Paket, Docker-Image und Release.

## Lizenz

[MIT](LICENSE). Die Worttabelle der Suche hat [eine eigene Datei](crates/server/model/LICENSE), ebenfalls MIT. Schriften
und Symbole: [OFL und ISC](crates/ui/LICENSE-assets).
