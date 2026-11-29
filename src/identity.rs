//! This PC's identity: a key and self-signed certificate made on first start.
//! A PC's ID is the SHA-256 fingerprint of its certificate; pairing pins that ID.
//!
//! Kept in %LOCALAPPDATA%\HomeKVM, so it never travels with a roaming profile, and the
//! key is encrypted for this Windows user (DPAPI): a copy of the file is useless on
//! another account or PC. Versions before 0.11 kept both files, unencrypted, in
//! %APPDATA%\HomeKVM; they are moved on first start.

use crate::{files, profile};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::path::Path;

pub struct Identity {
    /// Hex SHA-256 of the certificate.
    pub id: String,
    pub cert: CertificateDer<'static>,
    key: Vec<u8>,
}

impl Identity {
    pub fn key(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key.clone()))
    }
}

const CERT: &str = "identity.cert.der";
const KEY: &str = "identity.key.protected";
const OLD_KEY: &str = "identity.key.der";

/// Read a file; `Ok(None)` only when it doesn't exist.
fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("couldn't read {}: {e}", path.display())),
    }
}

pub fn load_or_create() -> Result<Identity, String> {
    let dir = profile::local_dir().ok_or("LOCALAPPDATA is not set")?;
    let (cert_path, key_path) = (dir.join(CERT), dir.join(KEY));

    let (cert, key) = match (read(&cert_path)?, read(&key_path)?) {
        (Some(cert), Some(protected)) => (cert, unprotect(&protected)?),
        // Nothing here yet: move the files of a version before 0.11, or make new ones.
        (None, None) => match old_identity()? {
            Some((cert, key)) => {
                save(&dir, &cert, &key)?;
                if let Some(old) = profile::data_dir() {
                    let _ = std::fs::remove_file(old.join(OLD_KEY));
                    let _ = std::fs::remove_file(old.join(CERT));
                }
                (cert, key)
            }
            None => {
                let made = rcgen::generate_simple_self_signed(vec!["homekvm".to_string()]).map_err(|e| e.to_string())?;
                let (cert, key) = (made.cert.der().to_vec(), made.key_pair.serialize_der());
                save(&dir, &cert, &key)?;
                (cert, key)
            }
        },
        // Only one of the two: never replace an identity that may still be paired;
        // HomeKVM can't connect until this is sorted out.
        _ => return Err(format!("this PC's identity in {} is incomplete", dir.display())),
    };
    Ok(Identity { id: fingerprint(&cert), cert: CertificateDer::from(cert), key })
}

/// The identity of a version before 0.11, if there is one.
/// A certificate and its key.
type Pair = (Vec<u8>, Vec<u8>);

fn old_identity() -> Result<Option<Pair>, String> {
    let Some(old) = profile::data_dir() else { return Ok(None) };
    match (read(&old.join(CERT))?, read(&old.join(OLD_KEY))?) {
        (Some(cert), Some(key)) => Ok(Some((cert, key))),
        (None, None) => Ok(None),
        _ => Err(format!("this PC's identity in {} is incomplete", old.display())),
    }
}

/// Key first, then certificate, each written whole.
fn save(dir: &Path, cert: &[u8], key: &[u8]) -> Result<(), String> {
    files::write_atomic(&dir.join(KEY), &protect(key)?)?;
    files::write_atomic(&dir.join(CERT), cert)
}

/// Encrypt for this Windows user (DPAPI).
fn protect(data: &[u8]) -> Result<Vec<u8>, String> {
    dpapi(data, true).ok_or_else(|| "couldn't protect this PC's key".into())
}

fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    dpapi(data, false).ok_or_else(|| "couldn't read this PC's key (made by another Windows user?)".into())
}

fn dpapi(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let input = CRYPT_INTEGER_BLOB { cbData: u32::try_from(data.len()).ok()?, pbData: data.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let ok = unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if ok == 0 || output.pbData.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe {
        LocalFree(output.pbData as _);
    }
    Some(bytes)
}

pub fn fingerprint(der: &[u8]) -> String {
    crate::tls::to_hex(ring::digest::digest(&ring::digest::SHA256, der).as_ref())
}

/// A well-formed ID: 64 lowercase hex characters (what `fingerprint` makes).
pub fn is_id(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The first 64 bits of an ID in four groups, "7F3A 9C21 04BE 77D2": enough to tell
/// PCs with the same name apart.
pub fn grouped(id: &str) -> String {
    if id.len() < 16 || !id.is_ascii() {
        return "?".into();
    }
    id.as_bytes()[..16].chunks(4).map(|c| String::from_utf8_lossy(c).to_uppercase()).collect::<Vec<_>>().join(" ")
}

/// "7F3A…C2D1" for showing an ID to people.
pub fn short(id: &str) -> String {
    if id.len() < 8 || !id.is_ascii() {
        return "?".into();
    }
    format!("{}…{}", &id[..4], &id[id.len() - 4..]).to_uppercase()
}

#[cfg(test)]
mod tests {
    /// Uses Windows' DPAPI: run with `cargo test dpapi -- --ignored`.
    #[test]
    #[ignore]
    fn keys_round_trip_through_dpapi() {
        let secret = b"not a real key, just bytes".to_vec();
        let sealed = super::protect(&secret).expect("protect");
        assert_ne!(sealed, secret);
        assert_eq!(super::unprotect(&sealed).expect("unprotect"), secret);
        assert!(super::unprotect(b"garbage").is_err());
    }

    #[test]
    fn ids() {
        assert!(super::is_id(&"ab".repeat(32)));
        assert!(!super::is_id(&"AB".repeat(32)));
        assert!(!super::is_id("abc"));
        assert_eq!(super::grouped(&"0123456789abcdef".repeat(4)), "0123 4567 89AB CDEF");
        assert_eq!(super::short("é"), "?");
    }
}
