//! What an update signature covers, and the key that checks it. Shared by the updater
//! (update.rs) and the release workflow's signing tool (tools/update-sign), so
//! they can't disagree.

/// The public half of the release signing key (Ed25519). The release workflow signs
/// every update with the private half (the UPDATE_SIGNING_KEY secret); see SIGNING.md.
/// All zeros would mean "no key yet": such a build refuses every update, and the release
/// workflow refuses to publish it.
pub const UPDATE_KEY: [u8; 32] = [
    0x33, 0x22, 0x1a, 0xcf, 0x5b, 0xfe, 0xae, 0x80, 0x97, 0xc2, 0xb3, 0x9f, 0x0c, 0x09, 0x7e, 0xf3, 0x4c, 0xb8, 0xef, 0x50,
    0x77, 0xae, 0xaf, 0x7e, 0x64, 0xb3, 0x5f, 0xcf, 0x95, 0x33, 0x66, 0xb2,
];

/// What the release workflow signs: the version and the exe's SHA-256 (hex), so a
/// signature can't be moved to another version or another exe.
pub fn signed_message(version: &str, sha256: &str) -> String {
    format!("HomeKVM update\nversion {version}\nsha256 {sha256}\n")
}
