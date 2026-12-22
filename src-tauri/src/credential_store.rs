//! Thin wrapper around the Windows Credential Manager (`CredWriteW`/`CredReadW`/
//! `CredDeleteW`) used to persist cloud provider API keys.
//!
//! The design this implements:
//! - Keys are stored via OS Credential Manager (`CRED_TYPE_GENERIC` /
//!   `CRED_PERSIST_LOCAL_MACHINE`), never in SQLite rows or config JSON.
//! - Callers must only persist a key AFTER it has passed a live validation
//!   test (see `cloud_provider_smoke::test_cloud_provider_key`).
//! - Plaintext keys read from this module must never be forwarded to the
//!   frontend; only masked fingerprints may cross the Tauri command boundary.

#[cfg(debug_assertions)]
use std::collections::HashMap;
use std::ffi::c_void;
#[cfg(debug_assertions)]
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use windows::core::HSTRING;
use windows::core::PWSTR;
use windows::Win32::Foundation::{ERROR_NOT_FOUND, FILETIME};
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_FLAGS,
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
};

const TARGET_PREFIX: &str = "Kotone_CloudProvider_";
const CREDENTIAL_READ_FAILED_MESSAGE: &str =
    "Could not read the saved key from Windows Credential Manager";

/// A debug build started with `KOTONE_TEST_GEMINI_KEY` keeps every key in memory, beginning with
/// that one (or none when it is empty), so checks of the whole app never read or replace a key the
/// user saved.
#[cfg(debug_assertions)]
fn test_keys() -> Option<MutexGuard<'static, HashMap<String, String>>> {
    static KEYS: OnceLock<Option<Mutex<HashMap<String, String>>>> = OnceLock::new();
    let keys = KEYS.get_or_init(|| {
        let key = std::env::var("KOTONE_TEST_GEMINI_KEY").ok()?;
        let saved = (!key.is_empty()).then(|| ("gemini".to_string(), key));
        Some(Mutex::new(saved.into_iter().collect()))
    });
    Some(
        keys.as_ref()?
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
    )
}

fn target_name(provider_key: &str) -> String {
    format!("{TARGET_PREFIX}{provider_key}")
}

fn wide_null_terminated(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Stores `api_key` under Windows Credential Manager for `provider_key` (e.g. `"openai"`).
/// Overwrites any existing credential for the same `provider_key`.
///
/// Callers MUST validate the key (real provider round-trip) before calling this —
/// this function does not validate anything itself.
pub fn store_api_key(provider_key: &str, api_key: &str) -> Result<(), String> {
    #[cfg(debug_assertions)]
    if let Some(mut keys) = test_keys() {
        keys.insert(provider_key.to_string(), api_key.to_string());
        return Ok(());
    }
    let mut target_wide = wide_null_terminated(&target_name(provider_key));
    let mut blob = api_key.as_bytes().to_vec();

    let credential = CREDENTIALW {
        Flags: CRED_FLAGS(0),
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target_wide.as_mut_ptr()),
        Comment: PWSTR(std::ptr::null_mut()),
        LastWritten: FILETIME::default(),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: if blob.is_empty() {
            std::ptr::null_mut()
        } else {
            blob.as_mut_ptr()
        },
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0,
        Attributes: std::ptr::null_mut(),
        TargetAlias: PWSTR(std::ptr::null_mut()),
        UserName: PWSTR(std::ptr::null_mut()),
    };

    let result = unsafe { CredWriteW(&credential, 0) };

    // Best-effort zero of our in-memory copy before it drops.
    blob.iter_mut().for_each(|b| *b = 0);

    result.map_err(|e| format!("Failed to save credential for {provider_key}: {e}"))
}

