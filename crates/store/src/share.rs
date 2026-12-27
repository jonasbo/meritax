//! The encrypted copy of the database that the phone reads.
//!
//! Format: `MAGIC`, a 24-byte nonce, and the SQLite file sealed with XChaCha20-Poly1305. The
//! key comes from a random code of 24 digits. Trying all 10^24 of them would take a thousand of
//! today's fastest graphics cards thousands of years, so it needs no slow password hash.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rusqlite::backup::Backup;
use rusqlite::{Connection, MAIN_DB};
use sha2::{Digest, Sha256};
use std::io::Cursor;
use std::time::Duration;

use crate::schema::{self, MIGRATIONS};
use crate::store::{check, load_portfolio};
use crate::{Result, Store, StoreError};

const MAGIC: &[u8; 8] = b"MERITAX1";
const NONCE: usize = 24;
/// Only digits, because a phone types those on large keys and does not try to correct them.
const CODE_LENGTH: usize = 24;
/// SQLite counts writes in here, so it differs between copies of the same data.
const HEADER: usize = 100;

/// Settings that belong to one device: they are not shared, and an import keeps them.
const DEVICE_SETTINGS: &str = "key LIKE 'share.%' OR key LIKE 'prices.%' OR key LIKE 'device.%'";

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes)
        .map_err(|e| StoreError::Invalid(format!("no random numbers: {e}")))?;
    Ok(bytes)
}

/// A new code, in six groups of four digits.
pub fn new_share_code() -> Result<String> {
    let mut digits = Vec::with_capacity(CODE_LENGTH);
    while digits.len() < CODE_LENGTH {
        // from 250 on, the lower digits would come up more often
        let fair = random::<CODE_LENGTH>()?.into_iter().filter(|b| *b < 250);
        digits.extend(fair.map(|b| char::from(b'0' + b % 10)));
    }
    Ok(group(&digits[..CODE_LENGTH]))
}

fn group(digits: &[char]) -> String {
    let groups: Vec<String> = digits.chunks(4).map(|c| c.iter().collect()).collect();
    groups.join(" ")
}

/// The code as typed, in its usual form. `None` if it can't be a code.
pub fn read_share_code(typed: &str) -> Option<String> {
    let digits: Vec<char> = typed.chars().filter(|c| !c.is_whitespace()).collect();
    let valid = digits.len() == CODE_LENGTH && digits.iter().all(char::is_ascii_digit);
    valid.then(|| group(&digits))
}

fn cipher(code: &str) -> Result<XChaCha20Poly1305> {
    let code = read_share_code(code).ok_or(StoreError::ShareCode)?;
    let key = Sha256::new()
        .chain_update(b"meritax share v1")
        .chain_update(code.as_bytes())
        .finalize();
    Ok(XChaCha20Poly1305::new(&key))
}

fn seal(data: &[u8], code: &str) -> Result<Vec<u8>> {
    let nonce = random::<NONCE>()?;
    let sealed = cipher(code)?
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: data,
                aad: MAGIC,
            },
        )
        .map_err(|_| StoreError::Invalid("could not encrypt the shared file".into()))?;
    Ok([MAGIC, &nonce[..], &sealed].concat())
}

fn unseal(file: &[u8], code: &str) -> Result<Vec<u8>> {
    let rest = file.strip_prefix(MAGIC).ok_or(StoreError::NotShared)?;
    let (nonce, sealed) = rest.split_at_checked(NONCE).ok_or(StoreError::NotShared)?;
    cipher(code)?
        .decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: sealed,
                aad: MAGIC,
            },
        )
        .map_err(|_| StoreError::ShareCode)
}

fn copy(from: &Connection, to: &mut Connection) -> Result<()> {
    Backup::new(from, to)?.run_to_completion(1000, Duration::from_millis(20), None)?;
    Ok(())
}

/// What to write to the shared file, and a fingerprint of the data in it.
pub struct Shared {
    pub file: Vec<u8>,
    pub fingerprint: String,
}

