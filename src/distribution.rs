//! Shared, platform-independent distribution policy. No network or process effects.
#![cfg_attr(not(windows), allow(dead_code))]

use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Component, Path};

pub const REPOSITORY: &str = "dotliberty/Organazio";
pub const API_LATEST: &str = "https://api.github.com/repos/dotliberty/Organazio/releases/latest";
pub const MAX_SETUP: usize = 64 * 1024 * 1024;
pub const MANIFEST_NAME: &str = "organazio-update.json";
pub const SIGNATURE_NAME: &str = "organazio-update.sig";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let parts: Vec<_> = text.split('.').collect();
        if parts.len() != 3
            || parts.iter().any(|p| {
                p.is_empty()
                    || !p.bytes().all(|c| c.is_ascii_digit())
                    || (p.len() > 1 && p.starts_with('0'))
            })
        {
            return Err("Invalid stable version".into());
        }
        let numbers: Result<Vec<u32>, _> = parts.iter().map(|p| p.parse()).collect();
        let n = numbers.map_err(|_| "Version component overflow")?;
        Ok(Self(n[0], n[1], n[2]))
    }

    pub fn text(self) -> String {
        format!("{}.{}.{}", self.0, self.1, self.2)
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex<const N: usize>(text: &str) -> Result<[u8; N], String> {
    if text.len() != N * 2 || !text.is_ascii() {
        return Err("Invalid hexadecimal length".into());
    }
    let mut result = [0; N];
    for (i, byte) in result.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16)
            .map_err(|_| "Invalid hexadecimal digit")?;
    }
    Ok(result)
}

pub fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn string<'a>(value: &'a Value, field: &str) -> Result<&'a str, String> {
    value[field]
        .as_str()
        .ok_or_else(|| format!("Missing string: {field}"))
}

pub fn asset_url(version: Version, name: &str) -> String {
    format!(
        "https://github.com/{REPOSITORY}/releases/download/v{}/{name}",
        version.text()
    )
}

#[derive(Debug)]
pub struct Release {
    pub version: Version,
    pub manifest_url: Option<String>,
    pub signature_url: Option<String>,
}

impl Release {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let json: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if json["draft"] != false || json["prerelease"] != false {
            return Err("Not a public stable release".into());
        }
        let version = Version::parse(string(&json, "tag_name")?)?;
        let assets = json["assets"].as_array().ok_or("Missing release assets")?;
        let find = |name| -> Result<Option<String>, String> {
            let matches: Vec<_> = assets.iter().filter(|v| v["name"] == name).collect();
            if matches.len() > 1 {
                return Err("Duplicate release asset".into());
            }
            matches
                .first()
                .map(|v| {
                    let url = string(v, "browser_download_url")?;
                    if url != asset_url(version, name) {
                        return Err("Unexpected release asset URL".into());
                    }
                    Ok(url.to_owned())
                })
                .transpose()
        };
        Ok(Self {
            version,
            manifest_url: find(MANIFEST_NAME)?,
            signature_url: find(SIGNATURE_NAME)?,
        })
    }
}

#[derive(Debug)]
pub struct Manifest {
    pub version: Version,
    pub url: String,
    pub sha256: String,
    pub size: usize,
}

impl Manifest {
    pub fn verify(
        bytes: &[u8],
        signature_hex: &str,
        key_hex: &str,
        expected: Version,
    ) -> Result<Self, String> {
        let key = VerifyingKey::from_bytes(&unhex::<32>(key_hex)?)
            .map_err(|_| "Invalid update public key")?;
        let signature = Signature::from_bytes(&unhex::<64>(signature_hex.trim())?);
        key.verify_strict(bytes, &signature)
            .map_err(|_| "Update manifest signature rejected")?;
        let json: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if json["schema"] != 1 || json["repository"] != REPOSITORY {
            return Err("Wrong manifest schema or repository".into());
        }
        let version = Version::parse(string(&json, "version")?)?;
        if version != expected {
            return Err("Manifest/release version mismatch".into());
        }
        let url = string(&json, "url")?;
        let name = format!("Organazio-Setup-{}.exe", version.text());
        if url != asset_url(version, &name) {
            return Err("Unexpected setup URL".into());
        }
        let hash = string(&json, "sha256")?;
        unhex::<32>(hash)?;
        let size = json["size"]
            .as_u64()
            .filter(|&n| n > 0 && n <= MAX_SETUP as u64)
            .ok_or("Invalid setup size")? as usize;
        Ok(Self {
            version,
            url: url.to_owned(),
            sha256: hash.to_ascii_lowercase(),
            size,
        })
    }