/// Reads a previously-stored API key for `provider_key`.
///
/// Returns `Ok(None)` only when no credential exists. Any other store failure is an
/// error, so callers never report a key they could not read as "not configured".
pub fn get_api_key(provider_key: &str) -> Result<Option<String>, String> {
    #[cfg(debug_assertions)]
    if let Some(keys) = test_keys() {
        return Ok(keys.get(provider_key).cloned());
    }
    let target = HSTRING::from(target_name(provider_key));
    let mut cred_ptr: *mut CREDENTIALW = std::ptr::null_mut();

    let read_result = unsafe { CredReadW(&target, CRED_TYPE_GENERIC, None, &mut cred_ptr) };
    if let Err(error) = read_result {
        return missing_or_read_error(&error);
    }
    if cred_ptr.is_null() {
        return Ok(None);
    }

    let key = unsafe {
        let credential = &*cred_ptr;
        let blob_len = credential.CredentialBlobSize as usize;
        let key = if credential.CredentialBlob.is_null() || blob_len == 0 {
            None
        } else {
            let blob = std::slice::from_raw_parts(credential.CredentialBlob, blob_len);
            Some(String::from_utf8_lossy(blob).into_owned())
        };
        CredFree(cred_ptr as *const c_void);
        key
    };

    Ok(key)
}

/// Maps a failed `CredReadW` call: a missing credential means no key is saved, and
/// every other failure is reported as a read error.
fn missing_or_read_error(error: &windows::core::Error) -> Result<Option<String>, String> {
    if error.code() == ERROR_NOT_FOUND.to_hresult() {
        Ok(None)
    } else {
        Err(format!(
            "{CREDENTIAL_READ_FAILED_MESSAGE} ({})",
            error.message()
        ))
    }
}

/// Deletes the stored credential for `provider_key`. Idempotent: succeeds if no
/// credential existed to begin with.
pub fn remove_api_key(provider_key: &str) -> Result<(), String> {
    #[cfg(debug_assertions)]
    if let Some(mut keys) = test_keys() {
        keys.remove(provider_key);
        return Ok(());
    }
    let target = HSTRING::from(target_name(provider_key));
    match unsafe { CredDeleteW(&target, CRED_TYPE_GENERIC, None) } {
        Ok(()) => Ok(()),
        Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(()),
        Err(e) => Err(format!(
            "Failed to remove credential for {provider_key}: {e}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // These tests touch the REAL Windows Credential Manager on the machine running
    // `cargo test`. They use a clearly test-namespaced provider_key and always clean
    // up after themselves, but are `#[ignore]` by default so a normal `cargo test`
    // run never mutates a developer's real credential store. Run explicitly with:
    //   cargo test credential_store -- --ignored
    const TEST_PROVIDER_KEY: &str = "test_only_credential_store_roundtrip";

    #[test]
    #[ignore]
    fn store_then_read_then_remove_round_trips() {
        remove_api_key(TEST_PROVIDER_KEY).expect("pre-clean should not fail");

        store_api_key(TEST_PROVIDER_KEY, "sk-test-value-123").expect("store should succeed");

        let read_back = get_api_key(TEST_PROVIDER_KEY).expect("read should not error");
        assert_eq!(read_back.as_deref(), Some("sk-test-value-123"));

        remove_api_key(TEST_PROVIDER_KEY).expect("remove should succeed");
        assert_eq!(get_api_key(TEST_PROVIDER_KEY), Ok(None));
    }

    #[test]
    #[ignore]
    fn remove_when_absent_is_idempotent() {
        remove_api_key(TEST_PROVIDER_KEY).expect("pre-clean should not fail");
        remove_api_key(TEST_PROVIDER_KEY)
            .expect("removing an absent credential is a no-op success");
    }

    #[test]
    fn get_api_key_returns_none_for_definitely_unconfigured_provider() {
        // Does not write anything; safe to run unconditionally in normal `cargo test`.
        let result = get_api_key("test_only_provider_that_should_never_be_configured_xyz");
        assert_eq!(result, Ok(None));
    }

    #[test]
    fn credential_store_failures_other_than_not_found_are_errors() {
        use windows::Win32::Foundation::ERROR_ACCESS_DENIED;

        let not_found = windows::core::Error::from_hresult(ERROR_NOT_FOUND.to_hresult());
        assert_eq!(missing_or_read_error(&not_found), Ok(None));

        let denied = windows::core::Error::from_hresult(ERROR_ACCESS_DENIED.to_hresult());
        let error = missing_or_read_error(&denied).expect_err("access denied is not 'no key'");
        assert!(error.starts_with(CREDENTIAL_READ_FAILED_MESSAGE), "{error}");
    }
}
