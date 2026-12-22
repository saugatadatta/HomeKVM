# Changelog

What changed in each HomeKVM version. Every release on GitHub shows its section from
this file, and a release build stops if the new version has no section here yet.

## [0.13.2]

### Changed
- Newer libraries: Windows API bindings (windows 0.101), encryption (rustls 0.23.49),
  finding PCs on the network (mdns-sd 0.23), tokio 1.54.2, serde 1.0.230, serde_json
  1.0.157 and rcgen 0.14.12.
- The first connection message now carries both the post-quantum and the classic key
  share, so a PC on an older HomeKVM agrees on X25519 without an extra round trip.

## [0.13.1]

### Fixed
- A pairing request no longer makes the window taller: it sits at the top of the Other
  PCs list, and the list scrolls under it.
- The window no longer changes size while another PC is using this one: "… is using
  this PC" is on the This PC card's title line now (hover it for how to take it back).

## [0.13.0]

### Added
- PCs can sit above and below this one, not just left and right. Choose Above or Below in
  a PC's menu in Other PCs, and the mouse crosses through the top or bottom edge of the
  screen. Each side can hold several PCs in a line, one beyond the other.
- The Screen layout card keeps its size: it shows the PC next to this one on the left and
  right as before, and a small hint names what else is placed ("1 above · +1 left").
  Hover the card to see the whole layout; when it's bigger than the pop-out, it glides
  with the mouse. With nothing more placed, the card is just the row, as before.

### Changed
- Connections between PCs use post-quantum key exchange (X25519MLKEM768, through the
  aws-lc-rs library), so traffic recorded today stays private even against future quantum
  computers. A PC still on 0.12 or older connects as before (X25519).
- The top and bottom edges switch PCs only when a PC is placed there, so an auto-hidden
  taskbar and windows snapped to the top keep working. A PC placed above or below needs
  HomeKVM 0.13 or later; its menu says so for an older one.

## [0.12.1]

### Fixed
- The administrator-window notice didn't show for the On-Screen Keyboard, or for other
  windows that have more rights than HomeKVM without running as administrator. HomeKVM
  now compares rights the way Windows does (integrity levels), so it says so for those
  too: “On-Screen Keyboard” runs with more rights than HomeKVM.

## [0.12.0]

### Added
- Windows doesn't let HomeKVM type or click in apps that run as administrator (an
  administrator Command Prompt, for one). Until now those keys just disappeared. Now a
  small notice on that PC's screen says so: use that PC's own keyboard and mouse for that
  window. It shows once per window each time control comes over, never takes the
  keyboard from the window in front, and hides itself after 15 seconds. "Don't show this
  again" turns these notices off.
- On the PC you sit at: when a window that runs as administrator has the keyboard, the
  mouse can't move to the next PC. A notice now says so, and to click another window
  first.
- Diagnostics: on the PC you sit at, the Keys line says when keys went into an
  administrator window on the other PC and weren't typed (needs 0.12 on both PCs).

### Fixed
- Microsoft Store version: the taskbar icon no longer sits on a blue square; it shows on
  its own, like the GitHub version's.

### Changed
- Newer libraries: the window (egui 0.38), the tray icon (tray-icon 0.28), encryption
  (rustls 0.23.47) and finding PCs on the network (mdns-sd 0.22.1).

## [0.11.1]

### Changed
- The very first start opens HomeKVM's window, so you see it right after installing it
  (from the Store or GitHub). After that it starts in the tray as before; click the tray
  icon to open it.
