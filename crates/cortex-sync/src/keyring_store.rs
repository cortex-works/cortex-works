//! OS-native secret store with graceful file fallback.
//!
//! Priority order:
//!   1. OS keyring  (macOS Keychain, Windows Credential Manager, Linux SecretService)
//!   2. Caller-provided encrypted-file path (when keyring is unavailable)
//!
//! All public functions are infallible from the caller's perspective: failures
//! are logged at DEBUG level and silently converted to `None` / `false` so that
//! callers can always fall back to their own encrypted-file strategy.

const SERVICE: &str = "cortex-works";

/// Retrieve a named secret from the OS keyring.
///
/// Returns `None` if the entry does not exist, if the keyring is unavailable,
/// or if the stored value cannot be decoded.
pub fn get_secret(name: &str) -> Option<String> {
    match keyring::Entry::new(SERVICE, name) {
        Ok(entry) => match entry.get_password() {
            Ok(val) => Some(val),
            Err(keyring::Error::NoEntry) => None,
            Err(e) => {
                tracing::debug!("[keyring] get({name}): {e}");
                None
            }
        },
        Err(e) => {
            tracing::debug!("[keyring] Entry::new({name}): {e}");
            None
        }
    }
}

/// Store a named secret in the OS keyring.
///
/// Returns `true` on success, `false` if the keyring is unavailable (caller
/// should fall back to an encrypted local file).
pub fn set_secret(name: &str, value: &str) -> bool {
    match keyring::Entry::new(SERVICE, name) {
        Ok(entry) => match entry.set_password(value) {
            Ok(()) => true,
            Err(e) => {
                tracing::debug!("[keyring] set({name}): {e}");
                false
            }
        },
        Err(e) => {
            tracing::debug!("[keyring] Entry::new({name}): {e}");
            false
        }
    }
}

/// Delete a named secret from the OS keyring.  Silently ignored if missing.
pub fn delete_secret(name: &str) {
    if let Ok(entry) = keyring::Entry::new(SERVICE, name) {
        let _ = entry.delete_credential();
    }
}
