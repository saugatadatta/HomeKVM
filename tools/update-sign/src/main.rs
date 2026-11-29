//! The release signing key for updates (see SIGNING.md). A crate of its own, with only
//! `ring` as a dependency, so none of the app's other dependencies ever run where the
//! signing key is used.
//!
//! - `cargo run --manifest-path tools/update-sign/Cargo.toml -- new-key`: makes a new key pair. Prints the
//!   public key as the Rust array for `UPDATE_KEY` in src/update.rs, and the private key
//!   (hex) for the UPDATE_SIGNING_KEY secret. Run it on a PC you trust and keep the
//!   private key nowhere else.
//! - `update_sign sign <exe> <version>` with the private key in the UPDATE_SIGNING_KEY
//!   environment variable: prints the signature (hex) for `HomeKVM.exe.sig`. The release
//!   workflow does this.
//! - `update_sign verify <exe> <version> <signature-file>`: checks a signature with the
//!   public key built into this copy.

#[path = "../../../src/update_message.rs"]
mod update_message;

use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Result<Vec<u8>, String> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return Err("not hex".into());
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|e| e.to_string())).collect()
}

fn digest(exe: &str) -> Result<String, String> {
    let bytes = std::fs::read(exe).map_err(|e| format!("{exe}: {e}"))?;
    Ok(hex(ring::digest::digest(&ring::digest::SHA256, &bytes).as_ref()))
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["new-key"] => {
            let rng = ring::rand::SystemRandom::new();
            let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).map_err(|_| "couldn't make a key")?;
            let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).map_err(|_| "bad key")?;
            let public: Vec<String> = pair.public_key().as_ref().iter().map(|b| format!("0x{b:02x}")).collect();
            println!("UPDATE_KEY for src/update.rs:\n[{}]\n", public.join(", "));
            println!("UPDATE_SIGNING_KEY secret (private, keep it secret):\n{}", hex(pkcs8.as_ref()));
            Ok(())
        }
        ["sign", exe, version] => {
            let key = std::env::var("UPDATE_SIGNING_KEY").map_err(|_| "UPDATE_SIGNING_KEY isn't set")?;
            let pair = Ed25519KeyPair::from_pkcs8(&unhex(&key)?).map_err(|_| "UPDATE_SIGNING_KEY isn't a valid key")?;
            let message = update_message::signed_message(version, &digest(exe)?);
            println!("{}", hex(pair.sign(message.as_bytes()).as_ref()));
            Ok(())
        }
        ["verify", exe, version, signature] => {
            let sig = unhex(&std::fs::read_to_string(signature).map_err(|e| e.to_string())?)?;
            let message = update_message::signed_message(version, &digest(exe)?);
            UnparsedPublicKey::new(&ED25519, update_message::UPDATE_KEY)
                .verify(message.as_bytes(), &sig)
                .map_err(|_| "the signature doesn't match the key built into HomeKVM".to_string())?;
            println!("valid");
            Ok(())
        }
        _ => Err("usage: update_sign new-key | sign <exe> <version> | verify <exe> <version> <sig-file>".into()),
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
