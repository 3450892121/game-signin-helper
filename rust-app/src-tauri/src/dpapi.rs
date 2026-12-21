use crate::{s, R, V};
use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit, Nonce};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::path::Path;
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

fn transform(input: &[u8], protect: bool) -> R<Vec<u8>> {
    let src = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into().map_err(|_| "凭据过长")?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut dst = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // DPAPI owns the output until LocalFree. The input lives through this synchronous call.
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &src,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut dst,
            )
        } else {
            CryptUnprotectData(
                &src,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut dst,
            )
        };
        if ok == 0 || dst.pbData.is_null() {
            return Err("Windows 凭据加解密失败".into());
        }
        let bytes = std::slice::from_raw_parts(dst.pbData, dst.cbData as usize).to_vec();
        LocalFree(dst.pbData.cast());
        Ok(bytes)
    }
}
pub fn seal(text: &str) -> R<V> {
    Ok(serde_json::json!({"__enc":true,"v":STANDARD.encode(transform(text.as_bytes(),true)?)}))
}
fn legacy(blob: &[u8], path: &Path) -> Option<Vec<u8>> {
    if blob.len() < 31 {
        return None;
    }
    let state: V = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let wrapped = STANDARD
        .decode(s(&state["os_crypt"]["encrypted_key"]))
        .ok()?;
    let key = transform(wrapped.strip_prefix(b"DPAPI")?, false).ok()?;
    Aes256Gcm::new_from_slice(&key)
        .ok()?
        .decrypt(Nonce::from_slice(&blob[3..15]), &blob[15..])
        .ok()
}
pub fn open(enc: &V, dir: &Path, isolated: bool) -> Option<String> {
    let blob = STANDARD.decode(s(&enc["v"])).ok()?;
    let bytes = if blob.starts_with(b"v10") {
        legacy(&blob, &dir.join("Local State")).or_else(|| {
            if isolated || cfg!(test) {
                return None;
            }
            ["游戏社区签到助手", "game-signin-helper"]
                .iter()
                .find_map(|name| legacy(&blob, &dir.parent()?.join(name).join("Local State")))
        })?
    } else {
        transform(&blob, false).ok()?
    };
    String::from_utf8(bytes).ok()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let v = seal("测试🔑").unwrap();
        assert_eq!(open(&v, dir.path(), true).unwrap(), "测试🔑");
        assert!(open(&serde_json::json!({"v":"!"}), dir.path(), true).is_none());
    }
    #[test]
    fn electron_v10() {
        let dir = tempfile::tempdir().unwrap();
        let key = rand::random::<[u8; 32]>();
        let mut wrapped = b"DPAPI".to_vec();
        wrapped.extend(transform(&key, true).unwrap());
        std::fs::write(
            dir.path().join("Local State"),
            serde_json::json!({"os_crypt":{"encrypted_key":STANDARD.encode(wrapped)}}).to_string(),
        )
        .unwrap();
        let nonce = rand::random::<[u8; 12]>();
        let mut blob = b"v10".to_vec();
        blob.extend(nonce);
        blob.extend(
            Aes256Gcm::new_from_slice(&key)
                .unwrap()
                .encrypt(Nonce::from_slice(&nonce), b"sample".as_ref())
                .unwrap(),
        );
        assert_eq!(
            open(
                &serde_json::json!({"v":STANDARD.encode(blob)}),
                dir.path(),
                true
            )
            .unwrap(),
            "sample"
        );
    }
}
