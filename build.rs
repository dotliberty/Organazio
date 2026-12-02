use std::{env, fs, path::PathBuf};

fn word(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

fn dword(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn push_word(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_dword(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

/// Append one DWORD-aligned resource with ordinal type and name.
fn resource(output: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    push_dword(output, data.len().try_into().expect("resource too large"));
    push_dword(output, 32);
    for value in [0xffff, kind, 0xffff, name] {
        push_word(output, value);
    }
    push_dword(output, 0);
    push_word(output, if kind == 0 { 0 } else { 0x1030 });
    push_word(output, 0);
    push_dword(output, 0);
    push_dword(output, 0);
    output.extend_from_slice(data);
    while !output.len().is_multiple_of(4) {
        output.push(0);
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=ORGANAZIO_SETUP_ENGINE");
    println!("cargo:rerun-if-env-changed=ORGANAZIO_UPDATE_PUBLIC_KEY_HEX");
    println!("cargo:rerun-if-changed=installer/update-public-key.hex");
    let public = env::var("ORGANAZIO_UPDATE_PUBLIC_KEY_HEX")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| fs::read_to_string("installer/update-public-key.hex").ok());
    if let Some(public) = public {
        let public = public.trim();
        assert!(
            public.len() == 64 && public.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid update PUBLIC key"
        );
        println!("cargo:rustc-env=ORGANAZIO_UPDATE_PUBLIC_KEY_HEX={public}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    let payload = if let Some(path) = env::var_os("ORGANAZIO_SETUP_ENGINE") {
        println!("cargo:rerun-if-changed={}", PathBuf::from(&path).display());
        fs::read(path).expect("read NSIS setup engine")
    } else {
        Vec::new()
    };
    fs::write(out.join("setup-engine.bin"), payload).expect("write setup payload");
    println!("cargo:rerun-if-changed=assets/organazio.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let icon = fs::read("assets/organazio.ico").expect("read application icon");
    assert!(icon.len() >= 6, "truncated ICO header");
    assert_eq!(word(&icon, 0), 0, "invalid ICO reserved field");
    assert_eq!(word(&icon, 2), 1, "expected ICO, not cursor");
    let count = word(&icon, 4);
    assert!(count > 0, "empty ICO");
    assert!(
        icon.len() >= 6 + usize::from(count) * 16,
        "truncated ICO directory"
    );
    let mut output = Vec::new();
    resource(&mut output, 0, 0, &[]);
    let mut group = vec![0, 0, 1, 0];
    push_word(&mut group, count);
    for index in 0..count {
        let entry = 6 + usize::from(index) * 16;
        let size = dword(&icon, entry + 8) as usize;
        let start = dword(&icon, entry + 12) as usize;
        let end = start.checked_add(size).expect("ICO offset overflow");
        assert!(
            start >= 6 + usize::from(count) * 16 && end <= icon.len(),
            "ICO image out of bounds"
        );
        resource(&mut output, 3, index + 1, &icon[start..end]);
        group.extend_from_slice(&icon[entry..entry + 12]);
        push_word(&mut group, index + 1);
    }
    resource(&mut output, 14, 1, &group);
    let manifest = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="Organazio" version="{}.0" processorArchitecture="*"/>
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
      processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
</assembly>"#,
        env::var("CARGO_PKG_VERSION").expect("Cargo package version")
    );
    resource(&mut output, 24, 1, manifest.as_bytes());
    let path = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR")).join("organazio.res");
    fs::write(&path, output).expect("write Windows icon resources");
    println!("cargo:rustc-link-arg={}", path.display());
}
