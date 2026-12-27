use std::{env, fs, path::PathBuf};

fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/main.slint", config).expect("la interfaz no compila");

    println!("cargo:rerun-if-changed=ui/brisa.ico");
    println!("cargo:rerun-if-changed=build.rs");
    let to = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("brisa.res");
    fs::write(&to, resources()).unwrap();
    println!("cargo:rustc-link-arg-bins={}", to.display());
}

/// Icono, versión y manifiesto en formato .res, que aceptan tanto el enlazador de Microsoft como el de LLVM.
/// Así no hace falta el SDK de Windows para compilar.
fn resources() -> Vec<u8> {
    let mut out = entry(0, 0, 0, &[]);
    let ico = fs::read("ui/brisa.ico").expect("ui/brisa.ico");
    let u16_at = |i: usize| u16::from_le_bytes([ico[i], ico[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes(ico[i..i + 4].try_into().unwrap()) as usize;
    let mut group = ico[..6].to_vec();
    for i in 0..u16_at(4) {
        let e = 6 + 16 * usize::from(i);
        let (size, from) = (u32_at(e + 8), u32_at(e + 12));
        out.extend(entry(3, i + 1, 0x1010, &ico[from..from + size]));
        group.extend(&ico[e..e + 12]);
        group.extend((i + 1).to_le_bytes());
    }
    out.extend(entry(14, 1, 0x1030, &group));
    out.extend(entry(16, 1, 0x30, &version()));
    out.extend(entry(24, 1, 0x30, MANIFEST.as_bytes()));
    out
}

fn entry(kind: u16, id: u16, flags: u16, data: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend((data.len() as u32).to_le_bytes());
    v.extend(32u32.to_le_bytes());
    for x in [0xffff, kind, 0xffff, id, 0, 0, flags, 0x0409] {
        v.extend(x.to_le_bytes());
    }
    v.extend([0; 8]);
    v.extend(data);
    v.resize(v.len().next_multiple_of(4), 0);
    v
}

fn version() -> Vec<u8> {
    // Bloque: longitud, longitud del valor, tipo, clave, relleno, valor, hijos.
    fn block(key: &str, value: &[u8], value_len: u16, text: bool, children: &[Vec<u8>]) -> Vec<u8> {
        let mut v = vec![0, 0];
        v.extend(value_len.to_le_bytes());
        v.extend(u16::from(text).to_le_bytes());
        v.extend(wide(key));
        v.resize(v.len().next_multiple_of(4), 0);
        v.extend(value);
        for c in children {
            v.resize(v.len().next_multiple_of(4), 0);
            v.extend(c);
        }
        let len = (v.len() as u16).to_le_bytes();
        v[..2].copy_from_slice(&len);
        v
    }
    fn wide(s: &str) -> Vec<u8> {
        s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let n: Vec<u32> = version.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    let (high, low) = (n[0] << 16 | n[1], n[2] << 16);
    let fixed: Vec<u8> = [0xfeef04bdu32, 0x10000, high, low, high, low, 0x3f, 0, 0x40004, 1, 0, 0, 0].iter().flat_map(|x| x.to_le_bytes()).collect();
    let about = env::var("CARGO_PKG_DESCRIPTION").unwrap();
    let strings = [
        ("CompanyName", "Brisa"), ("FileDescription", "Brisa"), ("Comments", &about), ("FileVersion", &version), ("InternalName", "brisa"),
        ("LegalCopyright", "GPL-3.0-or-later"), ("OriginalFilename", "brisa.exe"), ("ProductName", "Brisa"), ("ProductVersion", &version),
    ]
    .map(|(k, v)| block(k, &wide(v), v.encode_utf16().count() as u16 + 1, true, &[]));
    let table = block("040904b0", &[], 0, true, &strings);
    let var = block("Translation", &[0x09, 0x04, 0xb0, 0x04], 4, false, &[]);
    block("VS_VERSION_INFO", &fixed, 52, false, &[block("StringFileInfo", &[], 0, true, &[table]), block("VarFileInfo", &[], 0, true, &[var])])
}

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
  </windowsSettings></application>
</assembly>
"#;
