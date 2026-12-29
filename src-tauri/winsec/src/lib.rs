//! What only Windows can do: encryption tied to the signed-in account, and telling when a backup would be in the way.
#![cfg(windows)]

use windows::core::PCWSTR;
use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

const LOW_BATTERY: u8 = 20;

/// Reads and frees what a DPAPI call allocated.
unsafe fn take(blob: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let bytes = std::slice::from_raw_parts(blob.pbData, blob.cbData as usize).to_vec();
    LocalFree(Some(HLOCAL(blob.pbData.cast())));
    bytes
}

fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() }
}

pub fn protect(plain: &[u8]) -> Option<Vec<u8>> {
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(&blob(plain), PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        Some(take(out))
    }
}

pub fn unprotect(sealed: &[u8]) -> Option<Vec<u8>> {
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(&blob(sealed), None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        Some(take(out))
    }
}

/// Whether there is a connection that isn't metered and the battery isn't low.
pub fn good_time_for_backup() -> bool {
    // Windows doesn't know the cost of some connections. Those count as unmetered, or their PCs would never back up.
    let unmetered = NetworkInformation::GetInternetConnectionProfile()
        .and_then(|p| p.GetConnectionCost())
        .and_then(|c| c.NetworkCostType())
        .is_ok_and(|cost| cost != NetworkCostType::Fixed && cost != NetworkCostType::Variable);
    let mut power = SYSTEM_POWER_STATUS::default();
    // 255 is a PC that doesn't know, most often one without a battery.
    let charged = unsafe { GetSystemPowerStatus(&mut power) }.is_err() || power.ACLineStatus == 1 || power.BatteryLifePercent > LOW_BATTERY;
    unmetered && charged
}