/// A fingerprint that tells whether two files or copies are the same.
pub fn fingerprint(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Store {
    /// An encrypted copy of everything but the settings of this device. `None` if the data
    /// still has the fingerprint `known`. The unencrypted copy only exists in memory.
    pub fn share(&self, code: &str, known: Option<&str>) -> Result<Option<Shared>> {
        let mut memory = Connection::open_in_memory()?;
        copy(&self.conn, &mut memory)?;
        memory.execute(&format!("DELETE FROM setting WHERE {DEVICE_SETTINGS}"), [])?;
        // also removes what was deleted from the unused parts of the file
        memory.execute_batch("VACUUM")?;
        let data = memory.serialize(MAIN_DB)?;
        let fingerprint = fingerprint(data.get(HEADER..).unwrap_or_default());
        if known == Some(fingerprint.as_str()) {
            return Ok(None);
        }
        Ok(Some(Shared {
            file: seal(&data, code)?,
            fingerprint,
        }))
    }

    /// Replaces all data with that of a shared file, except the settings of this device.
    /// On an error nothing changes.
    pub fn receive(&mut self, file: &[u8], code: &str) -> Result<()> {
        let data = unseal(file, code)?;
        let mut memory = Connection::open_in_memory()?;
        memory.deserialize_read_exact(MAIN_DB, Cursor::new(&data), data.len(), false)?;
        // an older app may have made it; one from a newer app is refused
        schema::state(&memory, MIGRATIONS)?;
        schema::migrate(&mut memory, MIGRATIONS)?;
        memory.execute(&format!("DELETE FROM setting WHERE {DEVICE_SETTINGS}"), [])?;
        {
            let mut own = self.conn.prepare(&format!(
                "SELECT key, value FROM setting WHERE {DEVICE_SETTINGS}"
            ))?;
            let mut rows = own.query([])?;
            while let Some(row) = rows.next()? {
                memory.execute(
                    "INSERT INTO setting (key, value) VALUES (?1, ?2)",
                    [row.get::<_, String>(0)?, row.get::<_, String>(1)?],
                )?;
            }
        }
        check(&load_portfolio(&memory)?)?;
        copy(&memory, &mut self.conn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled() -> Store {
        let mut store = Store::open_in_memory().unwrap();
        store
            .start_empty("An", "Rekening", "Voorbeeldbank")
            .unwrap();
        store.save_setting("share.code", "secret").unwrap();
        store.save_setting("device.lock", "0").unwrap();
        store.save_setting("outlook.years", "20").unwrap();
        store
    }

    #[test]
    fn a_shared_file_brings_the_data_but_not_the_device_settings() {
        let pc = filled();
        let code = new_share_code().unwrap();
        let shared = pc.share(&code, None).unwrap().unwrap();
        assert!(!shared.file.windows(8).any(|w| w == b"Rekening"));

        let mut phone = Store::open_in_memory().unwrap();
        phone.save_setting("share.file", "content://x").unwrap();
        phone.receive(&shared.file, &code).unwrap();
        assert_eq!(phone.portfolio().unwrap().accounts[0].name, "Rekening");
        let setting = |key| phone.setting(key).unwrap();
        assert_eq!(setting("share.file").as_deref(), Some("content://x"));
        assert_eq!(setting("share.code"), None);
        assert_eq!(setting("device.lock"), None);
        assert_eq!(setting("outlook.years").as_deref(), Some("20"));
    }

    #[test]
    fn works_with_database_files_and_twice() {
        let folder = tempfile::tempdir().unwrap();
        let mut pc = Store::open(&folder.path().join("pc.db")).unwrap();
        pc.start_empty("An", "Een", "Voorbeeldbank").unwrap();
        let mut phone = Store::open(&folder.path().join("phone.db")).unwrap();
        let code = new_share_code().unwrap();
        for persons in 1..=2 {
            let shared = pc.share(&code, None).unwrap().unwrap();
            phone.receive(&shared.file, &code).unwrap();
            assert_eq!(phone.portfolio().unwrap().persons.len(), persons);
            pc.add_person("Bart").unwrap();
        }
        // and it is still there after closing
        drop(phone);
        let phone = Store::open(&folder.path().join("phone.db")).unwrap();
        assert_eq!(phone.portfolio().unwrap().persons.len(), 2);
    }

    #[test]
    fn unchanged_data_is_not_shared_again() {
        let mut pc = filled();
        let code = new_share_code().unwrap();
        let first = pc.share(&code, None).unwrap().unwrap().fingerprint;
        pc.save_setting("share.state", "something").unwrap();
        assert!(pc.share(&code, Some(&first)).unwrap().is_none());
        pc.add_person("Bart").unwrap();
        assert!(pc.share(&code, Some(&first)).unwrap().is_some());
    }

    #[test]
    fn a_wrong_code_or_damaged_file_changes_nothing() {
        let code = new_share_code().unwrap();
        let file = filled().share(&code, None).unwrap().unwrap().file;
        let mut phone = filled();
        let other = new_share_code().unwrap();
        let half = &file[..file.len() / 2];
        for (file, code) in [(&file[..], &other), (half, &code)] {
            assert!(matches!(
                phone.receive(file, code),
                Err(StoreError::ShareCode)
            ));
        }
        assert!(matches!(
            phone.receive(b"a photo", &code),
            Err(StoreError::NotShared)
        ));
        assert_eq!(phone.portfolio().unwrap().persons.len(), 1);
    }

    #[test]
    fn a_file_from_a_newer_app_is_refused() {
        let pc = filled();
        pc.conn.pragma_update(None, "user_version", 999).unwrap();
        let code = new_share_code().unwrap();
        let file = pc.share(&code, None).unwrap().unwrap().file;
        let result = Store::open_in_memory().unwrap().receive(&file, &code);
        assert!(matches!(result, Err(StoreError::NewerSchema(999))));
    }

    #[test]
    fn codes_are_read_as_people_type_them() {
        let code = new_share_code().unwrap();
        assert_eq!(code.len(), 29);
        assert_eq!(read_share_code(&code.replace(' ', "")), Some(code.clone()));
        assert_eq!(read_share_code(&format!(" {code} ")), Some(code));
        assert_eq!(read_share_code("1234 5678"), None);
        assert_eq!(read_share_code("1234 5678 1234 5678 1234 567a"), None);
    }
}