- The list of other PCs: when more PCs are found than fit, the list fills its box and a
  round arrow floats over its faded edge (down, and up once you've scrolled), with a
  tooltip. Click it or use the mouse wheel. The window keeps its size however many PCs
  there are.
- Newer window library (egui 0.37) and Windows API bindings (windows 0.62). Text looks
  very slightly different.

## [0.11.0]

A security release. Update every PC: pairing needs 0.11 on both PCs.

### Security
- Files pasted from another PC are checked: a file list with any name that could reach
  outside the paste folder (a drive, `..`, a network path, a device name) is refused.
- Pairing can't be tricked anymore: the code is made from both PCs' random values, and the
  PC that starts commits to its value before it sees the other one.
- Updates from GitHub must be signed with HomeKVM's release key, which is built into the
  app. Versions like `-rc1`, drafts and prereleases are ignored, and the download is
  checked again right before it's installed.
- PCs that aren't paired can only ask to pair, within strict limits on connections,
  messages, memory and time; links always close cleanly.
- A paired PC that controls this one can always be taken back: by touching this PC's
  keyboard or mouse (even with sharing off), Ctrl+Alt+Home, Pause or the tray menu.
  Forgetting a PC ends its control at once.
- This PC's key moved to `%LOCALAPPDATA%\HomeKVM` and is encrypted for your Windows account.
- DLLs load only from Windows' System32 folder, never from the folder HomeKVM.exe is in.
- Images from other PCs must be well-formed, files keep their "downloaded from the internet"
  mark, and links inside copied folders aren't followed.
- The release workflow builds without any write token or secret, pins its actions, and
  attests where each exe came from.

### Changed
- Pairing: click **Pair** on both PCs. A request from another PC no longer pops up the
  window; it shows in the list ("Wants to pair") and the tray turns to "Pairing request".
  **Codes match** can be clicked once the code has been on screen for a moment, and the
  pairing box shows the other PC's ID.
- **Pause** pauses everything: the clipboard and files too, not only the keyboard and mouse.
- Locking this PC (Win+L, Ctrl+Alt+Del) while the mouse is on another PC brings it back, so
  no key stays held down there.
- A PC that forgot this one shows as "doesn't trust this PC" instead of making this PC
  forget it too; only **Forget** ends a pairing.
- Builds without keyboard sharing, and dev builds, don't update themselves.
- Updated libraries: tray-icon 0.27, rcgen 0.14, winreg 0.56 and embed-resource 3.

### Fixed
- A damaged settings or paired-PC file is kept as `.bad` and reported, instead of silently
  starting over.
- A copy in a folder HomeKVM can't write to (such as Program Files) says so, instead of
  downloading the update again every day.
- Copying a big or slow folder no longer holds up the clipboard.
- Pushing the mouse against the top or bottom of another PC's screen no longer sends
  messages for nothing.
- In the light theme, HomeKVM's window no longer flashes white each time the mouse crosses
  to another PC and back.

## [0.10.5]

### Changed
- The window fades in and out in the middle of the screen, instead of flying out of the
  tray and back. With Windows' **Animation effects** turned off, it just appears.

### Fixed
- No small white flash near the tray when the window opens: it's put in place while still
  invisible and fades in only after it has been drawn there.

## [0.10.4]

### Changed
- Updates show each step in the Updates panel: checking (the icon spins), downloading with
  a progress bar, then **Update ready** with a **Restart to update** button. Nothing
  installs until you click it; before, HomeKVM installed updates and restarted on its own.
  You'll see this from the next update after 0.10.4.

### Added
- The Microsoft Store version checks for updates too, with **Check now** and the same steps:
  the Store downloads the update (or asks first, with **Download**), and it installs when you
  click **Restart to update**. This works once a newer version is live in the Store.

### Fixed
- The **Check now** button sits in the middle of the Updates panel.

## [0.10.3]

### Added
- The window flies out of the tray icon when it opens, slowing down as it reaches the
  center and fading in, and flies back toward the tray when you close it. With Windows'
  **Animation effects** turned off, it just appears and disappears.

### Fixed
- No white flash when the window opens: it stays fully transparent until it has been
  drawn.

## [0.10.2]

### Fixed
- Closing or minimizing the window sends it back to the tray every time. Before, it went
  to the tray only the first time; after opening it again from the tray, closing it did
  nothing and minimizing left it on the taskbar.
- HomeKVM really starts in the tray. Before, the window could open by itself soon after
  starting (for example when another PC was found on the network), away from the center.

### Changed
- The window opens in the center of the screen every time, on the screen with the mouse.
- **Start when I sign in** is softly highlighted in Settings. It stays off until you turn
  it on.

## [0.10.1]

### Fixed
- Keys reach the other PC from the start. Before, keys typed after moving the mouse to
  another PC could go nowhere until something was typed on the PC with the keyboard. Now
  HomeKVM's hidden window takes the keyboard while the mouse is on another PC, and the
  window used before gets it back when the mouse returns.

### Added
- Diagnostics says so when the window in front runs as administrator, which Windows
  won't let HomeKVM take keys from.

## [0.10.0]

### Added
- A new look: a Midnight dark theme and a matching light theme that follow the Windows
  setting, with Segoe UI and icons.
- Diagnostics in Advanced: hooks, keys, the last copy sent and received, file pastes and
  the link to other PCs, each with a status dot, and **Copy report**.
- A Microsoft Store package and submission in the release workflow (it runs once the
  Partner Center settings are added).

### Changed
- Two columns that always end on the same line: the shorter column's last card grows.
- PCs sit to the left and right only. Above and Below were tried and removed; the top and
  bottom screen edges no longer start the switch delay.

### Fixed
- The window could grow taller than the screen and hide its footer.
- The Other PCs card left an empty gap under its rows.

## [0.9.0]

### Fixed
- After an automatic update, the new version starts and the old file is removed. Before,
  the new version didn't start and the old file was left behind as `HomeKVM.old.exe`.

## [0.8.0]

### Changed
- **Start when I sign in** is off until you turn it on, so the first start never writes to
  the Run key.

### Added
- An application manifest (runs as the user, no admin rights).

## [0.7.0]

### Added
- Automatic updates from GitHub Releases, checked against the published SHA-256.

## [0.6.0]

### Added
- The Server badge on the PC whose keyboard and mouse are in use, an about footer, and
  preparation for code signing.

## [0.5.0]

### Added
- Copied files and folders paste on another PC through the shared clipboard: small copies
  as real files, bigger ones streamed straight into the folder.

## [0.4.0]

### Added
- Keyboard and mouse sharing across the screen edges, and the shared clipboard for text
  and images.

## [0.2.0]

### Added
- Finding PCs on the network, pairing with a 6-digit code, and encrypted links.

## [0.1.0]

### Added
- The tray app with a status dot, the main window and settings.