    pub fn check_payload(&self, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() != self.size || sha256(bytes) != self.sha256 {
            return Err("Setup size or SHA-256 mismatch".into());
        }
        Ok(())
    }
}

/// Never accept a volume root, UNC/network path, traversal, or an NTFS stream.
pub fn validate_directory(path: &Path) -> Result<(), String> {
    let text = path.to_str().ok_or("Installation path must be Unicode")?;
    if !path.is_absolute()
        || text.starts_with(r"\\")
        || text.len() > 180
        || text.contains(['"', '\r', '\n', '\0'])
        || path.parent().is_none()
        || !path.components().any(|p| matches!(p, Component::Normal(_)))
        || path.components().any(|p| matches!(p, Component::ParentDir))
    {
        return Err("Choose a local absolute application folder, not a drive root".into());
    }
    for component in path.components() {
        if let Component::Normal(name) = component {
            let name = name.to_string_lossy();
            let base = name.split('.').next().unwrap_or("").to_ascii_uppercase();
            if name.ends_with(['.', ' '])
                || name.contains([':', '*', '?', '<', '>', '|'])
                || ["CON", "PRN", "AUX", "NUL"].contains(&base.as_str())
                || (base.len() == 4
                    && (base.starts_with("COM") || base.starts_with("LPT"))
                    && matches!(base.as_bytes()[3], b'1'..=b'9'))
            {
                return Err("Unsupported installation folder name".into());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn versions_are_numeric_and_strict() {
        assert!(Version::parse("1.10.0").unwrap() > Version::parse("v1.9.9").unwrap());
        for invalid in ["1.2", "1.2.3-beta", "01.2.3", "1.2.3.4", "1.-2.3", "1.2. 3"] {
            assert!(Version::parse(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn signed_manifest_rejects_tampering_wrong_release_and_wrong_key() {
        let key = SigningKey::from_bytes(&[17; 32]); // Test-only, never a production key.
        let version = Version(1, 3, 4);
        let data = b"example setup payload";
        let manifest = serde_json::json!({
            "schema": 1, "repository": REPOSITORY, "version": version.text(),
            "url": asset_url(version, "Organazio-Setup-1.3.4.exe"),
            "sha256": sha256(data), "size": data.len()
        })
        .to_string();
        let signature = hex(&key.sign(manifest.as_bytes()).to_bytes());
        let public = hex(key.verifying_key().as_bytes());
        let parsed = Manifest::verify(manifest.as_bytes(), &signature, &public, version).unwrap();
        assert_eq!(parsed.version, version);
        parsed.check_payload(data).unwrap();
        assert!(parsed.check_payload(b"changed").is_err());
        assert!(Manifest::verify(b"{}", &signature, &public, version).is_err());
        assert!(
            Manifest::verify(manifest.as_bytes(), &signature, &public, Version(1, 3, 5)).is_err()
        );
        assert!(
            Manifest::verify(manifest.as_bytes(), &signature, &"00".repeat(32), version).is_err()
        );
    }

    #[test]
    fn releases_require_expected_repository_asset_urls() {
        let mut json = serde_json::json!({
            "tag_name": "v1.3.4", "draft": false, "prerelease": false,
            "assets": [{"name": MANIFEST_NAME,
                "browser_download_url": asset_url(Version(1,3,4), MANIFEST_NAME)}]
        });
        assert!(Release::parse(json.to_string().as_bytes()).is_ok());
        json["assets"][0]["browser_download_url"] = "https://example.com/payload".into();
        assert!(Release::parse(json.to_string().as_bytes()).is_err());
        json["prerelease"] = true.into();
        assert!(Release::parse(json.to_string().as_bytes()).is_err());
    }

    #[test]
    fn hashes_and_hex_are_exact() {
        assert_eq!(
            sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(unhex::<32>(&"zz".repeat(32)).is_err());
        assert!(unhex::<32>("abcd").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn folder_policy_rejects_roots_traversal_and_devices() {
        for bad in [
            r"C:\",
            r"relative",
            r"\\server\share\app",
            r"C:\apps\..\Windows",
            r"C:\apps\file:stream",
            r"C:\apps\CON",
            r"C:\apps\bad.",
        ] {
            assert!(validate_directory(Path::new(bad)).is_err(), "{bad}");
        }
        validate_directory(Path::new(r"C:\Users\Дмитрий\Apps\Organazio")).unwrap();
    }
}
