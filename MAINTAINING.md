# Maintaining HomeKVM

How HomeKVM is built, released and sent to the Microsoft Store, what is configured where,
and how to keep it all working. It's written so that someone new can take over. The details
of two parts have their own pages: [SIGNING.md](SIGNING.md) (code signing and the update
key) and [STORE.md](STORE.md) (the Store listing and its one-time setup).

## The pipeline at a glance

```
push to main ──► Build: build + sign-tool ──► run artifacts (exe, Store package), 30 days

push a tag v1.2.3 ──► Build: build + sign-tool
                          └─► release ──► GitHub Release (HomeKVM.exe, .sig, .sha256)
                                 └─► store ──► Microsoft Store submission ──► certification
```

Everything runs on GitHub Actions. Nobody builds a release on their own PC, and no release
file is ever uploaded by hand.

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
  Run workflow. For an action update, check that the pinned commit really is the tag it
  names. For a crate with a breaking change, update the code in its own commit.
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
