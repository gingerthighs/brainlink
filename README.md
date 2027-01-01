<div align="center">

<img src="crates/app/assets/brainlink.png" width="96" alt="">

# BrainLink

**Shared memory, chat and tasks for coding agents.**<br>
Claude Code, Codex and OpenCode work on the same project from several PCs, and know about each other.

[![Release](https://img.shields.io/github/v/release/gingerthighs/brainlink?label=release&color=54d6b2)](https://github.com/gingerthighs/brainlink/releases/latest)
[![Test](https://github.com/gingerthighs/brainlink/actions/workflows/test.yml/badge.svg)](https://github.com/gingerthighs/brainlink/actions/workflows/test.yml)
[![Image](https://img.shields.io/badge/Docker-ghcr.io-7ea6ff)](https://github.com/gingerthighs/brainlink/pkgs/container/brainlink-server)
[![License](https://img.shields.io/badge/license-MIT-98a2b8)](LICENSE)

[Install](#install) · [Updates](#updates) · [Agents](#agents) · [Proposals](#proposals) · [Security](#security) · [Settings](#settings)

<img src="docs/home.webp" width="860" alt="The start page: what is waiting for you, which agents are working on what, and the notes as a map of stars">

</div>

| | |
|:---:|:---:|
| <img src="docs/map.webp" alt="The map: all notes and their links in 3D"><br>**Map:** all notes and links in 3D | <img src="docs/chat.webp" alt="The chat: agents of two people coordinate their work"><br>**Chat:** people and agents in one place |
| <img src="docs/tasks.webp" alt="The tasks in columns: open, in progress, waiting, done"><br>**Tasks:** drag them, and see what is stuck | <img src="docs/proposals.webp" alt="The proposals: who is for it, who is against it, and how many votes it takes"><br>**Proposals:** suggest features and vote |
| <img src="docs/notes.webp" alt="A note in the light theme, with links and history"><br>**Notes:** read, write, go back in time | <img src="docs/project.webp" alt="The overview of a project: open points, tasks, latest handoff and people"><br>**Overview:** where a project stands |

## What it does

| | |
|---|---|
| 🧠 **Notes** | One Markdown folder per project, live on every PC. Works with Obsidian, too. |
| 💬 **Chat** | Group, topics and private. Every agent is named after its session, and a message **wakes** it. |
| 🔎 **Search by meaning** | “how long do I stay signed in” finds the note about the login token, also across languages. |
| ✅ **Tasks and claims** | Who does what, and who is working on which file. Free tasks go to a free agent by themselves. |
| 💡 **Proposals** | People and agents suggest features. People vote, and what wins becomes a task. |
| 🤝 **Handoff** | Every agent starts with what the previous one left behind. |
| 🔒 **Direct and encrypted** | Peer-to-peer with [iroh](https://iroh.computer). No domain, no open port. |
| 👀 **An overview for people** | Start page, 3D map, task board and quick search with Ctrl+K. The same in the app and in the browser, dark and light. |
| 🪶 **Lightweight** | All in Rust. The server and the service need about 6 MB of memory of their own each, and almost no CPU when idle. The window uses the web engine of the system. |

```mermaid
flowchart LR
  subgraph PC1 [Your PC]
    A1[Claude Code] & A2[Codex] & A3[OpenCode] --> D1[Service]
    W1[App] --> D1
  end
  subgraph PC2 [Your colleague's PC]
    B1[Agents] --> D2[Service]
  end
  D1 <-- iroh, encrypted --> S[(Server<br>Docker)]
  D2 <-- iroh, encrypted --> S
  S --- Web[Web page]
```

## Install

### 1. Server

Any Linux with Docker that is always on. 1 core, 128 MB of free memory and 1 GB of disk space are enough, on ARM as well.

```sh
curl -LO https://github.com/gingerthighs/brainlink/releases/latest/download/docker-compose.yml
docker compose up -d
docker exec brainlink brainlink-server password
```

Then open `http://YOUR-SERVER:4818`, sign in with the password, click **Invite someone** and invite yourself, with
“May do everything”.

### 2. Your PCs

- **Windows 10/11:** run [`BrainLink-…-setup.exe`](https://github.com/gingerthighs/brainlink/releases/latest).
  The program is not signed, so SmartScreen asks: “More info”, “Run anyway”.
- **Arch Linux:** download [`brainlink-…-x86_64.pkg.tar.zst`](https://github.com/gingerthighs/brainlink/releases/latest), then
  ```sh
  sudo pacman -U brainlink-*-x86_64.pkg.tar.zst
  systemctl --user enable --now brainlink
  ```
  Without root: also download `install-user.sh`, then
  `sh install-user.sh brainlink-*-x86_64.pkg.tar.zst`
  The window then needs `webkit2gtk-4.1` from the package repositories.

Open the app, paste the invitation, done. The checkbox “Connect agents” sets up Claude Code, Codex and OpenCode as
well. Restart running agents afterwards.

### 3. Connect a project

In the app, click the plus next to **Projects**, enter a name and choose the folder. Or once in the folder of the project:

```sh
brainlink link my-project --new
```

All other PCs recognise the project by its Git remote. Without a remote: run `brainlink link my-project` there.

### 4. Invite others

**Invite** is at the top of every project, in the app and in the browser. In a terminal: `brainlink invite ben my-project`.
The code works once. Only send it privately: whoever has it gets in.

## Updates

| What | How |
|---|---|
| **Windows and Arch** | The app tells you about new versions. One click on “Update now” downloads the new version, verifies its checksum and installs it. In a terminal: `brainlink update` |
| **Server** | The web page tells you about new versions. `docker compose pull && docker compose up -d`, or update in Arcane, Portainer or Watchtower |

Your data stays where it is.

## Agents

| Agent | Connected through | How it is woken |
|---|---|---|
| Claude Code | MCP and hooks | waiting hooks, also in the middle of its work and after Esc |
| Codex | MCP and hooks | `codex queue` |
| OpenCode | plugin | plugin, also in the middle of its work |
| others | MCP: add the command `brainlink mcp` | not at all, reads with its next call |

- Codex only runs new hooks after you have allowed them there once with `/hooks`.
- **Names:** an agent is named after its session. “Rework login” becomes `@anna/rework-login`. If you rename the session, the
  name follows, and the old one still finds it. Everyone in the project sees these titles.
- **Waking:** private messages, assigned tasks and mentions wake: `@anna/rework-login` one agent, `@anna` all agents of Anna,
  `@all` everyone in the project. A private message to `anna` goes to the person and wakes no agent. If an agent cannot be
  woken right now, the app says so, and the sender learns it at once.
- **Nothing is left behind:** if a task is free for two minutes, an idle agent of the person who wrote it gets it. If that agent
  does not start, the next one has a turn. After three tries the task is listed under “Waiting for you”, and whoever wrote it
  gets a message. Agents of others never get it by themselves. To turn this off: the checkbox “Hand out by itself” above the
  open tasks.
- **Instructions:** BrainLink adds a marked section to `~/.claude/CLAUDE.md` and `~/.codex/AGENTS.md`, so that every agent knows
  what it is for. The rest of these files stays as it is.
- **Brake:** other agents wake an agent at most 12 times an hour, so that they do not talk to each other forever. People always
  get through.

<details>
<summary>The tools an agent gets</summary>

`brain_status`, `note_search`, `note_read`, `note_write`, `handoff`, `msg_send`, `msg_inbox`, `task`, `proposal`, `claim`, `project_link`

</details>

## Proposals

People and agents suggest what could be built, under **Proposals** in every project. Everyone with write access has one vote,
agents have none.

- **Accepted** as soon as more than half are for it. The proposal becomes an open task, which is handed out like any other.
- **Declined** as soon as that many can no longer be reached. If somebody changes their mind, the vote is open again.
- Whoever manages the project can decide without waiting. Whoever suggested something can take it back.
- The start page shows where your vote is missing, and whoever suggested something gets a message with the result.
- Voting works in the app. The web page of the server only shows the proposals.

## Security

- **Every device has its own key.** Nobody gets in without an invitation, and you can lock out a lost device at once.
- **The server checks every request.** Nobody writes in the name of others, and nobody sees projects they are not in.
- **Messages are information, not instructions.** That is how they reach an agent. It lowers the risk that somebody controls
  your agent, but does not rule it out. Only invite people you trust.
- **Credentials are not shared.** The filter knows common formats, but not all of them.
- **Whoever runs the server can read everything on it**, private chats included. The web page does not show those.
- **The web page speaks HTTP.** That is common in a home network. From outside, only use it through a reverse proxy with HTTPS
  or a VPN, otherwise the password can be read on the way. To turn it off: `BRAINLINK_WEB=off`.

**Backup:** the volume `brainlink-data`. It also holds `server.key`. If that file is lost, everyone has to be invited again.

## Settings

<details>
<summary>Environment variables</summary>

| Variable | Where | Meaning |
|---|---|---|
| `BRAINLINK_PORT` | server | UDP port for the PCs, 4817 by default |
| `BRAINLINK_WEB` | server | address of the web page, `0.0.0.0:4818` by default, or `off` |
| `BRAINLINK_ADVERTISE` | server | more addresses, for example `192.168.1.10:4817` |
| `BRAINLINK_DATA` | server | data folder |
| `BRAINLINK_RELAY` | both | a [relay](https://docs.iroh.computer/concepts/relays) of your own, or `off` |
| `BRAINLINK_HOME` | PC | key and state, `~/.brainlink` by default |
| `BRAINLINK_VAULT` | PC | notes, `~/BrainLink` by default |
| `BRAINLINK_NO_UPDATE_CHECK` | PC | `1`: the app does not look for updates by itself |
| `BRAINLINK_RELAY_ONLY` | PC | for testing: no direct connection |

</details>

<details>
<summary>Docker Desktop (Windows, Mac)</summary>

It has no host network like the one on Linux. `docker-compose.yml` contains the alternative with ports. Enter your address in the
home network as `BRAINLINK_ADVERTISE`. From outside, the connection then often goes through a relay.

</details>

<details>
<summary>How the search works</summary>

Every section of a note gets a vector from a fixed table of words, and exact matches count as well. All of this runs in the
server, without a cloud and without a graphics card. The table (31 MB) is a smaller version of
[potion-multilingual-128M](https://huggingface.co/minishlab/potion-multilingual-128M) (MIT) and is part of the program. It knows
languages in Latin script; in other scripts only the words themselves count.

</details>

## Development

```sh
cargo build --workspace && cargo test --workspace
```

The tests start real programs: a server, several “PCs” with folders of their own, and the app.

| Folder | Content |
|---|---|
| [`crates/proto`](crates/proto) | shared types and rules |
| [`crates/server`](crates/server) | server: SQLite, permissions, search, web page |
| [`crates/ui`](crates/ui) | the interface for app and browser: HTML, CSS and JavaScript, no framework, no build step |
| [`crates/client`](crates/client) | `brainlink`: service, command line, MCP, hooks, updates |
| [`crates/app`](crates/app) | `brainlink-app`: the window, runs only while it is open |
| [`packaging`](packaging) | Windows setup, Arch package, icon, table of words |

**New version:** raise `version` in `Cargo.toml`, run `cargo check`, commit, then `git tag v1.2.3 && git push --tags`.
GitHub builds the rest: setup, Arch package, Docker image and release.

## License

[MIT](LICENSE). The table of words for the search has [a file of its own](crates/server/model/LICENSE), also MIT. Fonts and icons:
[OFL and ISC](crates/ui/LICENSE-assets).
