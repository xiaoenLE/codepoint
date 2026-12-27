use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Security::Cryptography::*;

fn authentic(payload: &[u8], signature: &[u8]) -> bool {
    let Ok(public) = STANDARD.decode(include_str!("../../build/update-public.txt").trim()) else {
        return false;
    };
    let Ok(hash) = sha256(payload) else {
        return false;
    };
    if signature.len() != 64 {
        return false;
    }
    unsafe {
        let mut alg = null_mut();
        if BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_ECDSA_P256_ALGORITHM, null(), 0) < 0 {
            return false;
        }
        let mut key = null_mut();
        let imported = BCryptImportKeyPair(
            alg,
            null_mut(),
            BCRYPT_ECCPUBLIC_BLOB,
            &mut key,
            public.as_ptr(),
            public.len() as u32,
            0,
        ) >= 0;
        let ok = imported
            && BCryptVerifySignature(key, null(), hash.as_ptr(), 32, signature.as_ptr(), 64, 0)
                >= 0;
        if imported {
            BCryptDestroyKey(key);
        }
        BCryptCloseAlgorithmProvider(alg, 0);
        ok
    }
}

pub(super) fn read(bytes: &[u8], tag: &str, name: &str) -> Option<String> {
    let envelope: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let data = STANDARD.decode(envelope["payload"].as_str()?).ok()?;
    let signature = STANDARD.decode(envelope["signature"].as_str()?).ok()?;
    if !authentic(&data, &signature) {
        return None;
    }
    let release: serde_json::Value = serde_json::from_slice(&data).ok()?;
    if release["tag"].as_str()? != tag {
        return None;
    }
    let hash = release["files"][name].as_str()?;
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| hash.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Run after signing the current release"]
    fn validates_both_editions_and_rejects_tampering() {
        let v = current();
        let path = format!("dist/CodePoint-{v}-update.json");
        let bytes = std::fs::read(path).unwrap();
        let tag = format!("v{v}");
        for lite in [false, true] {
            for installed in [false, true] {
                let name = asset_name(v, lite, installed);
                let hash = read(&bytes, &tag, &name).unwrap();
                verify(&std::fs::read(format!("dist/{name}")).unwrap(), &hash).unwrap();
                assert!(read(&bytes, "v0.0.0", &name).is_none());
                let mut tampered: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                let mut payload = STANDARD
                    .decode(tampered["payload"].as_str().unwrap())
                    .unwrap();
                payload.push(b' ');
                tampered["payload"] = STANDARD.encode(payload).into();
                assert!(read(&serde_json::to_vec(&tampered).unwrap(), &tag, &name).is_none());
            }
        }
    }
}
