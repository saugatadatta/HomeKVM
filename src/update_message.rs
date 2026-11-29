//! What an update signature covers, and the key that checks it. Shared by the updater
//! (update.rs) and the release workflow's signing tool (examples/update_sign.rs), so
//! they can't disagree.

/// The public half of the release signing key (Ed25519). The release workflow signs
/// every update with the private half (the UPDATE_SIGNING_KEY secret); see SIGNING.md.
/// All zeros means "no key yet": such a build refuses every update, and the release
/// workflow refuses to publish it.
pub const UPDATE_KEY: [u8; 32] = [0; 32];

/// What the release workflow signs: the version and the exe's SHA-256 (hex), so a
/// signature can't be moved to another version or another exe.
pub fn signed_message(version: &str, sha256: &str) -> String {
    format!("HomeKVM update\nversion {version}\nsha256 {sha256}\n")
}
