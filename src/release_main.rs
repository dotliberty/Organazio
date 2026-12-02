//! Publisher-only helper. Never included in the setup payload.
#![forbid(unsafe_code)]
#![allow(dead_code)]
mod distribution;

use distribution::{asset_url, hex, sha256, Manifest, Version, MAX_SETUP};
use ed25519_dalek::{Signer, SigningKey};
use std::{fs, io::Write, path::Path};
use zeroize::Zeroizing;

fn signing_key(path: &Path) -> Result<SigningKey, String> {
    let bytes =
        Zeroizing::new(fs::read(path).map_err(|e| format!("Cannot read signing seed: {e}"))?);
    let seed: &[u8; 32] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| "Signing seed must contain exactly 32 bytes")?;
    Ok(SigningKey::from_bytes(seed))
}

fn write_exact(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if path.exists() {
        return if fs::read(path).map_err(|e| e.to_string())? == bytes {
            Ok(())
        } else {
            Err(format!(
                "Refusing to overwrite a different file: {}",
                path.display()
            ))
        };
    }
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())
}

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.first().and_then(|a|a.to_str()) {
        Some("public-key") if args.len()==3 => {
            let key=signing_key(Path::new(&args[1]))?;
            let public=key.verifying_key().to_bytes();
            let text=format!("{}\n",hex(&public));
            write_exact(Path::new(&args[2]),text.as_bytes())?;
            println!("Public key saved. Fingerprint: {}",sha256(&public));
        }
        Some("sign") if args.len()==4 => {
            let key=signing_key(Path::new(&args[1]))?;
            let version=Version::parse(env!("CARGO_PKG_VERSION"))?;
            let name=format!("Organazio-Setup-{}.exe",version.text());
            let setup=Path::new(&args[2]);
            if setup.file_name().and_then(|n|n.to_str())!=Some(name.as_str()) {
                return Err("Setup filename does not match the Cargo version".into());
            }
            let payload=fs::read(setup).map_err(|e|e.to_string())?;
            if payload.is_empty() || payload.len()>MAX_SETUP {return Err("Setup size is outside update limits".into());}
            let manifest=serde_json::json!({
                "schema":1,"repository":distribution::REPOSITORY,"version":version.text(),
                "url":asset_url(version,&name),"size":payload.len(),"sha256":sha256(&payload)
            });
            let mut bytes=serde_json::to_vec_pretty(&manifest).map_err(|e|e.to_string())?;
            bytes.push(b'\n');
            let signature=format!("{}\n",hex(&key.sign(&bytes).to_bytes()));
            let public=hex(key.verifying_key().as_bytes());
            Manifest::verify(&bytes,&signature,&public,version)?.check_payload(&payload)?;
            let output=Path::new(&args[3]);
            fs::create_dir_all(output).map_err(|e|e.to_string())?;
            let sums=format!("{}  {}\n{}  {}\n{}  {}\n",sha256(&payload),name,
                sha256(&bytes),distribution::MANIFEST_NAME,
                sha256(signature.as_bytes()),distribution::SIGNATURE_NAME);
            for (file,contents) in [
                (name.as_str(),payload.as_slice()),
                (distribution::MANIFEST_NAME,bytes.as_slice()),
                (distribution::SIGNATURE_NAME,signature.as_bytes()),
                ("SHA256SUMS.txt",sums.as_bytes()),
            ] {write_exact(&output.join(file),contents)?;}
            println!("Signed and verified Organazio {}. Public artifacts: {}",version.text(),output.display());
        }
        _=>return Err("Usage: organazio-release public-key <seed> <public-file> | sign <seed> <setup-exe> <output-dir>".into()),
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
