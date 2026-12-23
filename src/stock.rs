//! Persistent helper process that runs the stock ArcSoft HDR detector
//! (`libarcsoft_hdr_detection.so`) on request. The helper is launched with
//! the clean-room bionic/version shim in its environment; the proprietary
//! libraries stay in the user's private stock directory and are never
//! packaged or committed.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

use serde_json::Value;

struct Helper {
    child: Child,
    stdin: std::process::ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct StockDetector {
    helper: Mutex<Option<Helper>>,
}

impl StockDetector {
    pub fn new() -> Self {
        Self {
            helper: Mutex::new(None),
        }
    }

    fn root() -> PathBuf {
        if let Some(value) = std::env::var_os("DUXCAMERA_STOCK_DIR") {
            if !value.is_empty() {
                return PathBuf::from(value);
            }
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/home/kidult226"));
        home.join(".local/share/dux-camera/stock")
    }

    fn libs_dir(root: &PathBuf) -> PathBuf {
        std::env::var_os("DUXCAMERA_STOCK_LIBS")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("libs"))
    }

    fn shims_dir(root: &PathBuf) -> PathBuf {
        if let Some(value) = std::env::var_os("DUXCAMERA_STOCK_SHIMS") {
            if !value.is_empty() {
                return PathBuf::from(value);
            }
        }
        let packaged = PathBuf::from("/usr/lib/dux-camera/stock-shims");
        if packaged.join("liblog.so").exists() {
            return packaged;
        }
        root.join("shims")
    }

    fn helper_path() -> Option<PathBuf> {
        if let Some(value) = std::env::var_os("DUXCAMERA_STOCK_HELPER") {
            let path = PathBuf::from(value);
            if path.exists() {
                return Some(path);
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let sibling = dir.join("duxcamera-stock");
                if sibling.exists() {
                    return Some(sibling);
                }
            }
        }
        let packaged = PathBuf::from("/usr/lib/dux-camera/duxcamera-stock");
        packaged.exists().then_some(packaged)
    }

    pub fn available(&self) -> (bool, String) {
        let root = Self::root();
        let libs = Self::libs_dir(&root);
        let shims = Self::shims_dir(&root);
        let helper = Self::helper_path();
        let lib = libs.join("libarcsoft_hdr_detection.so");
        let base = libs.join("libmpbase.so");
        let shim_ok = shims.join("liblog.so").exists()
            && shims.join("libc.so").exists()
            && shims.join("libm.so").exists()
            && shims.join("libdl.so").exists();
        if helper.is_none() {
            return (false, "duxcamera-stock helper 未安装".into());
        }
        if !lib.exists() || !base.exists() {
            return (
                false,
                format!("原厂算法库未准备：{} 缺少 ArcSoft HDRD/libmpbase", libs.display()),
            );
        }
        if !shim_ok {
            return (false, format!("兼容 shim 未准备：{}", shims.display()));
        }
        (true, "ArcSoft HDRD（HDR 场景检测）已接线；BST/Meishe 尚未接线".into())
    }

