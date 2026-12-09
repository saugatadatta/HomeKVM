# Maintaining HomeKVM

How HomeKVM is built, released and sent to the Microsoft Store, what is configured where,
and how to keep it all working. It's written so that someone new can take over. The details
of two parts have their own pages: [SIGNING.md](SIGNING.md) (code signing and the update
key) and [STORE.md](STORE.md) (the Store listing and its one-time setup).

## Where to start

| File | What's in it |
|---|---|
| [README.md](README.md) | What HomeKVM does, for users: features, privacy, installing. |
| **MAINTAINING.md** (this page) | Building on your own PC, the code, releases, the pipeline, upkeep. |
| [PLAN.md](PLAN.md) | Design notes: why things work the way they do (pairing, layout, clipboard, files). |
| [CHANGELOG.md](CHANGELOG.md) | What changed in each version; each release's notes come from here. |
| [SIGNING.md](SIGNING.md) | Code signing (SignPath) and the update signing key. |
| [STORE.md](STORE.md) | The Microsoft Store listing text and its one-time setup. |
| [SECURITY.md](SECURITY.md) | How to report a security problem. |

A first day: read this page down to "Making a release", build and run two copies on one PC
(below), then read PLAN.md.

## Building and testing on your own PC

### What you need

- **Windows 10 or 11** (HomeKVM is Windows only).
- **Rust**, through [rustup](https://rustup.rs). Use the version in `RUST_VERSION` at the top
  of [`build.yml`](.github/workflows/build.yml), so your clippy warnings match CI's:
  `rustup toolchain install <version>` and `rustup default <version>`.
- **A C compiler**, because aws-lc-rs (the TLS library's cryptography) compiles C code during
  the build. Either:
  - the **MSVC** toolchain (`x86_64-pc-windows-msvc`, rustup's default and what CI uses):
    install Visual Studio Build Tools with "Desktop development with C++"; or
  - the **GNU** toolchain (`x86_64-pc-windows-gnu`): install WinLibs
    (`winget install BrechtSanders.WinLibs.POSIX.MSVCRT`) and make sure its `bin` folder is
    on `PATH`. It also gives Rust the `dlltool` it needs. The linker warning
    ".rsrc merge failure: multiple non-default manifests" on test builds is harmless.

  If aws-lc-sys still won't build, its Windows requirements are at
  <https://aws.github.io/aws-lc-rs/requirements/windows.html>.
- **git**, and the GitHub CLI **`gh`** for releases and Dependabot pull requests.
- Python with Pillow only if you want to view window pictures as PNG (below).

### The commands CI runs

Run these before you push; CI runs the first three with `--locked` and fails on any
warning:

```powershell
cargo clippy --all-targets -- -D warnings
```
```powershell
cargo test
```
```powershell
cargo build --release
```
Also lint the build without keyboard and mouse sharing, which leaves out the input hooks:
```powershell
cargo clippy --all-targets --no-default-features -- -D warnings
```

There is no rustfmt check in CI.

### Running it

- `cargo run` starts a development build. Development builds never register themselves to
  start at sign-in and never install updates.
- **Two copies on one PC:** set `HOMEKVM_PROFILE=b` for a second, fully separate copy (its own
  settings, identity, paired PCs and tray icon), then pair the two. This tests pairing,
  the clipboard and files without a second PC. Keyboard and mouse sharing needs two real
  PCs.
- Settings live in `%APPDATA%\HomeKVM` (`HomeKVM-b` for profile b), files that stay on
  the PC in `%LOCALAPPDATA%\HomeKVM`. Delete a profile's folders to start it fresh.
- **Antivirus:** HomeKVM installs global keyboard and mouse hooks and replays input, which
  is what keyloggers do too, so an antivirus may flag an unsigned build made on your own PC.
  For trying a change on real PCs, prefer the exe from the Build run's artifacts.

### Drawing the window without running it

`window_picture` (an ignored test in `src/ui.rs`) draws the window with sample PCs into a
PPM picture, without a window, network or hooks. Use it to check a UI change, or to
compare before and after a UI library update:

```powershell
$env:HOMEKVM_DEMO="store"; $env:HOMEKVM_THEME="dark"; $env:HOMEKVM_SNAPSHOT="target\dark.ppm"; cargo test window_picture -- --ignored
```

- `HOMEKVM_DEMO`: `store` (sample PCs), `store-pair` (a pairing request), `store-pair-one`
  (the same, with only that PC found), `store-one` (one PC), `store-used` (another PC is
  using this one), `store-layout` (PCs on every side, for the layout pop-out),
  `store-many` / `store-many-N` (more PCs than fit in the list).
- `HOMEKVM_THEME`: `dark` or `light`. `HOMEKVM_SCROLL=n` starts the list n rows down.
  `HOMEKVM_HOVER=x,y` puts the mouse there (in points), for tooltips and the layout pop-out.
- Convert to PNG with Pillow: `python -c "from PIL import Image; Image.open('target/dark.ppm').save('dark.png')"`.

`HOMEKVM_DEMO` also works with `cargo run`, which is how the Store screenshots in
`docs/store` were made. Release builds don't contain any of the demo code.

## The code

One crate, one exe. The main pieces, in [`src`](src):

| File | What it does |
|---|---|
| `main.rs` | Start-up: single instance, the threads, the window. |
| `ui.rs` | The main window (egui): two fixed columns, no scrolling; the window's height follows its content. Also the demo data and `window_picture`. |
| `tray.rs`, `menu_icons.rs`, `icon.rs`, `icon_art.rs` | The tray icon and its self-drawn menu; the app icon, drawn in code (also used by `build.rs`). |
| `net.rs` | Finding PCs (mDNS), pairing, connections (QUIC on UDP 47820), and who controls whom. |
| `proto.rs` | The messages between PCs (length + JSON) and the protocol version numbers. |
| `tls.rs`, `identity.rs` | Mutual TLS with pinned self-signed certificates; this PC's key and ID. |
| `input.rs` | Keyboard and mouse: the hooks on the sharing PC, the screen edges, replaying input on the controlled PC (feature `input`). |
| `clipboard.rs`, `files.rs`, `vfiles.rs` | The shared clipboard; saving HomeKVM's own files; pasting files copied on another PC. |
| `config.rs`, `peers.rs`, `profile.rs` | Settings and the screen layout, trusted PCs, where files live. |
| `state.rs` | What the network side shows the window (`NetView`, `PeerView`). |
| `update.rs`, `update_message.rs` | Updates from GitHub Releases (signature checked) or the Store. |
| `autostart.rs`, `devices.rs`, `notice.rs`, `activity.rs`, `win.rs` | Start at sign-in, attached keyboards and mice, the administrator-window notice, Diagnostics, Win32 helpers. |

Other folders: `examples/` (Store images, icon PNGs), `packaging/` (the Store package
manifest), `tools/` (`make-msix.ps1` builds the Store package, `update-sign` signs
updates, `store-screenshot.ps1` and `store-images.py` make the Store screenshots; see
STORE.md), `assets/` (fonts), `docs/store/` (Store screenshots).

### Older versions on the network

PCs update at different times, so every version must keep working with older ones. The
rules, in `proto.rs`:

- Each PC sends its protocol version in `Hello`. `VERSION` goes up by one whenever a
  message or field is added that an older PC would get wrong.
- A feature that needs the other PC to understand something new gets its own constant
  (like `PAIRING` = 2, `ABOVE_BELOW` = 3), and the code checks the peer's version against it
  before using the feature. The window says when a PC is too old for something.
- Older PCs skip messages they don't know, and ignore fields they don't know. A new field
  should be optional (`#[serde(default)]`), and left out when it has its default
  (`skip_serializing_if`), so older PCs see exactly what they saw before.
- The TLS key exchange works the same way: a new PC offers X25519MLKEM768 first and X25519
  second, so an older PC still connects (`tls.rs` tests both directions).

Before a release that changes the protocol, try it between the new version and the
previous one.

## The pipeline at a glance

```
push to main ──► Build: build + sign-tool ──► run artifacts (exe, Store package), 30 days

push a tag v1.2.3 ──► Build: build + sign-tool
                          └─► release ──► GitHub Release (HomeKVM.exe, .sig, .sha256)
                                 └─► store ──► Microsoft Store submission ──► certification
```

Everything runs on GitHub Actions. Nobody builds a release on their own PC, and no release
file is ever uploaded by hand.

**Why every release builds twice.** A release is a push to `main` and then a tag on that
commit, and each starts a Build run. The run for `main` only checks the commit (lint, tests,
a test exe) and publishes nothing. The run for the tag builds again from scratch and then
publishes. The released exe comes from the run the tag started, so the build-provenance
attestation ties the release to that tag, and no files pass between runs. Waiting for
the `main` run first means a tag only ever goes on a commit that already passed.

## Workflows

All of them are in [`.github/workflows`](.github/workflows).

| Workflow | Runs on | What it does |
|---|---|---|
| **Build** (`build.yml`) | every push to `main`, every `v*` tag, or by hand | Builds, lints and tests; on a tag also publishes the release and submits to the Store (jobs below). |
| **Store check** (`store-check.yml`) | by hand | Signs in to Partner Center and reads the app's details. Changes nothing. Run it after setting or renewing the Store secrets. |
| **Store submit** (`store-submit.yml`) | by hand, with a tag | Sends the Store package of an existing tag to the Store again, when that tag's Store step failed. |
| **Key reminder** (`key-reminder.yml`) | the 1st and 15th of each month, or by hand | Opens an issue a month before the Partner Center key expires. |

Dependabot ([`.github/dependabot.yml`](.github/dependabot.yml)) opens weekly pull requests
for newer Rust crates and GitHub Actions.

### The jobs of Build

Each job runs on a fresh Windows machine, so the code being built never shares a machine
with a secret or a write token.

1. **build** (every run). Read-only, no secrets.
   - Installs exactly the Rust version in `RUST_VERSION` at the top of `build.yml`.
   - `cargo clippy` (warnings fail the build), `cargo test`, then `cargo build --release`,
     all with `--locked`, so `Cargo.lock` must be committed and current.
   - Checks the exe has its Windows manifest, draws the Store images, and builds the Store
     package (`tools/make-msix.ps1`, from `packaging/AppxManifest.xml`).
   - Uploads three artifacts, kept 30 days: `HomeKVM-<commit>` (the exe),
     `store-assets-<commit>` and `HomeKVM-store-<commit>` (a Store package to try out).
   - Branch builds use a cache; tag builds start clean.
2. **sign-tool** (every run). Builds `tools/update-sign`, the small tool that signs updates,
   on its own, so none of the app's other dependencies come near the signing key.
3. **release** (tags only, environment `release`). Compiles nothing; it works with what
   the first two jobs made:
   - checks that the tag is `v` + the version in `Cargo.toml`, and that `CHANGELOG.md` has
     a non-empty `## [<version>]` section (that section becomes the release notes, followed
     by [`.github/release-notes.md`](.github/release-notes.md));
   - checks the update key is built into the app;
   - code-signs the exe with SignPath, once that's set up (see SIGNING.md; skipped for now);
   - signs the update with `UPDATE_SIGNING_KEY` and checks that signature against the key
     inside the exe itself;
   - adds a build-provenance attestation;
   - publishes the GitHub Release with `HomeKVM.exe`, `HomeKVM.exe.sig` and
     `HomeKVM.exe.sha256`;
   - builds the Store package again from the released exe and uploads it as
     `HomeKVM-store-release-<commit>` (kept 30 days).
4. **store** (tags only, when the variable `MSSTORE_PRODUCT_ID` is set, environment
   `store`). Signs in to Partner Center with the Microsoft Store CLI (`msstore`) and runs
   `msstore publish <file>.msixupload --appId <id>`. That starts a new submission from the
   last published one (same listing, same certification notes), uploads the package and
   sends it to certification. The Store publishes it once it passes, usually within 1 to 3
   days.

All actions are pinned to an exact commit, with the version in a comment
(`uses: owner/action@<sha> # v1.4`), so a changed tag upstream can't change the build.

## What's configured in GitHub

Under the repository's **Settings**.

### Environments (Settings → Environments)

| Environment | Holds | Who can use it |
|---|---|---|
| `release` | the secret `UPDATE_SIGNING_KEY` | the release job. Add **required reviewers** here to approve every release by hand. |
| `store` | the four `PARTNER_CENTER_*` secrets | only the branch `main` and tags `v*` (deployment rule), so a branch or pull request can't reach the Store secrets. |

### Secrets

GitHub never shows a secret again, so they can only be replaced, never read.

| Secret | Environment | What it is | Where it comes from | Expires |
|---|---|---|---|---|
| `UPDATE_SIGNING_KEY` | `release` | private half of the update key (Ed25519, hex) | made once with `tools/update-sign` (SIGNING.md); this secret is its only copy | never |
| `PARTNER_CENTER_TENANT_ID` | `store` | the Microsoft Entra tenant linked to the Partner Center account | Partner Center → Account settings → Tenants | never |
| `PARTNER_CENTER_SELLER_ID` | `store` | the Store seller ID | Partner Center → Account settings → Legal info (or Overview) | never |
| `PARTNER_CENTER_CLIENT_ID` | `store` | the Entra app "HomeKVM GitHub Actions" | Partner Center → User management → Microsoft Entra applications | never |
| `PARTNER_CENTER_CLIENT_SECRET` | `store` | that app's key | the same app → Add new key (shown only once) | yes: see `MSSTORE_KEY_EXPIRES` |

Set or replace a secret from a terminal; `gh` asks for the value without showing it:
`gh secret set PARTNER_CENTER_CLIENT_SECRET --env store`

### Variables (Settings → Secrets and variables → Actions → Variables)

| Variable | Value | Used for |
|---|---|---|
| `MSSTORE_IDENTITY_NAME` | `iAmSaugata.HomeKVM` | the Store package identity (Partner Center → Product identity) |
| `MSSTORE_PUBLISHER` | `CN=8CCD8A13-…` | the same page |
| `MSSTORE_PUBLISHER_DISPLAY_NAME` | `iAmSaugata` | the same page |
| `MSSTORE_PRODUCT_ID` | `9P4H0H9835CN` | the Store ID. **Setting it switches on Store submission** from tags; delete it to switch that off. |
| `MSSTORE_KEY_EXPIRES` | `2028-12-02` | the Partner Center key's expiry, read by Key reminder |
| `SIGNPATH_ORGANIZATION_ID` and the other `SIGNPATH_*` | not set yet | switches on code signing (SIGNING.md) |

### Protections

- **Rulesets** (Settings → Rules): version tags `v*` can't be moved or deleted, and `main`
  can't be deleted or force-pushed.
- **Immutable releases** (Settings → General): a published release's files can't be changed.
- **Secret scanning and push protection**, **Dependabot alerts and security updates**
  (Settings → Code security).

Because tags and releases can't be changed, **a version number is used once**. If a
release goes wrong, fix it and release the next patch version.

## What's configured outside GitHub

- **Microsoft Partner Center**: the Store developer account, HomeKVM's listing
  (`9P4H0H9835CN`), its age rating (IARC) and the certification notes. The account is
  linked to a Microsoft Entra tenant (Account settings → Tenants). In that tenant, the Entra
  app **HomeKVM GitHub Actions** has the **Manager** role; it is how GitHub Actions signs
  in. Its key expires (see the table above).
- **SignPath Foundation**: applied for; see SIGNING.md.

## Making a release

1. Get the changes onto `main` and wait for **Build** to pass.
2. Raise the version in `Cargo.toml` (`0.11.1` → `0.11.2`, or `0.12.0` for bigger
   changes) and run `cargo check`, so `Cargo.lock` follows.
3. In `CHANGELOG.md`, add a `## [0.11.2]` section at the top with what changed, written for
   users. (A `## [Unreleased]` section collected along the way just gets renamed.)
4. Commit, push to `main`, and wait for **Build** to pass.
5. Try the build: download `HomeKVM-<commit>` from that run's artifacts and run it on two
   PCs (pairing, keyboard and mouse, clipboard, pasting files).
6. Tag it and push the tag:
   ```powershell
   git tag -a v0.11.2 -m "HomeKVM 0.11.2: <one line>"
   ```
   ```powershell
   git push origin v0.11.2
   ```
7. Watch the tag's **Build** run. When **release** passes, the GitHub Release is out and
   copies installed from GitHub offer the update within a day. When **store** passes, the
   new version is in certification; follow it in Partner Center (Apps and games → HomeKVM).

## When something fails

| What you see | Why | What to do |
|---|---|---|
| Lint or Test fails | a warning or a failing test | Fix it on `main`. |
| "Tag … doesn't match Cargo.toml version" or "CHANGELOG.md has no section" | step 2 or 3 above was missed | The tag can't be moved or deleted: fix it on `main` and release the next patch version. |
| "Couldn't sign the update" | `UPDATE_SIGNING_KEY` is missing in the `release` environment | See SIGNING.md, Update signing key. A new key means older versions need one manual download. |
| Store step: "Couldn't sign in to Partner Center" | the Partner Center key expired or a secret is wrong | Renew the key (below), run **Store check**, then **Store submit** with the tag. |
| Store step fails for another reason | Partner Center or `msstore` changed | Read the step's log, fix the workflow on `main`, then run **Store submit** with the tag. |
| **Store submit**: "Couldn't download the Store package" | the tag is older than 30 days, so its artifact is gone | Release the next patch version, or upload the package by hand in Partner Center. |
| Certification fails | the reviewers' report says why | Read it in Partner Center (the submission's status), fix it, and release the next patch version. The warning that `runFullTrust` needs approval appears on every submission and is answered by the certification notes. |

## Regular upkeep

- **Dependabot pull requests (weekly).** CI doesn't run on pull requests by itself. Start it
  on the PR's branch with `gh workflow run build.yml --ref <branch>`, or Actions → Build →
  Run workflow. Or try it locally: `gh pr checkout <number>`, then the commands under "The
  commands CI runs". For an action update, check that the pinned commit really is the tag
  it names. For a crate with a breaking change, update the code in its own commit.
  - **Crates that move together.** `windows`, `windows-core`, `windows-future` and
    `windows-collections` must be on matching versions, but Dependabot opens one pull
    request each, and none of them builds alone. Apply them together in one commit (raise
    all four in `Cargo.toml`, run `cargo check`), then close the pull requests.
    `windows-sys` is separate and can move on its own. `.github/dependabot.yml` can hold
    back a crate (`ignore`); say why in a comment there, and remove the rule when the reason
    is gone.
  - **rustls and its crypto provider.** HomeKVM uses rustls on aws-lc-rs (`tls.rs` sets the
    key exchange groups itself). A rustls update that changes the provider's API or its
    defaults needs `tls.rs` and its tests checked, including the old-and-new handshake
    test.
  - **eframe and egui.** A UI library update can change spacing and sizes. Draw the window
    before and after (`window_picture`, above) and compare.
- **The Rust version.** Change `RUST_VERSION` in `build.yml` on purpose, in its own commit,
  and fix any new clippy warnings.
- **The Partner Center key (every two years).** Key reminder opens an issue a month before
  `MSSTORE_KEY_EXPIRES`. To renew:
  1. Partner Center → Account settings → User management → Microsoft Entra applications →
     HomeKVM GitHub Actions → **Add new key**. Copy the key at once.
  2. `gh secret set PARTNER_CENTER_CLIENT_SECRET --env store`, and paste it.
  3. Run **Store check**.
  4. Set `MSSTORE_KEY_EXPIRES` to the new key's date, then remove the old key.
- **Scheduled workflows go to sleep.** GitHub turns off scheduled workflows in a public
  repository after 60 days without activity. After a quiet spell, check that Key reminder
  is still on (Actions → Key reminder); if not, click **Enable workflow**.
- **The Store listing.** Description, screenshots and certification notes are edited in
  Partner Center; automatic submissions reuse the last published ones. Keep the text in
  STORE.md the same, so the next person has it. If an update changes HomeKVM's content in
  a way that changes the age-rating answers, fill in the questionnaire again.

## Taking over or adding a maintainer

- **GitHub:** add the person as a collaborator. Maintainers can replace secrets, never
  read them.
- **Partner Center:** add them under Account settings → User management (from the linked
  Entra tenant), with the role they need.
- **What only the account owner can do:** manage the Store developer account and the Entra
  tenant, and make Entra apps and keys.
- **The update key** exists only as the `UPDATE_SIGNING_KEY` secret. If the repository
  ever moves and the secret can't come along, make a new key (SIGNING.md): installed copies
  then need one manual download of the next release.
