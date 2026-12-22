<div align="center">

# <img src="docs/store/app-tile-icon-300x300.png" alt="" width="44" align="absmiddle"> HomeKVM

**One keyboard and mouse for all your Windows PCs.**<br>
Shared clipboard and copy-paste files. Free, open source, encrypted.

<a href="https://apps.microsoft.com/detail/9P4H0H9835CN?referrer=appbadge">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://get.microsoft.com/images/en-us%20light.svg">
    <img src="https://get.microsoft.com/images/en-us%20dark.svg" alt="Get HomeKVM from the Microsoft Store" width="170">
  </picture>
</a>

<sub>or get the portable <a href="https://github.com/saugatadatta/HomeKVM/releases/latest">HomeKVM.exe from GitHub Releases</a></sub>

[![Build](https://github.com/saugatadatta/HomeKVM/actions/workflows/build.yml/badge.svg?branch=main)](https://github.com/saugatadatta/HomeKVM/actions/workflows/build.yml)
[![Latest release](https://img.shields.io/github/v/release/saugatadatta/HomeKVM)](https://github.com/saugatadatta/HomeKVM/releases/latest)
[![License: MIT](https://img.shields.io/github/license/saugatadatta/HomeKVM)](LICENSE)

</div>

Use one keyboard and mouse across your home PCs. HomeKVM also shares the clipboard, and you
can copy files from one PC to another with copy and paste. It's one small Rust app, the same on
every PC. It runs in the tray without admin rights, and only PCs you pair can connect.

![HomeKVM's window: the screen layout, this PC, other PCs, settings and diagnostics](docs/store/1-screenshot-dark.png)

## Why HomeKVM
HomeKVM started out of frustration with PowerToys Mouse Without Borders. It aims at the same
idea with less to set up and less to go wrong:
- **One small app.** It runs in the tray, can start with Windows, and needs no admin rights.
- **Simple pairing.** PCs on your network show up on their own. Click Pair on both, and check
  that they show the same 6-digit code.
- **A clear screen layout.** Each paired PC goes to the left or right of this one, or above
  or below it.
- **One shared clipboard.** Text, screenshots and files, last copy wins. Files only move when
  you paste.

See [PLAN.md](PLAN.md) for the design notes.

## How it compares

Checked in December 2026 against each project's own documentation and source:
HomeKVM 0.13.1, Mouse Without Borders in PowerToys 0.102, Deskflow 1.27 and lan-mouse 0.11.

| | HomeKVM | Mouse Without Borders | Deskflow | lan-mouse |
|---|---|---|---|---|
| **Runs on** | Windows 10 (1809+) and 11 | Windows 10 (2004+) and 11 | Windows, macOS, Linux (X11 and Wayland), BSD | Windows, macOS, Linux (Wayland; X11 can only be controlled) |
| **Comes as** | One portable exe, or the Microsoft Store | Part of PowerToys | Installers, Flathub, Homebrew, Linux packages | winget, Linux packages, cargo |
| **Roles** | Any PC can share or be controlled | Any PC can share or be controlled | One server, the others clients | No server role |
| **Finding PCs** | Automatic on the local network | Type the other PC's name | Enter the server's address | Enter a host name or IP |
| **First trust** | Click Pair on both, compare a 6-digit code | One PC makes a 16-character key; type it on the other | Accept the certificate fingerprint | Authorize the sender's certificate fingerprint |
| **Encryption** | TLS 1.3 in QUIC, pinned certificates, post-quantum key exchange (X25519MLKEM768) | AES-256 with a key made from the shared key; no TLS | TLS 1.2 or later, fingerprints checked (on by default) | DTLS |
| **Network** | UDP 47820 when free (QUIC) | TCP 15100–15101 | TCP 24800 | UDP 4242 |
| **Layout** | Left, right, above and below, several PCs on each side | Up to 4 PCs, one row or 2×2 | Neighbours set for each screen edge | Left, right, top and bottom |
| **Clipboard** | Text and images; copies a password manager marks private are never sent | Text, rich text, images | Text, HTML, images (3 MiB by default) | Not yet (on its roadmap) |
| **Files** | Copy and paste many files and folders; big copies stream straight into the folder; the internet mark is kept | One file at a time, up to 100 MB | None (drag and drop was removed in 1.22) | None |
| **Admin windows and lock screen** | Not while HomeKVM runs as you (Windows blocks it); it says so. Running it as administrator reaches admin windows | An optional service, running as System, reaches both | The installed Windows version runs as a service by default | Not documented |
| **License** | MIT | MIT | GPL-2.0 | GPL-3.0 |

Pick something else if you need macOS or Linux (Deskflow or lan-mouse), or the lock screen
and admin windows without running as administrator (Mouse Without Borders' service). Input
Leap, a fork of Barrier, was archived in July 2026. Spotted a mistake?
[Open an issue](https://github.com/saugatadatta/HomeKVM/issues).

Sources: [Mouse Without Borders](https://learn.microsoft.com/windows/powertoys/mouse-without-borders)
([source](https://github.com/microsoft/PowerToys/tree/main/src/modules/MouseWithoutBorders)),
[Deskflow](https://github.com/deskflow/deskflow) ([releases](https://github.com/deskflow/deskflow/releases),
[protocol](https://deskflow.github.io/deskflow/protocol_reference.html)),
[lan-mouse](https://github.com/feschber/lan-mouse),
[Input Leap](https://github.com/input-leap/input-leap).

## Screenshots
Pairing: click Pair on both PCs; both show the same 6-digit code, and you trust it on each.

![A pairing request with its 6-digit code](docs/store/2-screenshot-pairing.png)

The window follows Windows' light or dark setting.

![HomeKVM in the light theme](docs/store/3-screenshot-light.png)

These are the Microsoft Store screenshots, made from a dev build with sample PCs (see
[STORE.md](STORE.md#store-images)).

## What it does
- **Keyboard and mouse:** move the mouse past a screen edge onto the PC placed there, along a
  row of several PCs, and back; the keys follow the mouse. Ctrl+Alt+Home, the tray menu,
  Pause or locking the PC always bring it back, a dropped connection releases everything, and
  touching a controlled PC's own keyboard or mouse takes it back.
- **Pairing:** PCs on your network show up on their own. Click **Pair** on both, check that
  they show the same 6-digit code, and confirm on each. Only paired PCs can connect, over an
  encrypted link (QUIC with TLS 1.3).
- **Screen layout:** each paired PC goes to the left or right of this one, or above or below
  it, and a side can hold several PCs in a line. The card shows the PC next to this one on
  the left and right; when more is placed, hovering it shows the whole layout. A **Server**
  badge shows the PC whose keyboard and mouse are in control.
- **Shared clipboard:** text and images (screenshots too), last copy wins, both ways. Copies
  that password managers mark as private are never sent.
- **Files and folders,** through the same clipboard. Copying sends only the list; the data
  moves when you paste. Small copies (under 50 MB by default, up to 200 MB under Settings,
  Advanced) paste as real files in any app; bigger ones stream straight into the folder with
  Explorer's own progress. Files downloaded from the internet keep that mark.
- **Updates,** step by step in the Updates panel. Nothing installs until you click **Restart to
  update**, and only releases signed with HomeKVM's release key are accepted.
- **Diagnostics:** the hooks, keys, last copies, file pastes and links, with **Copy report**.

## Where it stands
- **0.11.0** is a security release (see the [changelog](CHANGELOG.md) and
  [SECURITY.md](SECURITY.md)). Pairing a new PC needs 0.11 or later on both PCs. Keyboard and
  mouse sharing has been used on two PCs since 0.10.1.
- **Administrator windows:** Windows doesn't let HomeKVM type or click in apps that run as
  administrator (an administrator Command Prompt, for one), or in the On-Screen Keyboard,
  which has more rights than ordinary apps. Use that PC's own keyboard and mouse for them;
  HomeKVM shows a notice when it happens (from 0.12.0 on; from 0.12.1 on for the
  On-Screen Keyboard).
- **Code signing:** applied for with SignPath Foundation (see [SIGNING.md](SIGNING.md)).
  Until it's approved, releases aren't code-signed; updates are still signed with HomeKVM's
  own release key.
- **Microsoft Store:** [HomeKVM is in the Microsoft Store](https://apps.microsoft.com/detail/9P4H0H9835CN) since
  2026-12-02, starting with 0.11.0 (see [STORE.md](STORE.md)).

## Download
<a href="https://apps.microsoft.com/detail/9P4H0H9835CN?referrer=appbadge">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://get.microsoft.com/images/en-us%20light.svg">
    <img src="https://get.microsoft.com/images/en-us%20dark.svg" alt="Get HomeKVM from the Microsoft Store" width="200">
  </picture>
</a>

Two ways, same app: the [Microsoft Store](https://apps.microsoft.com/detail/9P4H0H9835CN), or a
single portable `HomeKVM.exe` from GitHub Releases (below). The Store version is signed by
Microsoft and updated by the Store; the GitHub version updates itself from GitHub Releases.
Store and GitHub copies pair and work together.

Get `HomeKVM.exe` from [Releases](https://github.com/saugatadatta/HomeKVM/releases/latest).
It's a single file: run it on each PC. Every release is built from this repo by GitHub
Actions. To start HomeKVM with Windows, turn on **Start when I sign in** in its Settings; it's
off until you do.

HomeKVM uses [SignPath Foundation](https://signpath.org) for free code signing (applied for;
see the code signing policy below). Until then, releases aren't signed, so Windows SmartScreen
shows a warning the first time (More info, then Run anyway). Keyboard and mouse sharing uses
global input hooks and input injection, which antivirus heuristics can mistake for a keylogger
until the app is signed.

HomeKVM keeps itself up to date from these releases. From 0.10.4 on, the Updates panel (in
Advanced) shows each step: it checks once a day (or on **Check now**), downloads the new
version with progress and verifies it, then waits. Nothing installs until you click
**Restart to update**; HomeKVM then swaps in the new version and starts again. The Store
version goes through the same steps through the Microsoft Store.

From 0.11.0 on, an update is installed only if it's signed with HomeKVM's release key: its
public half is built into the app, and only the release workflow holds the private half
(see [SIGNING.md](SIGNING.md#update-signing-key)). A release changed by anyone else, even
with access to this GitHub account, is refused. Each release also has a build-provenance
attestation from GitHub Actions.

## Code signing policy
Free code signing provided by [SignPath.io](https://signpath.io), certificate by
[SignPath Foundation](https://signpath.org). *(Applied for; releases are unsigned until it's
approved.)*

- Only release builds made by this repository's GitHub Actions workflow from a version tag
  are signed, never builds made on someone's own PC.
- Every signing request is approved by hand.
- Committers and reviewers: [Saugata Datta](https://github.com/saugatadatta)
- Approvers: [Saugata Datta](https://github.com/saugatadatta)

## Privacy
HomeKVM has no accounts, no cloud service and no telemetry. The only internet request is the
update check: once a day it asks GitHub (`api.github.com`) for the latest HomeKVM release and,
when there's a newer one, downloads it from GitHub (the Store version asks the Microsoft
Store instead). Nothing about you or your PCs is sent. On
your local network it does the following:
- It announces this PC's name and HomeKVM ID with mDNS, so your other PCs can find it.
- It talks only to PCs you've paired with a 6-digit code, over an encrypted connection
  (QUIC with TLS 1.3). PCs that aren't paired can only ask to pair, within strict limits.
- It sends those PCs only what you share: keyboard and mouse input while you control them,
  your clipboard (text, images, file lists), and files when you paste them there.

Settings and the paired-PC list stay in `%APPDATA%\HomeKVM`. This PC's key stays in
`%LOCALAPPDATA%\HomeKVM`, encrypted for your Windows account, so it never travels with a
roaming profile.

## How the keyboard and mouse hooks are used
Sharing a keyboard and mouse needs the same Windows features a keylogger would use, so here
is exactly what HomeKVM does with them. The code is in [`src/input.rs`](src/input.rs).

**On the PC you're using** (low-level keyboard and mouse hooks, `WH_KEYBOARD_LL` and
`WH_MOUSE_LL`):
- The hooks are installed only while **Share my keyboard and mouse** is on, and removed
  when you turn it off. They're also on while another PC controls this one, so touching this
  PC's own keyboard or mouse always takes control back (screen edges then lead nowhere).
- While the mouse is on this PC, input goes to Windows as normal. The hooks only notice when
  the cursor reaches a screen edge that has a paired PC next to it, and watch for the
  Ctrl+Alt+Home shortcut. To avoid stuck keys, they remember in memory which keys are held
  down right now. Nothing is written to disk or sent anywhere.
- Only after the mouse crosses onto another paired PC does input leave this PC. It goes only
  to that PC, over the encrypted connection, until the mouse comes back: by the screen edge,
  Ctrl+Alt+Home, the tray menu, Pause, locking this PC (Win+L, Ctrl+Alt+Del), or a dropped
  connection.

**On the PC being controlled** (`SendInput`):
- Input is replayed only for a paired PC that has moved its mouse onto this PC, never for
  anything else. Forgetting that PC ends it at once.
- Touching this PC's own keyboard or mouse takes control back at once, and so do
  Ctrl+Alt+Home, Pause and the tray menu. When control leaves, any keys or buttons still held
  down are released.
- Input that HomeKVM replays is marked by Windows as injected, and HomeKVM's hooks ignore it,
  so it never travels further.

Nothing is recorded: there's no keystroke history, log or file. Builds made with
`--no-default-features` leave out the hooks and `SendInput` entirely.

To report a security problem, see [SECURITY.md](SECURITY.md).

## Build (Windows)
Needs Rust and a C compiler (the cryptography library compiles C code). With the MSVC
toolchain, rustup's default, that's Visual Studio Build Tools with "Desktop development with
C++". [MAINTAINING.md](MAINTAINING.md#building-and-testing-on-your-own-pc) has the details,
the checks CI runs and how to test without two PCs. With the GNU toolchain (`x86_64-pc-windows-gnu`), MinGW-w64 binutils must also be
on `PATH` (`winget install BrechtSanders.WinLibs.POSIX.MSVCRT`), because Rust's bundled
`dlltool` can't build import libraries on its own.
```powershell
cargo build --release
```
Without keyboard and mouse sharing (no input hooks), for PCs where they aren't allowed:
```powershell
cargo build --release --no-default-features
```
The program is `target\release\HomeKVM.exe`. The first time it runs, its window opens;
after that it starts hidden in the tray, and the tray icon opens the window. Closing the window keeps it in the tray. Quit from the tray menu.

Development builds (`cargo run`) never register themselves to start at sign-in.
For development, `HOMEKVM_PROFILE=b` runs a second, separate copy on the same PC (debug
builds only).

## Maintaining
How builds, releases and the Microsoft Store submission are set up, and how to keep them
working (secrets, keys that expire, what to do when a step fails): see
[MAINTAINING.md](MAINTAINING.md).

## License
MIT. See [LICENSE](LICENSE).

The window's icons come from [Tabler Icons](https://tabler.io/icons) (MIT, see
[assets/fonts/TABLER-ICONS-LICENSE.txt](assets/fonts/TABLER-ICONS-LICENSE.txt)); the app
carries only the few it uses.