    fn spawn(&self) -> Result<Helper, String> {
        let root = Self::root();
        let libs = Self::libs_dir(&root);
        let shims = Self::shims_dir(&root);
        let helper_path =
            Self::helper_path().ok_or_else(|| "duxcamera-stock helper 未安装".to_string())?;
        let lib = libs.join("libarcsoft_hdr_detection.so");
        if !lib.exists() {
            return Err(format!("缺少 {}", lib.display()));
        }
        let library_path = format!(
            "{}:{}{}",
            shims.display(),
            libs.display(),
            std::env::var("LD_LIBRARY_PATH")
                .map(|v| format!(":{v}"))
                .unwrap_or_default()
        );
        let preload = format!("{}/liblog.so:/usr/lib/libm.so.6", shims.display());
        let mut child = Command::new(&helper_path)
            .arg("--lib")
            .arg(&lib)
            .env("LD_LIBRARY_PATH", library_path)
            .env("LD_PRELOAD", preload)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn {}: {e}", helper_path.display()))?;
        let stdin = child.stdin.take().ok_or("helper stdin unavailable")?;
        let stdout = child.stdout.take().ok_or("helper stdout unavailable")?;
        let mut stdout = BufReader::new(stdout);
        let mut line = String::new();
        stdout
            .read_line(&mut line)
            .map_err(|e| format!("helper ready read: {e}"))?;
        let ready: Value = serde_json::from_str(line.trim())
            .map_err(|e| format!("helper ready json: {e} ({line:?})"))?;
        if ready.get("ready").and_then(Value::as_bool) != Some(true) {
            return Err(format!("ArcSoft HDRD 初始化失败: {line}"));
        }
        Ok(Helper {
            child,
            stdin,
            stdout,
        })
    }

