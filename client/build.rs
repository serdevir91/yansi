//! Windows only: embed the app icon and version info into yansi.exe (needs a mingw windres).
use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=../assets/yansi.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let ico = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../assets/yansi.ico");
    let v = env::var("CARGO_PKG_VERSION").unwrap();
    let nums: Vec<u32> = v.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    let (a, b, c) = (nums[0], nums.get(1).copied().unwrap_or(0), nums.get(2).copied().unwrap_or(0));
    let rc = format!(
        r#"1 ICON "{ico}"
1 VERSIONINFO
FILEVERSION {a},{b},{c},0
PRODUCTVERSION {a},{b},{c},0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Erdevir Labs"
      VALUE "FileDescription", "Yansi remote desktop"
      VALUE "FileVersion", "{v}"
      VALUE "InternalName", "yansi"
      VALUE "OriginalFilename", "yansi.exe"
      VALUE "ProductName", "Yansi"
      VALUE "ProductVersion", "{v}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        ico = ico.display().to_string().replace('\\', "/"),
    );
    let rc_path = out.join("yansi.rc");
    std::fs::write(&rc_path, rc).unwrap();
    let obj = out.join("yansi_res.o");
    let windres = env::var("WINDRES").unwrap_or_else(|_| {
        if cfg!(windows) { "windres".into() } else { "x86_64-w64-mingw32-windres".into() }
    });
    let st = Command::new(&windres)
        .args(["-O", "coff", "-i"])
        .arg(&rc_path)
        .arg("-o")
        .arg(&obj)
        .status()
        .unwrap_or_else(|e| panic!("cannot run {windres}: {e}"));
    assert!(st.success(), "windres failed");
    println!("cargo:rustc-link-arg-bins={}", obj.display());
}
