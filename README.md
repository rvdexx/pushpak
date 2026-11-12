<div align="center">

<img src="assets/pushpak-mark.png" alt="Pushpak lotus logo" width="150">

# Pushpak

**One terminal board for all of your work, run by Claude Code workers.**

Pushpak collects open work from GitHub, Jira, Slack and Gmail, ranks it into cards,<br>
and runs each card you pick as its own Claude Code worker. You watch and approve from one place.

![macOS](https://img.shields.io/badge/macOS-only-111111?logo=apple&logoColor=white)
![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-b7410e?logo=rust&logoColor=white)
![Claude Code](https://img.shields.io/badge/built%20for-Claude%20Code-d97757)
![tmux](https://img.shields.io/badge/runs%20in-tmux-1bb91f?logo=tmux&logoColor=white)

[Features](#features) · [Quick start](#quick-start) · [How it works](#how-it-works) · [Phone app](#phone-app) · [Settings](#settings)

<br>

<img src="assets/screenshots/board-approval.png" alt="The Pushpak board with an approval popup over the lanes" width="100%">

</div>

## Why Pushpak

A normal work day is spread over many tabs: pull requests waiting for review, Jira tickets, Slack
questions and email. Claude Code can do much of this work, but each task needs its own window, and
you must keep checking each window.

Pushpak puts all of it on one board:

1. **It finds the work.** A refresh reads your sources and ranks what needs you, with a reason.
2. **It starts the work.** Press Enter on a card. A Claude Code worker starts in its own tmux
   session, with a drafted brief and its own git worktree.
3. **It keeps you in control.** Workers report their progress to the board. Outward actions, such
   as a Slack message, a PR review or a `git push`, wait for your approval.

The name comes from the Pushpaka Vimana, the flying chariot that carries its riders wherever they
need to go.

## Features

| Feature | What you get |
|---|---|
| 🗂️ **One ranked inbox** | GitHub, Jira, Slack and Gmail become cards with a reason and a drafted brief. A refresh never makes duplicates. |
| 🤖 **One worker per card** | Each card runs Claude Code in its own tmux session and git worktree. Extra picks wait in a queue. |
| ✋ **Approvals you can read** | Slack sends, Jira writes, `gh pr merge` and `git push` stop and show you the exact draft. Approve, deny with a note, or edit first. |
| 🎚️ **Three autonomy modes** | ASK FIRST, AUTOPILOT and AUTONOMOUS, per board or per card. |
| 🧭 **Live progress** | Lanes for Needs you, Running, Queued, Review and Done, with a live view of each worker's screen. |
| 🗃️ **Boards** | Keep "Work" and "Personal" apart, each with its own repos, sources, timer and color. |
| 📱 **Phone app** | Approve, reply and start work from your iPhone over Tailscale. |
| 🔄 **Several Claude accounts** | Spread work over accounts with claude-swap. Pushpak switches when one gets near its limit. |

<p align="center">
  <img src="assets/screenshots/board.png" alt="A running worker selected on the board, with its details and its live screen" width="100%">
  <br>
  <sub>A running card: its details on the left, and the worker's live screen on the right.</sub>
</p>

## Requirements

- **macOS.** Pushpak keeps tokens and passwords in the macOS Keychain. It does not run on Linux or
  Windows yet.
- **Rust 1.85 or newer**, to build it (`rustup update`).
- **Claude Code**, installed as `claude` and signed in.
- **tmux.** Every worker runs in its own tmux session (`brew install tmux`).
- **GitHub CLI**, installed as `gh` and signed in with `gh auth login`.
- **Claude connectors** for the sources you want: Slack, Atlassian (Jira) and Gmail, connected in
  your claude.ai settings. This is the easiest setup, because each connector signs in through your
  browser. A source you do not connect shows as unreadable; turn it off in `collector.sources`.
  Gmail and Slack can also be read directly (see [Slack token](#slack-token) and
  [Gmail sign-in](#gmail-sign-in)).
- **Optional:** Ghostty, to open workers in their own window (`w`), and Tailscale, for the phone
  app.

> [!NOTE]
> Each Claude account has its own connectors. If you use [several Claude accounts](#claude-accounts),
> connect Slack, Atlassian and Gmail on every account that runs refreshes.

## Quick start

```sh
cargo install --path .
pushpak init          # writes ~/.config/pushpak/config.toml
$EDITOR ~/.config/pushpak/config.toml
pushpak               # opens the board in this terminal; it does not need to run inside tmux
```

The new config starts empty of personal details. Fill in these first, or set them later in
Settings:

```toml
[collector]
about_me = "I am Sam, a developer at Acme. GitHub login samdev. I work on acme/webapp."
skill_hints = "/pr-ready <n> to drive my PR to merge, /resolve-comments for review feedback"

[gmail]
account = "sam@acme.com"

[repos."acme/webapp"]
path = "~/code/webapp"
base = "main"
worktrees = "~/code/webapp.wt"
```

- `about_me` tells the ranking run who you are and which repos and people matter.
- `skill_hints` names your own Claude Code skills and when to use them. Workers get the right
  one in their first prompt. Leave it empty if you have no skills.
- `account` is the Gmail address the board reads and links to.
- Each `[repos]` entry is a local clone where code cards can start. You can also add these in
  Settings → Projects.

Then press `r` to run the first refresh.

### Keys

| Key | What it does |
|---|---|
| `←` `→` `↑` `↓` | Move between cards |
| `Enter` | Start the card, or open its running worker |
| `n` / `N` | Add your own card (`N` keeps it in the Inbox) |
| `e` | Edit the brief |
| `w` | Open the worker in a new Ghostty window |
| `x` / `d` | Stop the worker / mark the card done |
| `t` / `T` | Change the autonomy of the board / of one card |
| `a` | Show all approvals |
| `r` / `R` | Refresh this board / every board |
| `[` `]` `1`-`9` `B` | Switch boards |
| `/` | Filter the board |
| `,` | Settings |
| `?` | All keys |
| `q` | Quit (workers keep running) |

### Opening a worker

Inside the board press `?` for keys. Enter on a running card opens that worker in the board's own
window. Tmux prefix then `b` brings the board back; the worker keeps running. `w` opens the worker
in a new Ghostty window instead, and `open_in = "new_window"` makes that the default for Enter (the
command comes from `open_command`, where `{session}` is the worker's session name). While you are
in a worker, other workers' approvals wait on the board. When the board itself runs inside tmux,
Enter switches your tmux client to the worker instead. While such a board runs, prefix then `b` in a
pushpak worker session switches back to the board, and keeps its usual meaning everywhere else;
the board puts your original `b` binding back when it quits. Prefix then `d` is left alone and
detaches as usual.

## How it works

```mermaid
flowchart LR
    subgraph Sources
        GH[GitHub]
        JI[Jira]
        SL[Slack]
        GM[Gmail]
    end
    Sources -->|refresh| R[Ranking run<br/>claude -p, read only]
    R --> B[(Board<br/>ranked cards)]
    B -->|Enter| W1[Worker<br/>tmux + worktree]
    B -->|Enter| W2[Worker<br/>tmux + worktree]
    W1 -->|status, links| B
    W2 -->|status, links| B
    W1 -. outward action .-> A{Approval}
    A -->|y| OUT[Slack, Jira, GitHub]
    B <--> P[Phone app]
```

- **Collect and rank.** `r` (and every `refresh_minutes` during `work_hours`) runs one headless
  `claude -p` in `dontAsk` permission mode with only read tools allowed. It reads your connectors
  (Slack, Atlassian, Gmail) and `gh`, and returns ranked items with a reason and a drafted worker
  brief. The header shows the cost of the last refresh. Cards merge by a stable id
  (`github:owner/repo#n`, `jira:KEY`, `slack:channel:ts`, `gmail:thread`), so a refresh never
  duplicates a card, keeps briefs you edited, and drops untouched inbox cards whose work is gone.
- **Run.** Enter on a card starts a detached tmux session (`pushpak-<title>-<tag>`; set
  `session_prefix` to change `pushpak`) running Claude Code with the brief. `tmux ls` lists them. Code cards for a
  repo listed under `[repos]` get their own git worktree on a `pushpak/<slug>` branch from the
  repo's base branch. Other cards for a known repo run in the repo checkout. Cards without a repo
  run in one shared scratch folder (trust it once). At `max_workers`, new picks queue and start when
  a worker finishes.
- **Your own cards.** `n` opens `$EDITOR`. Write a rough idea, save and close. The card appears
  at once (tagged `ME`) while one short headless `claude -p` call, with no tools, turns the idea
  into a title, a kind, a repo and a worker prompt. It keeps every detail you wrote, and tells the
  worker to find out or ask about anything unclear. When the prompt is ready, the worker starts (or
  queues at `max_workers`). `N` does the same but leaves the card in Inbox, so you can read the
  prompt, edit it with `e`, and start it with Enter. If drafting fails, the card keeps your idea
  as its brief. A refresh never changes or removes your own cards. Drafting uses the light model,
  Haiku 5.5 (`collector.light_model`, default `claude-haiku-5-5`), so it is quicker and cheaper
  than the refresh. Set `light_model` to another model to change it. The refresh keeps using
  `collector.model`.
- **Report.** Each worker gets per-card Claude Code hooks and a small `pushpak` MCP server
  (`report_status`, `report_link`). Both talk to the board over a Unix socket. Lanes: Needs you,
  Running, Queued, Review, Inbox, Stopped, Failed, Done.
- **New moves.** When a card moves into Running, Needs you or Review, its border turns orange with
  a `NEW` tag and the time it moved, and the column header counts it ("✦ 2 new"). The mark clears
  when you move the cursor onto the card, open or start it, or answer its approval. A cursor that
  was already resting on the card does not clear it. Moves you make yourself are not marked, and
  the mark is kept in the database, so moves made while the board was closed show too.
- **Approve.** Every tool call passes a PreToolUse gate. In ASK FIRST mode, outward actions (Slack
  sends, Jira and Confluence writes, `gh pr merge|comment|review|create`, `git push`, and the rest
  of `[outward]` in the config) wait for you. A popup opens over the board as soon as one arrives.
  It shows the exact draft and the choices: `y` approves, `n` denies with a note the worker reads,
  `e` edits the draft and approves the edited version, `o` opens the worker, and `Esc` hides the
  popup until the next approval arrives. Arrows and Enter pick a choice too, and Tab moves to the
  next approval when several wait. The approvals panel (`a`) still lists them all. `t` cycles the
  mode of the board you are on: ASK FIRST, then AUTOPILOT (the worker drives everything and only Slack sends and
  scheduled Slack messages wait for you, set by `autopilot_asks` in `[outward]`), then AUTONOMOUS
  (nothing waits). `T` overrides one card. If the board is not running, the gate falls
  back to Claude's own prompt in the worker window.
- **Refresh keeps cards current.** Every card that is not Done goes back to the ranking run with
  its link and the outside state last seen. The run checks each one again and returns its current
  state ("now" in the detail panel). A change (new review comments, red CI, someone else merging
  it) is logged on the card. For a card you edited or started, it is also added to the end of the
  brief and of the worker's `brief.md`, and workers are told to read the end of that file again
  before any outward action. A card that has not started gets a freshly drafted brief.
- **Done.** A worker reporting done moves its card to Review. A refresh moves a card to Done when
  nothing is left for you (PR merged or closed, ticket closed, thread answered), whoever did it, or
  press `d`. If a worker is still running on that card, the board tells you instead, and `x`
  stops it.
- **Board closed.** Workers keep running. Their reports go to an outbox file, and the board applies
  them when it opens again. While the board is closed, only outward actions wait for approval,
  in the worker's own window.

## Boards

A board is a separate view of your work with its own repos, sources, autonomy, refresh timer and
color. For example, "Work" reads your company repos, Jira and Slack, and "Personal" reads your own
repos and Gmail. With one board, Pushpak looks and works as before.

- **Main board.** The board named `main` always exists. It uses the top-level config, and it keeps
  every card from before boards existed. It cannot be deleted.
- **Who owns a card.** A card from a repo goes to the board that has that repo on. A repo can be
  on only one board. Main has every repo that no other board has. A card without a repo (Slack,
  Gmail, Jira) goes to the first board whose refresh finds it.
- **Refresh.** Each board refreshes on its own timer and reads only its own sources and repos.
  Refreshes run one at a time. `r` refreshes the board you are on, and `R` queues every board. A
  board's refresh never removes or changes another board's cards.
- **Autonomy.** A card's own mode wins, then the board's mode, then the global mode. `t` changes the
  board you are on. On main, `t` changes the global mode.
- **Workers.** `max_workers` is the limit for the whole Mac. A board can set a lower limit. A card
  waits in Queued when either limit is full, and the queue event says which one.
- **Approvals stay global.** The popup, the approvals panel and phone notifications show every
  board's approvals, with the board name in front.
- **Switching.** The strip under the header shows each board with its card count, a `⚑` count of
  cards and approvals that need you, and `↻` while it refreshes. `[` and `]` go to the previous
  or next board, `1`-`9` jump to a board, and `B` opens a picker. Each board keeps its own
  selected card.
- **Filters.** `/` opens a quick filter in the footer that narrows the board as you type. Words
  match the title, repo and id. `src:`, `repo:`, `kind:` and `state:` match one field, and a `-`
  in front leaves matches out (`src:github -repo:docs`). Enter keeps the filter, and Esc clears
  it. A board can also have a saved filter. Both must match. Lane headers show how many cards
  each filter hides. Board counts and approvals ignore filters.

```toml
[boards.work]
name = "Work"
color = "teal"
repos = ["acme/web", "acme/api"]
sources = ["github", "jira", "slack"]
autonomy = "autopilot"
refresh_minutes = 20
max_workers = 2
jira_jql = "assignee = currentUser() AND resolution = Unresolved"
filter = "-state:done"
```

Colors: `lotus` (the default), `blue`, `teal`, `violet`, `rose`, `amber`, `lime`, `coral`, `slate`. Every key is
optional. A board without `sources` reads the same sources as main. A board can also set
`work_hours`, `slack_queries`, `gmail_query` and `extra_instructions`. Use `[boards.main]` to give
main a name and color.

## Settings

Press `,` (or `S`) on the board to open Settings. Every change is saved to `config.toml` at once
and applies without a restart. Your comments and any keys Pushpak does not know stay in the file.

- **General:** max workers, refresh interval, work hours, where Enter opens a worker, Chrome for
  workers, what happens after a computer restart, colours and symbols, "about me", skill hints for
  workers, and extra instructions for the ranking run.
- **Autonomy:** the global mode (the same one `t` switches) and the list of tools Autopilot still
  asks about.
- **Models:** the worker model, the refresh model, and the light model for titles and drafts.
- **Projects:** the repos Pushpak can start code cards in.
  - **Add:** choose "+ Add project" and type the folder of a local clone. Pushpak reads the GitHub
    name from `origin`, the base branch from `origin/HEAD` (or uses `main`), and puts worktrees in
    a `.wt` folder beside the clone.
  - **Edit:** open a project with Enter to change its GitHub name, folder, base branch or worktree
    folder.
  - **Remove:** press Enter twice on Remove. Only the config entry goes. The folder, its worktrees
    and its branches stay on disk.

- **Boards:** add, edit and delete boards. "+ Add board" asks for a name and picks a free color.
  Open a board with Enter to change its name, color, autonomy, refresh timer, worker limit, repos,
  sources, saved filter, Jira JQL, Gmail query and extra instructions. Delete (Enter twice)
  removes Inbox cards nobody edited and moves every other card to main. It waits while the board
  has running workers or open approvals. The list warns when two boards share a color or read the
  same source.
- **Sources:** where cards come from: GitHub, Atlassian (Jira), Slack and Gmail.
  - Each source has its own on/off switch (`space`). A source that is off is not read, and the
    refresh does not get its tools.
  - `t` tests a source. GitHub runs `gh auth status`. Gmail reads the inbox once with your sign-in.
    Slack, Atlassian and the Gmail connector are tested by the light model calling one read-only
    tool, which costs about a cent.
  - Each refresh also updates the status. A source the refresh could not read turns red, and
    the sidebar shows `!`.
  - Atlassian can use the "Atlassian" or the "Atlassian Rovo" connector (`[atlassian] connector`).
    Approvals hold Jira writes from every Atlassian connector, whichever one you pick.
  - Gmail sign-in (app password or Google) runs `pushpak auth gmail` in the paused terminal, so the
    password never passes through the board. Sign out deletes both from the Keychain.
  - Slack can be read with the claude.ai connector or with your own Slack token
    (`[slack] mode = "connector" | "token"`). See "Slack token" below.

- **Accounts:** which Claude account new workers and refreshes use. See "Claude accounts" below.
- **Apps:** optional tools Pushpak can use. Each one shows if it is installed. Enter installs a
  missing app, or updates one that is installed, in the paused terminal. Today the only app is
  claude-swap, which installs with `uv tool install claude-swap`.
- **Phone:** the phone web app. Turn it on or off, change the port, set the allowed Tailscale
  login, and turn notifications on or off. `t` sends a test notification. See "Phone app" below.

Keys: `↑↓` move, `←→` change, `Enter` edit, `t` test a source or send a test notification, `Tab`
or `1`-`9` change section, `Esc` back.

### Terminals other than Ghostty

The board paints its own dark background, so it looks the same on light and dark terminal themes.
With **Colours** and **Symbols** on Auto, Pushpak picks what the terminal can show:

| Terminal | Colours | Symbols |
|---|---|---|
| Ghostty, iTerm2, WezTerm, kitty | full colour | rich (lotus, icons) |
| VS Code | full colour | plain |
| Other terminals that set `COLORTERM=truecolor` | full colour | plain |
| Terminal.app and anything else | 256 colours | plain |

Inside tmux, Pushpak looks for the outer terminal's markers (for example `GHOSTTY_RESOURCES_DIR`
or `LC_TERMINAL=iTerm2`). If colours look washed out inside tmux in a full-colour terminal, turn
on 24-bit colour in tmux and restart the tmux server:

```
set -as terminal-features ",*:RGB"
```

You can always force a choice in Settings > General, or in `config.toml`:

```toml
[terminal]
colors = "auto"   # auto | truecolor | 256
symbols = "auto"  # auto | rich | plain
```

## Claude accounts

This lets you spread your work over several Claude accounts, so one account does not reach its
limits while the others stay unused. It needs [claude-swap](https://pypi.org/project/claude-swap/)
(`cswap`), which keeps the accounts signed in and reports their usage. Without claude-swap, Pushpak
uses your normal Claude login, and nothing else changes.

1. Install claude-swap from Settings → Apps, or run `uv tool install claude-swap`.
2. Add your accounts with `cswap` (see its help).
3. In Settings → Accounts, press Enter on the account to use. `A` on the board moves to the next
   account.

How it works:

- New workers and refreshes start as `cswap run <email> -- claude …`. This uses that account in
  that one process only. Your default login and other terminals do not change.
- A running worker keeps the account it started on. Pushpak saves the account on the card, so a
  resumed worker finds its session again.
- The top bar shows the active account and its 5-hour and 7-day usage. The numbers turn yellow at
  70% and red at the switch level.
- When the active account reaches `switch_at` (95% by default) in either window, Pushpak switches
  to the least-used account whose usage is known, and shows a banner. It waits at least 10 minutes
  between automatic switches. If every account is near its limit, it stays and tells you once.
- An account whose login expired in claude-swap shows "sign in again". Pushpak never switches to
  it by itself. Run `cswap` and sign that account in again.
- Each account has its own claude.ai connectors. A refresh on an account without the Slack or
  Atlassian connector marks that source red in Settings → Sources.
- Keep claude-swap's own `cswap auto` off. It switches the global login, which would move the
  account under workers that run on the default login.

```toml
[accounts]
enabled = true
auto_switch = true
switch_at = 95
poll_minutes = 5
# cswap_command = "~/.local/bin/cswap"
# names = { "me@example.com" = "work" }
```

## Slack token

With a token, Pushpak searches Slack itself and gives the refresh the messages as data. The
refresh then does not get the Slack connector tools at all. Workers still post to Slack only
through the connector, and every send still needs your approval.

1. Open https://api.slack.com/apps and create an app from scratch in your workspace.
2. Under OAuth & Permissions, add the User Token Scope `search:read`.
3. Install the app to the workspace. Your admin may need to approve it.
4. Copy the User OAuth Token (it starts with `xoxp-`), then run `pushpak auth slack`, or use
   Settings → Sources → Slack → Slack token. Settings switches Slack to the token for you.

Pushpak checks the token with `auth.test` and a test search before it saves it in the macOS
Keychain (service `pushpak-slack`). Each refresh runs the searches in `[slack] queries` (by default
mentions of you, `<@{me}>`, and direct messages, `to:me`) over the last `lookback_hours` (48), and
keeps the newest `max_messages` (40). If the token stops working, that refresh uses the connector
and Settings shows Slack in red. `pushpak auth slack --logout` deletes the token.

## Gmail sign-in

Pushpak can read Gmail itself, so the ranking run does not need the claude.ai Gmail connector.
It reads only: it opens the inbox read-only and never marks mail as read.

### With an app password (no Google Cloud console needed)

1. Make sure 2-Step Verification is on for your Google account.
2. While signed in as `gmail.account`, open https://myaccount.google.com/apppasswords, create an
   app password named "pushpak", and copy the 16 letters.
3. Run:

```sh
pushpak auth gmail --imap     # paste the app password at the hidden prompt
pushpak auth status
```

Pushpak checks the password against `imap.gmail.com` before it saves anything, and keeps it in the
macOS Keychain (service `pushpak-gmail-imap`). If the app passwords page says the setting is not
available, your Workspace admin has turned app passwords or IMAP off.

An app password opens the whole mailbox, not only reading. Pushpak itself only reads, but revoke
the password at the same page if you stop using pushpak.

### With Google OAuth (needs a Desktop OAuth client)

If someone with Google Cloud access creates a Desktop app OAuth client (Gmail API enabled, audience
Internal) and gives you its JSON file, save it as `~/.config/pushpak/google-client.json` and run
`pushpak auth gmail`. This asks only for `gmail.readonly` and keeps the token in the Keychain
(service `pushpak-gmail`). It refuses a sign-in as any account other than `gmail.account`.

### What a refresh does with mail

It reads the threads that match `gmail.query` (unread or starred inbox threads from the last 3
days, without promotions, social, updates and forums), up to `gmail.max_threads`, and hands them
to the ranking run as data. IMAP is used first, then OAuth. With neither, the ranking run uses the
Gmail connector if `gmail` is in `collector.sources`. A failed read, or any source the ranking run
could not reach, shows on the board after the refresh, so an unreadable source never looks like an
empty one.

`pushpak auth gmail --logout` removes both saved sign-ins.

## Phone app

Pushpak can serve a small web app for your phone. It shows the board, the approvals and the live
screen of each worker. From the phone you can approve or deny, start, stop and close cards, reply
to a worker, add a card, refresh, and change autonomy or account. It only works while the board
(`pushpak`) is open on the Mac.

With more than one board, the board's name and color show at the top. Tap the name to switch.
The phone remembers its own board, separate from the Mac. The Board tab has a filter box and
source chips, and it follows the board's saved filter. The Inbox shows approvals from every
board, each with its board name. Boards are created and edited only on the Mac.

<p align="center">
  <img src="assets/screenshots/phone.png" alt="The phone app: the Home screen and an approval in the Inbox" width="560">
</p>

The app is reachable only through your Tailscale network. Pushpak listens on `127.0.0.1` only,
and Tailscale Serve passes requests to it.

### Set it up

1. Run `pushpak web setup`. It reads your Tailscale name and login, writes them to the `[web]`
   section of the config, and turns the app on.
2. Run the command it prints once. Pushpak never runs it for you:
   `tailscale serve --bg --https=443 http://127.0.0.1:7878`
3. Restart the board.
4. On the iPhone, open the printed `https://<mac>.<tailnet>.ts.net` address in Safari. Choose
   Share, then "Add to Home Screen". Open it from the home screen.
5. In the app, open Settings and turn on notifications. iPhone allows notifications only for an
   app opened from the home screen.

### Config

```toml
[web]
enabled = true
port = 7878
host = "your-mac.your-tailnet.ts.net"
allowed_login = "you@example.com"
push = true
```

### Security

- Every request must come through Tailscale Serve with the `Tailscale-User-Login` header equal to
  `allowed_login`. Other requests get 403.
- The `Host` header must equal `host`. This stops a web page in a browser on the Mac from talking
  to the port.
- Every change (POST) must send the page token. A new token is made each time the board starts.
- A reply is typed into the worker as plain text, so the shell never reads it as a command.
- Notifications are signed with a key kept in the Keychain (`pushpak-webpush`). They hold only a
  card title and a short line.

## Files

| What | Where |
|---|---|
| Config | `~/.config/pushpak/config.toml` |
| Cards, events, approvals | `~/.local/share/pushpak/pushpak.db` (SQLite) |
| Socket, outbox, per-card hook, MCP and brief files | `~/.local/state/pushpak/` |

Set `PUSHPAK_HOME=/some/dir` to keep everything under one folder instead (useful for testing).

Pushpak was called cockpit before. On its first start it moves the old cockpit folders to the new
paths and leaves a link at each old path, so workers started under the old name keep reporting to
the board.

## Other commands

- `pushpak refresh`: run one collect-and-rank pass for each board, in turn, and print the result.
- `pushpak demo`: add four demo cards.
- `pushpak web setup`: set up the phone app. See "Phone app".
- `pushpak hook <event>` and `pushpak mcp --card <id>`: used by workers; you do not run these.

## Development

```sh
cargo test
cargo clippy
```
