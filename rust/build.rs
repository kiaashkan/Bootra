//! Embeds the Windows application manifest (requireAdministrator + DPI
//! awareness) and the Bootra icon (resource id 1) into Bootra.exe via
//! windres, so the single portable exe asks for admin rights on
//! double-click, like Rufus portable.

use std::path::PathBuf;

fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    if !target.contains("windows") {
        return;
    }
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let manifest = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="{version}.0" name="Bootra"/>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="requireAdministrator" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{{1f676c76-80e1-4239-95bb-83d0f6d0da78}}"/>
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#);
    let manifest_path = out_dir.join("bootra.manifest");
    std::fs::write(&manifest_path, manifest).unwrap();
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon_path = manifest_dir.join("assets").join("bootra.ico");
    println!("cargo:rerun-if-changed={}", icon_path.display());
    let esc = |p: &PathBuf| {
        p.to_string_lossy().replace('\\', "/").replace('"', "")
    };
    let rc_path = out_dir.join("bootra.rc");
    std::fs::write(
        &rc_path,
        format!(
            "1 ICON \"{}\"\n1 24 \"{}\"\n",
            esc(&icon_path),
            esc(&manifest_path)
        ),
    )
    .unwrap();
    let obj_path = out_dir.join("bootra_res.o");

    println!("cargo:rerun-if-env-changed=BOOTRA_WINDRES");
    let arch_prefix = if target.starts_with("i686") {
        "i686-w64-mingw32"
    } else {
        "x86_64-w64-mingw32"
    };
    let windres = std::env::var("BOOTRA_WINDRES").unwrap_or_else(|_| {
        let local = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(format!(
            "workspace/tools/mingw/usr/bin/{arch_prefix}-windres"
        ));
        if local.exists() {
            local.to_string_lossy().into_owned()
        } else {
            format!("{arch_prefix}-windres")
        }
    });
    let status = std::process::Command::new(&windres)
        .arg(&rc_path)
        .arg("-O")
        .arg("coff")
        .arg("-o")
        .arg(&obj_path)
        .status()
        .expect("failed to run windres");
    assert!(status.success(), "windres failed");
    println!("cargo:rustc-link-arg={}", obj_path.display());
    println!("cargo:rerun-if-changed=build.rs");
}
