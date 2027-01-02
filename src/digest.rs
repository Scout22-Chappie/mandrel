use crate::error::{Error, Result};
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

pub(crate) fn sha256(data: &[u8]) -> Result<[u8; 32]> {
    let mut out = [0; 32];
    // CNG owns the pseudo-handle. Both borrowed slices live through the call.
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    if status.0 < 0 {
        return Err(Error::new(
            "sha256",
            format!("BCryptHash {:#010x}", status.0),
        ));
    }
    Ok(out)
}