    pub fn detect_hdr(&self, width: u32, height: u32, bgra: &[u8]) -> Result<Value, String> {
        if bgra.len() < width as usize * height as usize * 4 {
            return Err("frame buffer too small".into());
        }
        let mut guard = self.helper.lock().unwrap_or_else(|p| p.into_inner());
        if guard.is_none() {
            *guard = Some(self.spawn()?);
        }
        let helper = guard.as_mut().expect("helper spawned");
        let result = (|| -> Result<Value, String> {
            let len = bgra.len() as u32;
            helper
                .stdin
                .write_all(&width.to_le_bytes())
                .and_then(|_| helper.stdin.write_all(&height.to_le_bytes()))
                .and_then(|_| helper.stdin.write_all(&len.to_le_bytes()))
                .and_then(|_| helper.stdin.write_all(bgra))
                .and_then(|_| helper.stdin.flush())
                .map_err(|e| format!("helper write: {e}"))?;
            let mut line = String::new();
            helper
                .stdout
                .read_line(&mut line)
                .map_err(|e| format!("helper read: {e}"))?;
            if line.trim().is_empty() {
                return Err("helper exited without reply".into());
            }
            let value: Value = serde_json::from_str(line.trim())
                .map_err(|e| format!("helper json: {e} ({line:?})"))?;
            if let Some(error) = value.get("error").and_then(Value::as_str) {
                return Err(error.to_string());
            }
            Ok(value)
        })();
        if result.is_err() {
            let _ = guard.take();
        }
        result
    }
}


fn rd_u16(data: &[u8], off: usize) -> Result<u16, String> {
    data.get(off..off + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| "ELF truncated".into())
}
fn rd_u32(data: &[u8], off: usize) -> Result<u32, String> {
    data.get(off..off + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| "ELF truncated".into())
}
fn rd_u64(data: &[u8], off: usize) -> Result<u64, String> {
    data.get(off..off + 8)
        .map(|b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
        .ok_or_else(|| "ELF truncated".into())
}

/// Clear Android bionic symbol-version references and skip static C++
/// initializers in a private copy of a stock ELF64 library.
fn patch_stock_elf(data: &mut [u8]) -> Result<(), String> {
    if data.len() < 0x40 || &data[0..4] != b"\x7fELF" || data[4] != 2 || data[5] != 1 {
        return Err("not ELF64 little-endian".into());
    }
    let shoff = rd_u64(data, 0x28)? as usize;
    let shentsize = rd_u16(data, 0x3a)? as usize;
    let shnum = rd_u16(data, 0x3c)? as usize;
    let shstrndx = rd_u16(data, 0x3e)? as usize;
    if shnum == 0 || shstrndx >= shnum || shoff.checked_add(shnum * shentsize).map_or(true, |end| end > data.len()) {
        return Err("bad ELF section table".into());
    }
    let mut sections = Vec::with_capacity(shnum);
    for i in 0..shnum {
        let off = shoff + i * shentsize;
        let name = rd_u32(data, off)? as usize;
        let sh_offset = rd_u64(data, off + 0x18)? as usize;
        let sh_size = rd_u64(data, off + 0x20)? as usize;
        sections.push((name, sh_offset, sh_size));
    }
    let (_, str_off, str_size) = sections[shstrndx];
    let names = data
        .get(str_off..str_off.saturating_add(str_size))
        .ok_or("bad section string table")?
        .to_vec();
    let name_of = |idx: usize| -> String {
        if idx >= names.len() {
            return String::new();
        }
        let end = names[idx..].iter().position(|&b| b == 0).unwrap_or(names.len() - idx);
        String::from_utf8_lossy(&names[idx..idx + end]).into_owned()
    };
    let mut seen_version = false;
    let mut seen_dynamic = false;
    for &(name_idx, off, size) in &sections {
        match name_of(name_idx).as_str() {
            ".gnu.version" => {
                seen_version = true;
                let count = size / 2;
                if off + count * 2 > data.len() {
                    return Err("bad .gnu.version section".into());
                }
                for j in 1..count {
                    data[off + j * 2] = 1;
                    data[off + j * 2 + 1] = 0;
                }
            }
            ".dynamic" => {
                seen_dynamic = true;
                if off + size > data.len() {
                    return Err("bad .dynamic section".into());
                }
                let mut p = off;
                while p + 16 <= off + size {
                    let tag = rd_u64(data, p)?;
                    if tag == 0 {
                        break;
                    }
                    if tag == 27 {
                        // DT_INIT_ARRAYSZ: skip bionic C++ static constructors.
                        data[p + 8..p + 16].fill(0);
                    }
                    p += 16;
                }
            }
            _ => {}
        }
    }
    if !seen_version && !seen_dynamic {
        return Err("no .gnu.version or .dynamic section".into());
    }
    Ok(())
}

pub fn prepare(source_dir: &str, dest_dir: Option<&str>) -> Result<Value, String> {
    use std::path::{Path, PathBuf};
    let src_root = PathBuf::from(source_dir);
    let mut candidates = Vec::new();
    candidates.push(src_root.clone());
    candidates.push(src_root.join("lib/arm64-v8a"));
    candidates.push(src_root.join("libs"));
    let find = |name: &str| -> Option<PathBuf> {
        candidates
            .iter()
            .map(|d| d.join(name))
            .find(|p| p.is_file())
    };
    let hdr = find("libarcsoft_hdr_detection.so")
        .ok_or_else(|| format!("未找到 libarcsoft_hdr_detection.so（在 {}）", src_root.display()))?;
    let mpbase = find("libmpbase.so")
        .ok_or_else(|| format!("未找到 libmpbase.so（在 {}）", src_root.display()))?;
    let dest = match dest_dir {
        Some(path) if !path.is_empty() => PathBuf::from(path),
        _ => StockDetector::root(),
    };
    let libs = dest.join("libs");
    std::fs::create_dir_all(&libs).map_err(|e| format!("create {}: {e}", libs.display()))?;
    for (name, src) in [
        ("libarcsoft_hdr_detection.so", &hdr),
        ("libmpbase.so", &mpbase),
    ] {
        let mut bytes = std::fs::read(src).map_err(|e| format!("read {}: {e}", src.display()))?;
        patch_stock_elf(&mut bytes).map_err(|e| format!("{}: {e}", src.display()))?;
        let out = libs.join(name);
        std::fs::write(&out, &bytes).map_err(|e| format!("write {}: {e}", out.display()))?;
    }
    Ok(serde_json::json!({
        "ok": true,
        "source": src_root.to_string_lossy(),
        "dest": dest.to_string_lossy(),
        "files": ["libs/libarcsoft_hdr_detection.so", "libs/libmpbase.so"],
        "note": "cleared .gnu.version and zeroed DT_INIT_ARRAYSZ on private copies"
    }))
}
