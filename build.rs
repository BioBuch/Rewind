use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let dist_dir = manifest_dir.join("dist");

    let ui_src = dist_dir.join("rewind.exe");
    let daemon_src = dist_dir.join("rewind-daemon.exe");
    let snip_src = dist_dir.join("rewind-snip.exe");

    let ui_dst = out_dir.join("rewind.exe.lzms");
    let daemon_dst = out_dir.join("rewind-daemon.exe.lzms");
    let snip_dst = out_dir.join("rewind-snip.exe.lzms");

    compress_or_empty(&ui_src, &ui_dst);
    compress_or_empty(&daemon_src, &daemon_dst);
    compress_or_empty(&snip_src, &snip_dst);

    println!("cargo:rerun-if-changed=dist/rewind.exe");
    println!("cargo:rerun-if-changed=dist/rewind-daemon.exe");
    println!("cargo:rerun-if-changed=dist/rewind-snip.exe");

    embed_windows_metadata(&out_dir);
}

fn compress_or_empty(src: &PathBuf, dst: &PathBuf) {
    if let Ok(data) = fs::read(src) {
        if !data.is_empty() {
            if let Ok(compressed) = compress_lzms(&data) {
                let _ = fs::write(dst, compressed);
                return;
            }
        }
    }
    if !dst.exists() {
        let _ = fs::write(dst, []);
    }
}

fn compress_lzms(data: &[u8]) -> Result<Vec<u8>, &'static str> {
    const COMPRESS_ALGORITHM_LZMS: u32 = 5;

    #[link(name = "cabinet")]
    extern "system" {
        fn CreateCompressor(
            algorithm: u32,
            allocation_routines: *const std::ffi::c_void,
            compressor_handle: *mut isize,
        ) -> i32;
        fn Compress(
            compressor_handle: isize,
            uncompressed_data: *const u8,
            uncompressed_data_size: usize,
            compressed_buffer: *mut u8,
            compressed_buffer_size: usize,
            compressed_data_size: *mut usize,
        ) -> i32;
        fn CloseCompressor(compressor_handle: isize) -> i32;
    }

    unsafe {
        let mut handle: isize = 0;
        if CreateCompressor(COMPRESS_ALGORITHM_LZMS, std::ptr::null(), &mut handle) == 0 {
            return Err("CreateCompressor failed");
        }
        let mut compressed_size: usize = 0;
        let _ = Compress(
            handle,
            data.as_ptr(),
            data.len(),
            std::ptr::null_mut(),
            0,
            &mut compressed_size,
        );
        if compressed_size == 0 {
            CloseCompressor(handle);
            return Err("Compress size query failed");
        }
        let mut out = vec![0u8; compressed_size];
        let mut actual_size: usize = 0;
        let ok = Compress(
            handle,
            data.as_ptr(),
            data.len(),
            out.as_mut_ptr(),
            out.len(),
            &mut actual_size,
        );
        CloseCompressor(handle);
        if ok == 0 {
            return Err("Compress failed");
        }
        out.truncate(actual_size);
        Ok(out)
    }
}

fn embed_windows_metadata(out_dir: &Path) {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let Some(rc_exe) = find_rc_exe() else {
        return;
    };

    let ver = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "1.0.0".to_owned());
    let mut parts = ver.split('.').map(|s| s.parse::<u32>().unwrap_or(0));
    let (maj, min, pat) = (
        parts.next().unwrap_or(1),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    );

    let manifest_path = out_dir.join("rewind.manifest");
    let manifest = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="1.0.0.0" processorArchitecture="*" name="BioBuch.Rewind" type="win32"/>
  <description>Rewind Game Clipper</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#;
    let _ = fs::write(&manifest_path, manifest);

    let rc_path = out_dir.join("rewind.rc");
    let res_path = out_dir.join("rewind.res");
    let manifest_escaped = manifest_path.to_string_lossy().replace('\\', "\\\\");

    let mut icon_line = String::new();
    let png_path = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("assets")
        .join("icon_blue.png");
    println!("cargo:rerun-if-changed=assets/icon_blue.png");
    if let Ok(png_bytes) = fs::read(&png_path) {
        if png_bytes.len() > 24 && &png_bytes[..8] == b"\x89PNG\r\n\x1a\n" {
            let ico_path = out_dir.join("rewind_app.ico");
            let mut ico = Vec::with_capacity(22 + png_bytes.len());
            ico.extend_from_slice(&0_u16.to_le_bytes());
            ico.extend_from_slice(&1_u16.to_le_bytes());
            ico.extend_from_slice(&1_u16.to_le_bytes());
            ico.push(0);

            ico.push(0);

            ico.push(0);
            ico.push(0);
            ico.extend_from_slice(&1_u16.to_le_bytes());
            ico.extend_from_slice(&32_u16.to_le_bytes());
            ico.extend_from_slice(&(png_bytes.len() as u32).to_le_bytes());
            ico.extend_from_slice(&22_u32.to_le_bytes());
            ico.extend_from_slice(&png_bytes);
            if fs::write(&ico_path, ico).is_ok() {
                let ico_escaped = ico_path.to_string_lossy().replace('\\', "\\\\");
                icon_line = format!("1 ICON \"{ico_escaped}\"\n");
            }
        }
    }

    let rc_src = format!(
        r#"{icon_line}1 24 "{manifest_escaped}"

1 VERSIONINFO
FILEVERSION {maj},{min},{pat},0
PRODUCTVERSION {maj},{min},{pat},0
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "Comments", "Open-source local game replay clipper (GPL-3.0)\0"
      VALUE "CompanyName", "BioBuch\0"
      VALUE "FileDescription", "Rewind Game Clipper\0"
      VALUE "FileVersion", "{ver}.0\0"
      VALUE "InternalName", "Rewind\0"
      VALUE "LegalCopyright", "GPL-3.0-only\0"
      VALUE "OriginalFilename", "Rewind.exe\0"
      VALUE "ProductName", "Rewind\0"
      VALUE "ProductVersion", "{ver}.0\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let _ = fs::write(&rc_path, rc_src);

    let ok = std::process::Command::new(rc_exe)
        .args(["/nologo", "/fo"])
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok && res_path.exists() {
        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    }
}

fn find_rc_exe() -> Option<PathBuf> {
    let kits = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = fs::read_dir(&kits) {
        let mut versions: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        versions.sort();
        for dir in versions.into_iter().rev() {
            let cand = dir.join("x64").join("rc.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}
