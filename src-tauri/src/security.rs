use kashy_core::Protect;

pub struct WindowsAccount;

#[cfg(windows)]
impl Protect for WindowsAccount {
    fn protect(&self, plain: &[u8]) -> Option<Vec<u8>> {
        kashy_winsec::protect(plain)
    }
    fn unprotect(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        kashy_winsec::unprotect(sealed)
    }
}

/// Signing in needs Windows; elsewhere the app only runs for development, without it.
#[cfg(not(windows))]
impl Protect for WindowsAccount {
    fn protect(&self, _: &[u8]) -> Option<Vec<u8>> {
        None
    }
    fn unprotect(&self, _: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

#[cfg(windows)]
pub use kashy_winsec::good_time_for_backup;

#[cfg(not(windows))]
pub fn good_time_for_backup() -> bool {
    true
}
