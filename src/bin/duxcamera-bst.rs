//! Direct ABI bridge to the stock BST AI scene / single-camera bokeh
//! libraries. Runs in a separate helper process under the clean-room shim
//! (LD_PRELOAD + patched library copies), because the stock libraries skip
//! bionic static constructors and their C++ ABI is only exercised here.
//!
//! Usage:
//!   duxcamera-bst bokeh --lib-dir DIR --assets-dir DIR --width W --height H \
//!       --input in.nv12 --output out.nv12 [--frame-type 0] [--camera-id 0] \
//!       [--blur-level 50] [--rotation 0] [--face-rect x,y,w,h[;x,y,w,h]] \
//!       [--face-cascade assets/face.xml]
//!   duxcamera-bst scene --lib-dir DIR --assets-dir DIR --width W --height H \
//!       --input in.nv12 [--output out.nv12] [--frame-type 1] [--config PATH]
//!   duxcamera-bst filter --lib-dir DIR --assets-dir DIR --width W --height H \
//!       --input in.nv12 --output out.nv12 [--frame-type 1] [--filter-no N] \
//!       [--strength 10]
//!   duxcamera-bst serve-filter --lib-dir DIR --assets-dir DIR [--frame-type 0]
//!   duxcamera-bst serve-bokeh --lib-dir DIR --assets-dir DIR
//!       [--frame-type 1] [--face-cascade assets/face.xml] [--init-entries safe]
//!   duxcamera-bst serve-faces --face-cascade assets/face.xml
//!       (binary protocol on stdin/stdout: u32 w, u32 h, NV12 -> u32 count,
//!        count * i32 x,y,w,h)

use std::ffi::{c_char, c_int, c_void, CString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};

#[path = "../face_haar.rs"]
mod face_haar;

const RTLD_NOW: c_int = 2;
const RTLD_GLOBAL: c_int = 0x100;

extern "C" {
    fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlinfo(handle: *mut c_void, request: c_int, info: *mut c_void) -> c_int;
    fn _exit(code: c_int) -> !;
}

#[repr(C)]
struct LinkMap {
    l_addr: usize,
    l_name: *const c_char,
    l_ld: *mut c_void,
    l_next: *mut LinkMap,
    l_prev: *mut LinkMap,
}

const RTLD_DI_LINKMAP: c_int = 2;

fn library_base(handle: *mut c_void) -> Result<usize, String> {
    let mut map: *mut LinkMap = std::ptr::null_mut();
    let rc = unsafe {
        dlinfo(
            handle,
            RTLD_DI_LINKMAP,
            (&mut map as *mut *mut LinkMap).cast::<c_void>(),
        )
    };
    if rc != 0 || map.is_null() {
        return Err(format!("dlinfo LINKMAP failed: rc={rc}"));
    }
    let base = unsafe { (*map).l_addr };
    Ok(base)
}

fn u16_at(data: &[u8], off: usize) -> Option<u16> {
    data.get(off..off + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
}
fn u32_at(data: &[u8], off: usize) -> Option<u32> {
    data.get(off..off + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}
fn u64_at(data: &[u8], off: usize) -> Option<u64> {
    data.get(off..off + 8)
        .map(|b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
}

fn section_vaddr(path: &Path, wanted: &str) -> Result<(usize, usize), String> {
    let data = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    if data.len() < 0x40 || &data[0..4] != b"\x7fELF" || data[4] != 2 || data[5] != 1 {
        return Err(format!("{}: not ELF64 LE", path.display()));
    }
    let shoff = u64_at(&data, 0x28).ok_or("ELF shoff")? as usize;
    let shentsize = u16_at(&data, 0x3a).ok_or("ELF shentsize")? as usize;
    let shnum = u16_at(&data, 0x3c).ok_or("ELF shnum")? as usize;
    let shstrndx = u16_at(&data, 0x3e).ok_or("ELF shstrndx")? as usize;
    if shentsize < 0x40 || shnum == 0 || shstrndx >= shnum {
        return Err("bad ELF section table".into());
    }
    let str_off = u64_at(&data, shoff + shstrndx * shentsize + 0x18).ok_or("strtab off")? as usize;
    let str_size = u64_at(&data, shoff + shstrndx * shentsize + 0x20).ok_or("strtab size")? as usize;
    let names = data
        .get(str_off..str_off.saturating_add(str_size))
        .ok_or("ELF strtab")?;
    for i in 0..shnum {
        let off = shoff + i * shentsize;
        let name_idx = u32_at(&data, off).ok_or("sh_name")? as usize;
        if name_idx >= names.len() {
            continue;
        }
        let end = names[name_idx..]
            .iter()
            .position(|&b| b == 0)
            .map(|p| name_idx + p)
            .unwrap_or(names.len());
        if &names[name_idx..end] == wanted.as_bytes() {
            let addr = u64_at(&data, off + 0x10).ok_or("sh_addr")? as usize;
            let size = u64_at(&data, off + 0x20).ok_or("sh_size")? as usize;
            return Ok((addr, size));
        }
    }
    Err(format!("{}: no {wanted} section", path.display()))
}

fn run_init_entries(path: &Path, handle: *mut c_void, spec: &str) -> Result<(), String> {
    if spec.is_empty() || spec == "none" {
        return Ok(());
    }
    let base = library_base(handle)?;
    let (addr, size) = section_vaddr(path, ".init_array")?;
    let count = size / 8;
    let mut indices = Vec::new();
    if spec == "all" {
        indices.extend(0..count);
    } else {
        for part in spec.split(',') {
            if let Some((a, b)) = part.split_once('-') {
                let a: usize = a.parse().map_err(|_| "bad init range")?;
                let b: usize = b.parse().map_err(|_| "bad init range")?;
                indices.extend(a..=b.min(count.saturating_sub(1)));
            } else if part == "safe" {
                // entries 0..=4 and last three global initializers; skip the
                // large block of tiny atexit string constructors that pull in
                // bionic C++ runtime state.
                indices.extend(0..=4.min(count.saturating_sub(1)));
                if count >= 3 {
                    indices.extend(count - 3..count);
                }
            } else {
                indices.push(part.parse().map_err(|_| "bad init index")?);
            }
        }
    }
    for index in indices {
        if index >= count {
            continue;
        }
        let slot = (base + addr + index * 8) as *const usize;
        let target = unsafe { *slot };
        if target == 0 {
            eprintln!("init[{index}] = null");
            continue;
        }
        eprintln!("init[{index}] -> {target:#x}");
        let func: unsafe extern "C" fn() = unsafe { std::mem::transmute(target) };
        unsafe { func() };
    }
    Ok(())
}

#[repr(C)]
struct YuvFrameMetadata {
    y: *const u8,
    u: *const u8,
    pad0: u32,
    width: u32,
    height: u32,
    stride: u32,
    tail: [u8; 24],
}

const _: () = assert!(std::mem::size_of::<YuvFrameMetadata>() == 56);

type BokehCtor = unsafe extern "C" fn(*mut c_void);
type BokehInit =
    unsafe extern "C" fn(*mut c_void, c_int, *const c_char, *const c_char, u16, c_int) -> c_int;
type BokehSetParam = unsafe extern "C" fn(
    *mut c_void,
    c_int,
    c_int,
    c_int,
    *const c_int,
    c_int,
) -> c_int;
type BokehProcess = unsafe extern "C" fn(
    *mut c_void,
    *const YuvFrameMetadata,
    u16,
    c_int,
    c_int,
    c_int,
    c_int,
    c_int,
    c_int,
) -> c_int;

type SceneCtor = unsafe extern "C" fn(*mut c_void);
type SceneInit = unsafe extern "C" fn(*mut c_void, c_int, *const c_char) -> c_int;
#[repr(C)]
struct FilterInitCfg {
    path: *const c_char,
    rest: [u8; 32],
}

const _: () = assert!(std::mem::size_of::<FilterInitCfg>() == 40);

type FilterInit =
    unsafe extern "C" fn(c_int, *mut FilterInitCfg, c_int, c_int, *mut *mut c_void) -> c_int;
type FilterUninit = unsafe extern "C" fn(c_int, *mut c_void) -> c_int;

#[repr(C)]
struct FilterImage {
    field0: u32,
    width: u32,
    height: u32,
    pad0: u32,
    y: *mut u8,
    uv: *mut u8,
    pad1: [u8; 0x10],
    stride: u32,
    pad2: u32,
    pad3: u64,
    format: u32,
    pad4: [u8; 0x0c],
    strength: u32,
    filter_no: u32,
    extra: [u8; 0x80],
}

const _: () = assert!(std::mem::size_of::<FilterImage>() == 0xd8);

type FilterProcess = unsafe extern "C" fn(
    c_int,
    *mut c_void,
    *mut FilterImage,
    *mut FilterImage,
) -> c_int;

unsafe extern "C" fn filter_gomp_stub(
    function: *const c_void,
    data: *mut c_void,
    _num_threads: u32,
    _flags: u32,
) {
    let function: extern "C" fn(*mut c_void) = std::mem::transmute(function);
    function(data);
}

extern "C" {
    fn mprotect(addr: *mut c_void, len: usize, prot: i32) -> i32;
}

fn patch_gomp_parallel(handle: *mut c_void) -> Result<(), String> {
    let target = load_symbol(handle, "GOMP_parallel")? as usize;
    let stub = filter_gomp_stub as *const () as usize;
    let delta = (stub as isize - target as isize) / 4;
    if delta < -(1 << 25) || delta >= (1 << 25) {
        return Err(format!("GOMP_parallel too far for branch: {target:#x} -> {stub:#x}"));
    }
    let page_size = 4096usize;
    let page = target & !(page_size - 1);
    unsafe {
        if mprotect(page as *mut c_void, page_size, 1 | 2 | 4) != 0 {
            return Err("mprotect GOMP_parallel failed".into());
        }
        let instruction = 0x1400_0000u32 | ((delta as u32) & 0x03ff_ffff);
        std::ptr::write_volatile(target as *mut u32, instruction);
        #[cfg(target_arch = "aarch64")]
        core::arch::asm!("dsb ish", "isb", options(nostack, preserves_flags));
        let _ = mprotect(page as *mut c_void, page_size, 1 | 4);
    }
    Ok(())
}

type SceneProcess = unsafe extern "C" fn(
    *mut c_void,
    *const YuvFrameMetadata,
    c_int,
    c_int,
    c_int,
    *mut c_int,
    c_int,
    f32,
    c_int,
) -> c_int;

struct Args {
    mode: String,
    map: std::collections::HashMap<String, String>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = std::env::args();
    let _ = args.next();
    let mode = args.next().ok_or("usage: duxcamera-bst bokeh|scene ...")?;
    let mut map = std::collections::HashMap::new();
    while let Some(key) = args.next() {
        if !key.starts_with("--") {
            return Err(format!("unexpected argument {key}"));
        }
        let key = key.trim_start_matches("--").to_string();
        let value = args.next().ok_or_else(|| format!("missing value for --{key}"))?;
        map.insert(key, value);
    }
    Ok(Args { mode, map })
}

fn required<'a>(args: &'a Args, key: &str) -> Result<&'a str, String> {
    args.map
        .get(key)
        .map(String::as_str)
        .ok_or_else(|| format!("missing --{key}"))
}

fn optional_i32(args: &Args, key: &str, default: i32) -> i32 {
    args.map
        .get(key)
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn cstring(path: &Path) -> Result<CString, String> {
    CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| format!("path contains NUL: {}", path.display()))
}

fn load_symbol(handle: *mut c_void, name: &str) -> Result<*mut c_void, String> {
    let c_name = CString::new(name).map_err(|_| "invalid symbol name")?;
    let symbol = unsafe { dlsym(handle, c_name.as_ptr()) };
    if symbol.is_null() {
        let error = unsafe {
            let ptr = dlerror();
            if ptr.is_null() {
                "symbol not found".to_string()
            } else {
                std::ffi::CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        };
        return Err(format!("dlsym {name}: {error}"));
    }
    Ok(symbol)
}

fn open_library(path: &Path) -> Result<*mut c_void, String> {
    let c_path = cstring(path)?;
    let handle = unsafe { dlopen(c_path.as_ptr(), RTLD_NOW | RTLD_GLOBAL) };
    if handle.is_null() {
        let error = unsafe {
            let ptr = dlerror();
            if ptr.is_null() {
                "dlopen failed".to_string()
            } else {
                std::ffi::CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        };
        return Err(format!("dlopen {}: {error}", path.display()));
    }
    Ok(handle)
}

fn read_input(path: &str, width: usize, height: usize) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    std::fs::File::open(path)
        .map_err(|e| format!("open {path}: {e}"))?
        .read_to_end(&mut data)
        .map_err(|e| format!("read {path}: {e}"))?;
    let need = width * height * 3 / 2;
    if data.len() < need {
        return Err(format!(
            "{path}: {} bytes, need at least {need} (NV12 {width}x{height})",
            data.len()
        ));
    }
    data.truncate(need);
    Ok(data)
}

fn write_output(path: Option<&String>, data: &[u8]) -> Result<(), String> {
    if let Some(path) = path {
        std::fs::write(path, data).map_err(|e| format!("write {path}: {e}"))?;
    }
    Ok(())
}

fn flush_and_exit(code: i32) -> ! {
    let _ = io::stdout().flush();
    let _ = io::stderr().flush();
    unsafe { _exit(code) }
}

fn run_bokeh(args: &Args) -> Result<(), String> {
    let lib_dir = PathBuf::from(required(args, "lib-dir")?);
    let assets_dir = PathBuf::from(required(args, "assets-dir")?);
    let width: usize = required(args, "width")?.parse().map_err(|_| "bad width")?;
    let height: usize = required(args, "height")?.parse().map_err(|_| "bad height")?;
    let input_path = required(args, "input")?;
    let output_path = args.map.get("output");
    let frame_type = optional_i32(args, "frame-type", 0);
    let camera_id = optional_i32(args, "camera-id", 0);
    let blur_level = optional_i32(args, "blur-level", 50);
    let rotation = optional_i32(args, "rotation", 0);
    let is_tex = optional_i32(args, "is-tex", 0) != 0;
    let face_rect_spec = args.map.get("face-rect");
    let face_cascade = args.map.get("face-cascade").map(PathBuf::from);

    let core_path = lib_dir.join("libBSTSingleAIBokeh.so");
    let core_handle = open_library(&core_path)?;
    if let Some(spec) = args.map.get("init-entries") {
        run_init_entries(&core_path, core_handle, spec)?;
    }
    let lib = lib_dir.join("libbst_singlebokeh.so");
    let handle = open_library(&lib)?;
    let ctor: BokehCtor = unsafe {
        std::mem::transmute(load_symbol(
            handle,
            "_ZN4lcaf14BstSingleBokehC1Ev",
        )?)
    };
    let init: BokehInit = unsafe {
        std::mem::transmute(load_symbol(
            handle,
            "_ZN4lcaf14BstSingleBokeh4initEiPKcS2_hi",
        )?)
    };
    let set_param: BokehSetParam = unsafe {
        std::mem::transmute(load_symbol(
            handle,
            "_ZN4lcaf14BstSingleBokeh8setParamEiiiPii",
        )?)
    };
    let process: BokehProcess = unsafe {
        std::mem::transmute(load_symbol(
            handle,
            "_ZN4lcaf14BstSingleBokeh9doProcessENS_16YUVFrameMetadataEhiiiiii",
        )?)
    };
    // BstSingleBokeh is two pointers (capture core + preview core).
    let mut object = [0u64; 2];
    let self_ptr = object.as_mut_ptr().cast::<c_void>();
    unsafe { ctor(self_ptr) };

    let model_name = if frame_type == 1 {
        "bstsinglebokeh/BSTAI_still"
    } else {
        "bstsinglebokeh/BSTAI_preview"
    };
    let model = assets_dir.join(model_name);
    let config = assets_dir.join("bstsinglebokeh/bst_aibokeh.cfg");
    let model_c = cstring(&model)?;
    let config_c = cstring(&config)?;
    // Stock Java passes cfg first, model second to BstSingleBokeh::init.
    let init_ret = unsafe {
        init(
            self_ptr,
            frame_type,
            config_c.as_ptr(),
            model_c.as_ptr(),
            is_tex as u16,
            camera_id,
        )
    };

    let mut frame = read_input(input_path, width, height)?;
    let y_ptr = frame.as_mut_ptr();
    let u_ptr = unsafe { y_ptr.add(width * height) };
    let metadata = YuvFrameMetadata {
        y: y_ptr,
        u: u_ptr,
        pad0: 0,
        width: width as u32,
        height: height as u32,
        stride: width as u32,
        tail: [0; 24],
    };
    let mut face_rects: Vec<c_int> = Vec::new();
    if let Some(spec) = face_rect_spec {
        for part in spec.split(';') {
            let vals: Vec<i32> = part
                .split(',')
                .filter_map(|v| v.trim().parse().ok())
                .collect();
            if vals.len() == 4 {
                face_rects.extend_from_slice(&vals);
            }
        }
    } else if let Some(cascade_path) = face_cascade {
        match face_haar::Cascade::load(&cascade_path) {
            Ok(cascade) => {
                let faces = face_haar::detect_y(&cascade, &frame[..width * height], width, height);
                for face in faces.iter().take(8) {
                    face_rects.extend_from_slice(&[face.x, face.y, face.w, face.h]);
                }
                eprintln!(
                    "bokeh: detected {} face(s): {:?}",
                    faces.len(),
                    faces.iter().map(|f| (f.x, f.y, f.w, f.h)).collect::<Vec<_>>()
                );
            }
            Err(error) => eprintln!("bokeh: face cascade unavailable: {error}"),
        }
    }
    let face_num = (face_rects.len() / 4) as c_int;
    let face_ptr = if face_rects.is_empty() {
        std::ptr::null()
    } else {
        face_rects.as_ptr()
    };
    let mut setparam_ret = -1;
    let process_ret = if init_ret == 0 {
        setparam_ret = unsafe {
            set_param(
                self_ptr,
                blur_level,
                rotation,
                frame_type,
                face_ptr,
                face_num,
            )
        };
        unsafe {
            process(
                self_ptr,
                &metadata,
                0,
                camera_id,
                0,
                frame_type,
                face_num,
                blur_level,
                camera_id,
            )
        }
    } else {
        -1
    };
    write_output(output_path, &frame)?;
    println!(
        "{{\"ok\":{},\"mode\":\"bokeh\",\"init\":{},\"setparam\":{},\"ret\":{},\"faces\":{},\"width\":{},\"height\":{},\"bytes\":{}}}",
        init_ret == 0 && process_ret == 0,
        init_ret,
        setparam_ret,
        process_ret,
        face_num,
        width,
        height,
        frame.len()
    );
    Ok(())
}

fn read_exact_or_eof<R: Read>(reader: &mut R, buf: &mut [u8]) -> io::Result<bool> {
    let mut read = 0usize;
    while read < buf.len() {
        match reader.read(&mut buf[read..])? {
            0 if read == 0 => return Ok(false),
            0 => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated helper request",
                ))
            }
            n => read += n,
        }
    }
    Ok(true)
}

fn u32_le_at(buf: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap())
}

fn run_serve_filter(args: &Args, mut stdout: File) -> Result<(), String> {
    let lib_dir = PathBuf::from(required(args, "lib-dir")?);
    let assets_dir = PathBuf::from(required(args, "assets-dir")?);
    let run_mode = optional_i32(args, "frame-type", 0);
    let mode = optional_i32(args, "camera-id", 0);
    let sensor = optional_i32(args, "sensor-id", 0);
    let arg = optional_i32(args, "arg", 0);
    let lib = lib_dir.join("libBSTFilter.so");
    let handle = open_library(&lib)?;
    let init: FilterInit = unsafe { std::mem::transmute(load_symbol(handle, "bstFilterInit")?) };
    let uninit: FilterUninit =
        unsafe { std::mem::transmute(load_symbol(handle, "bstFilterUnInit")?) };
    let process: FilterProcess =
        unsafe { std::mem::transmute(load_symbol(handle, "bstProcessFilter")?) };
    let config = assets_dir.join("bst/filter/bst_filter_config.cfg");
    let config_c = cstring(&config)?;
    let mut rest = [0u8; 32];
    rest[10..12].copy_from_slice(&(arg as u16).to_le_bytes());
    let mut cfg = FilterInitCfg {
        path: config_c.as_ptr(),
        rest,
    };
    let mut instance: *mut c_void = std::ptr::null_mut();
    let init_ret = unsafe { init(run_mode, &mut cfg, mode, sensor, &mut instance) };
    if init_ret != 0 || instance.is_null() {
        return Err(format!("bstFilterInit failed: {init_ret}"));
    }
    if std::env::var_os("DUXCAMERA_BST_NO_OMP").is_some() {
        let _ = patch_gomp_parallel(handle);
    }
    stdout
        .write_all(b"{\"ready\":true,\"mode\":\"filter\",\"handle\":true}\n")
        .and_then(|_| stdout.flush())
        .map_err(|e| format!("write ready: {e}"))?;
    let mut stdin = io::stdin().lock();
    let result = (|| -> Result<(), String> {
        loop {
            let mut header = [0u8; 16];
            if !read_exact_or_eof(&mut stdin, &mut header)
                .map_err(|e| format!("read header: {e}"))?
            {
                break;
            }
            let width = u32_le_at(&header, 0) as usize;
            let height = u32_le_at(&header, 4) as usize;
            let filter_no = u32_le_at(&header, 8);
            let strength = u32_le_at(&header, 12);
            if width == 0 || height == 0 || width > 8192 || height > 4096 {
                return Err(format!("bad frame size {width}x{height}"));
            }
            let frame_len = width * height * 3 / 2;
            let mut input = vec![0u8; frame_len];
            read_exact_or_eof(&mut stdin, &mut input)
                .map_err(|e| format!("read frame: {e}"))?;
            let mut output = vec![0u8; frame_len];
            let y_size = width * height;
            let mut input_image = FilterImage {
                field0: 1,
                width: width as u32,
                height: height as u32,
                pad0: 0,
                y: input.as_mut_ptr(),
                uv: unsafe { input.as_mut_ptr().add(y_size) },
                pad1: [0; 0x10],
                stride: width as u32,
                pad2: width as u32,
                pad3: 0,
                format: 0,
                pad4: [0; 0x0c],
                strength,
                filter_no,
                extra: [0; 0x80],
            };
            let mut output_image = FilterImage {
                field0: 0,
                width: width as u32,
                height: height as u32,
                pad0: 0,
                y: output.as_mut_ptr(),
                uv: unsafe { output.as_mut_ptr().add(y_size) },
                pad1: [0; 0x10],
                stride: width as u32,
                pad2: width as u32,
                pad3: 0,
                format: 0,
                pad4: [0; 0x0c],
                strength,
                filter_no,
                extra: [0; 0x80],
            };
            let ret = unsafe {
                process(
                    run_mode,
                    instance,
                    &mut input_image as *mut FilterImage,
                    &mut output_image as *mut FilterImage,
                )
            };
            let len = if ret == 0 { frame_len as u32 } else { 0 };
            let mut response = [0u8; 8];
            response[0..4].copy_from_slice(&ret.to_le_bytes());
            response[4..8].copy_from_slice(&len.to_le_bytes());
            stdout
                .write_all(&response)
                .and_then(|_| {
                    if ret == 0 {
                        stdout.write_all(&output)
                    } else {
                        Ok(())
                    }
                })
                .and_then(|_| stdout.flush())
                .map_err(|e| format!("write response: {e}"))?;
        }
        Ok(())
    })();
    unsafe { uninit(run_mode, instance) };
    result
}

fn run_serve_bokeh(args: &Args, mut stdout: File) -> Result<(), String> {
    let lib_dir = PathBuf::from(required(args, "lib-dir")?);
    let assets_dir = PathBuf::from(required(args, "assets-dir")?);
    let frame_type = optional_i32(args, "frame-type", 1);
    let camera_id = optional_i32(args, "camera-id", 0);
    let is_tex = optional_i32(args, "is-tex", 0) != 0;
    let cascade_path = args
        .map
        .get("face-cascade")
        .map(PathBuf::from)
        .unwrap_or_else(|| assets_dir.join("face.xml"));
    let cascade = face_haar::Cascade::load(&cascade_path)?;
    let core_path = lib_dir.join("libBSTSingleAIBokeh.so");
    let core_handle = open_library(&core_path)?;
    if let Some(spec) = args.map.get("init-entries") {
        run_init_entries(&core_path, core_handle, spec)?;
    }
    let lib = lib_dir.join("libbst_singlebokeh.so");
    let handle = open_library(&lib)?;
    let ctor: BokehCtor =
        unsafe { std::mem::transmute(load_symbol(handle, "_ZN4lcaf14BstSingleBokehC1Ev")?) };
    let init: BokehInit = unsafe {
        std::mem::transmute(load_symbol(
            handle,
            "_ZN4lcaf14BstSingleBokeh4initEiPKcS2_hi",
        )?)
    };
    let set_param: BokehSetParam = unsafe {
        std::mem::transmute(load_symbol(
            handle,
            "_ZN4lcaf14BstSingleBokeh8setParamEiiiPii",
        )?)
    };
    let process: BokehProcess = unsafe {
        std::mem::transmute(load_symbol(
            handle,
            "_ZN4lcaf14BstSingleBokeh9doProcessENS_16YUVFrameMetadataEhiiiiii",
        )?)
    };
    let mut object = [0u64; 2];
    let self_ptr = object.as_mut_ptr().cast::<c_void>();
    unsafe { ctor(self_ptr) };
    let model_name = if frame_type == 1 {
        "bstsinglebokeh/BSTAI_still"
    } else {
        "bstsinglebokeh/BSTAI_preview"
    };
    let model = assets_dir.join(model_name);
    let config = assets_dir.join("bstsinglebokeh/bst_aibokeh.cfg");
    let model_c = cstring(&model)?;
    let config_c = cstring(&config)?;
    let init_ret = unsafe {
        init(
            self_ptr,
            frame_type,
            config_c.as_ptr(),
            model_c.as_ptr(),
            is_tex as u16,
            camera_id,
        )
    };
    if init_ret != 0 {
        return Err(format!("BstSingleBokeh::init failed: {init_ret}"));
    }
    let ready = format!(
        "{{\"ready\":true,\"mode\":\"bokeh\",\"frame_type\":{frame_type}}}\n"
    );
    stdout
        .write_all(ready.as_bytes())
        .and_then(|_| stdout.flush())
        .map_err(|e| format!("write ready: {e}"))?;
    let mut stdin = io::stdin().lock();
    let mut cached_faces: Vec<face_haar::FaceBox> = Vec::new();
    let mut frame_no: u64 = 0;
    let result = (|| -> Result<(), String> {
        loop {
            let mut header = [0u8; 16];
            if !read_exact_or_eof(&mut stdin, &mut header)
                .map_err(|e| format!("read header: {e}"))?
            {
                break;
            }
            let width = u32_le_at(&header, 0) as usize;
            let height = u32_le_at(&header, 4) as usize;
            let blur = u32_le_at(&header, 8) as i32;
            let rotation = u32_le_at(&header, 12) as i32;
            if width == 0 || height == 0 || width > 8192 || height > 4096 {
                return Err(format!("bad frame size {width}x{height}"));
            }
            let frame_len = width * height * 3 / 2;
            let mut frame = vec![0u8; frame_len];
            read_exact_or_eof(&mut stdin, &mut frame)
                .map_err(|e| format!("read frame: {e}"))?;
            // Haar face search dominates live bokeh cost in face-less
            // scenes. Reuse the detected boxes for three frames; the
            // expensive core pass still runs on every current frame when a
            // face is present.
            if frame_no % 3 == 0 {
                cached_faces =
                    face_haar::detect_y(&cascade, &frame[..width * height], width, height);
            }
            frame_no += 1;
            let mut face_rects: Vec<c_int> = Vec::new();
            for face in cached_faces.iter().take(8) {
                face_rects.extend_from_slice(&[face.x, face.y, face.w, face.h]);
            }
            let face_num = (face_rects.len() / 4) as c_int;
            let (ret, out_len) = if face_num == 0 {
                (-100, 0u32)
            } else {
                let y_ptr = frame.as_mut_ptr();
                let u_ptr = unsafe { y_ptr.add(width * height) };
                let metadata = YuvFrameMetadata {
                    y: y_ptr,
                    u: u_ptr,
                    pad0: 0,
                    width: width as u32,
                    height: height as u32,
                    stride: width as u32,
                    tail: [0; 24],
                };
                let _ = unsafe {
                    set_param(
                        self_ptr,
                        blur,
                        rotation,
                        frame_type,
                        face_rects.as_ptr(),
                        face_num,
                    )
                };
                let ret = unsafe {
                    process(
                        self_ptr,
                        &metadata,
                        0,
                        0,
                        0,
                        frame_type,
                        face_num,
                        blur,
                        camera_id,
                    )
                };
                (ret, if ret == 0 { frame_len as u32 } else { 0 })
            };
            let mut response = [0u8; 12];
            response[0..4].copy_from_slice(&ret.to_le_bytes());
            response[4..8].copy_from_slice(&face_num.to_le_bytes());
            response[8..12].copy_from_slice(&out_len.to_le_bytes());
            stdout
                .write_all(&response)
                .and_then(|_| {
                    if out_len > 0 {
                        stdout.write_all(&frame)
                    } else {
                        Ok(())
                    }
                })
                .and_then(|_| stdout.flush())
                .map_err(|e| format!("write response: {e}"))?;
        }
        Ok(())
    })();
    result
}

fn run_filter(args: &Args) -> Result<(), String> {
    let lib_dir = PathBuf::from(required(args, "lib-dir")?);
    let assets_dir = PathBuf::from(required(args, "assets-dir")?);
    let run_mode = optional_i32(args, "frame-type", 0);
    let mode = optional_i32(args, "camera-id", 0);
    let sensor = optional_i32(args, "sensor-id", 0);
    let arg = optional_i32(args, "arg", 0);
    let lib = lib_dir.join("libBSTFilter.so");
    let handle = open_library(&lib)?;
    let init: FilterInit = unsafe {
        std::mem::transmute(load_symbol(handle, "bstFilterInit")?)
    };
    let uninit: FilterUninit = unsafe {
        std::mem::transmute(load_symbol(handle, "bstFilterUnInit")?)
    };
    let config = assets_dir.join("bst/filter/bst_filter_config.cfg");
    let config_c = cstring(&config)?;
    let mut rest = [0u8; 32];
    // Stock JNI config layout: path @0, zero @8, u16 @0x10, u16 arg @0x12,
    // then zeroed 0x14..0x28.
    rest[10..12].copy_from_slice(&(arg as u16).to_le_bytes());
    let mut cfg = FilterInitCfg {
        path: config_c.as_ptr(),
        rest,
    };
    let mut instance: *mut c_void = std::ptr::null_mut();
    let init_ret = unsafe { init(run_mode, &mut cfg, mode, sensor, &mut instance) };
    let mut process_ret = -1;
    let mut bytes = 0usize;
    if init_ret == 0 && !instance.is_null() {
        if args.map.contains_key("input") {
            let width: usize = required(args, "width")?.parse().map_err(|_| "bad width")?;
            let height: usize = required(args, "height")?.parse().map_err(|_| "bad height")?;
            let input_path = required(args, "input")?;
            let output_path = args.map.get("output");
            let filter_no = optional_i32(args, "filter-no", 1).max(0) as u32;
            let strength = optional_i32(args, "strength", 50).max(0) as u32;
            let mut input = read_input(input_path, width, height)?;
            let mut output = vec![0u8; input.len()];
            let y_size = width * height;
            let mut input_image = FilterImage {
                field0: 1,
                width: width as u32,
                height: height as u32,
                pad0: 0,
                y: input.as_mut_ptr(),
                uv: unsafe { input.as_mut_ptr().add(y_size) },
                pad1: [0; 0x10],
                stride: width as u32,
                pad2: width as u32,
                pad3: 0,
                format: 0,
                pad4: [0; 0x0c],
                strength,
                filter_no,
                extra: [0; 0x80],
            };
            let mut output_image = FilterImage {
                field0: 0,
                width: width as u32,
                height: height as u32,
                pad0: 0,
                y: output.as_mut_ptr(),
                uv: unsafe { output.as_mut_ptr().add(y_size) },
                pad1: [0; 0x10],
                stride: width as u32,
                pad2: width as u32,
                pad3: 0,
                format: 0,
                pad4: [0; 0x0c],
                strength,
                filter_no,
                extra: [0; 0x80],
            };
            if std::env::var_os("DUXCAMERA_BST_NO_OMP").is_some() {
                if let Err(error) = patch_gomp_parallel(handle) {
                    eprintln!("duxcamera-bst: single-thread fallback unavailable: {error}");
                }
            }
            let process: FilterProcess = unsafe {
                std::mem::transmute(load_symbol(handle, "bstProcessFilter")?)
            };
            process_ret = unsafe {
                process(
                    run_mode,
                    instance,
                    &mut input_image as *mut FilterImage,
                    &mut output_image as *mut FilterImage,
                )
            };
            if process_ret == 0 {
                write_output(output_path, &output)?;
                bytes = output.len();
            }
        }
        unsafe { uninit(run_mode, instance) };
    }
    println!(
        "{{\"ok\":{},\"mode\":\"filter\",\"init\":{},\"ret\":{},\"handle\":{},\"bytes\":{}}}",
        init_ret == 0 && process_ret == 0,
        init_ret,
        process_ret,
        !instance.is_null(),
        bytes
    );
    Ok(())
}

fn run_faces(args: &Args) -> Result<(), String> {
    let width: usize = required(args, "width")?.parse().map_err(|_| "bad width")?;
    let height: usize = required(args, "height")?.parse().map_err(|_| "bad height")?;
    let input_path = required(args, "input")?;
    let cascade_path = args
        .map
        .get("face-cascade")
        .map(PathBuf::from)
        .ok_or("missing face-cascade")?;
    let cascade = face_haar::Cascade::load(&cascade_path)?;
    let frame = read_input(input_path, width, height)?;
    let faces = face_haar::detect_y(&cascade, &frame[..width * height], width, height);
    let list: Vec<String> = faces
        .iter()
        .take(8)
        .map(|f| format!("[{},{},{},{}]", f.x, f.y, f.w, f.h))
        .collect();
    println!(
        "{{\"ok\":true,\"mode\":\"faces\",\"width\":{},\"height\":{},\"faces\":[{}]}}",
        width,
        height,
        list.join(",")
    );
    Ok(())
}

fn run_serve_faces(args: &Args, mut stdout: File) -> Result<(), String> {
    let cascade_path = args
        .map
        .get("face-cascade")
        .map(PathBuf::from)
        .ok_or("missing face-cascade")?;
    let cascade = face_haar::Cascade::load(&cascade_path)?;
    let mut stdin = io::stdin();
    loop {
        let mut header = [0u8; 8];
        match stdin.read_exact(&mut header) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(format!("serve-faces header: {error}")),
        }
        let width = u32::from_le_bytes(header[0..4].try_into().unwrap()) as usize;
        let height = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        if width < 2 || height < 2 || width > 4096 || height > 4096 || width % 2 != 0 || height % 2 != 0 {
            return Err(format!("serve-faces invalid frame {width}x{height}"));
        }
        let need = width * height * 3 / 2;
        let mut frame = vec![0u8; need];
        stdin
            .read_exact(&mut frame)
            .map_err(|e| format!("serve-faces frame read: {e}"))?;
        let faces = face_haar::detect_y(&cascade, &frame[..width * height], width, height);
        let count = faces.len().min(8) as u32;
        let mut response = Vec::with_capacity(4 + count as usize * 16);
        response.extend_from_slice(&count.to_le_bytes());
        for face in faces.iter().take(8) {
            response.extend_from_slice(&face.x.to_le_bytes());
            response.extend_from_slice(&face.y.to_le_bytes());
            response.extend_from_slice(&face.w.to_le_bytes());
            response.extend_from_slice(&face.h.to_le_bytes());
        }
        stdout
            .write_all(&response)
            .and_then(|_| stdout.flush())
            .map_err(|e| format!("serve-faces write: {e}"))?;
    }
}

fn run_scene(args: &Args) -> Result<(), String> {
    let lib_dir = PathBuf::from(required(args, "lib-dir")?);
    let assets_dir = PathBuf::from(required(args, "assets-dir")?);
    let width: usize = required(args, "width")?.parse().map_err(|_| "bad width")?;
    let height: usize = required(args, "height")?.parse().map_err(|_| "bad height")?;
    let input_path = required(args, "input")?;
    let output_path = args.map.get("output");
    let frame_type = optional_i32(args, "frame-type", 0);
    let config = args
        .map
        .get("config")
        .map(PathBuf::from)
        .unwrap_or_else(|| assets_dir.join("bstai/control_param_DSLR_test_encode.txt"));
    if std::env::var_os("DUXCAMERA_BST_DEBUG_MAPS").is_some() {
        if let Ok(maps) = std::fs::read_to_string("/proc/self/maps") {
            eprintln!("=== maps-before-scene ===\n{maps}=== end maps ===");
        }
    }
    let bstdslr_path = lib_dir.join("libBSTDSLR.so");
    let bstdslr_handle = open_library(&bstdslr_path)?;
    if let Some(spec) = args.map.get("init-entries") {
        run_init_entries(&bstdslr_path, bstdslr_handle, spec)?;
    }
    let lib = lib_dir.join("libbst_ai_scene_jni.so");
    let handle = open_library(&lib)?;
    let ctor: SceneCtor = unsafe {
        std::mem::transmute(load_symbol(
            handle,
            "_ZN4lcaf14BstAISceneCoreC1Ev",
        )?)
    };
    let init: SceneInit = unsafe {
        std::mem::transmute(load_symbol(
            handle,
            "_ZN4lcaf14BstAISceneCore4initEiPKc",
        )?)
    };
    let process: SceneProcess = unsafe {
        std::mem::transmute(load_symbol(
            handle,
            "_ZN4lcaf14BstAISceneCore7processENS_16YUVFrameMetadataEiiiPifi",
        )?)
    };
    // BstAISceneCore is 0x3b8 bytes in the stock binary.
    let mut object = vec![0u64; 0x3b8 / 8];
    let self_ptr = object.as_mut_ptr().cast::<c_void>();
    unsafe { ctor(self_ptr) };
    let config_c = cstring(&config)?;
    // Stage all bstai/bstdc assets in the helper's working directory too;
    // the stock config parser resolves relative model paths from cwd.
    let _ = std::env::set_current_dir(&assets_dir);
    if std::env::var_os("DUXCAMERA_BST_DEBUG_MAPS").is_some() {
        if let Ok(maps) = std::fs::read_to_string("/proc/self/maps") {
            eprintln!("=== maps-before-init ===\n{maps}=== end maps ===");
        }
    }
    let init_ret = unsafe { init(self_ptr, frame_type, config_c.as_ptr()) };
    let mut frame = read_input(input_path, width, height)?;
    let y_ptr = frame.as_mut_ptr();
    let u_ptr = unsafe { y_ptr.add(width * height) };
    let metadata = YuvFrameMetadata {
        y: y_ptr,
        u: u_ptr,
        pad0: 0,
        width: width as u32,
        height: height as u32,
        stride: width as u32,
        tail: [0; 24],
    };
    if std::env::var_os("DUXCAMERA_BST_DEBUG_MAPS").is_some() {
        if let Ok(maps) = std::fs::read_to_string("/proc/self/maps") {
            eprintln!("=== maps ===\n{maps}=== end maps ===");
        }
    }
    let mut scene: c_int = -1;
    let process_ret = if init_ret == 0 {
        unsafe { process(self_ptr, &metadata, 0, 0, 0, &mut scene, 0, 1.0, 0) }
    } else {
        -1
    };
    write_output(output_path, &frame)?;
    println!(
        "{{\"ok\":{},\"mode\":\"scene\",\"init\":{},\"ret\":{},\"scene\":{},\"width\":{},\"height\":{}}}",
        init_ret == 0 && process_ret == 0,
        init_ret,
        process_ret,
        scene,
        width,
        height
    );
    Ok(())
}

fn main() {
    let args = match parse_args() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("duxcamera-bst: {error}");
            flush_and_exit(2);
        }
    };
    // Reserve a private protocol fd before loading stock libraries: their
    // C/C++ logging or printf must never corrupt the binary frame protocol.
    let mut serve_proto: Option<File> = None;
    if args.mode.starts_with("serve-") {
        let fd = unsafe { libc::dup(1) };
        if fd < 0 {
            eprintln!("duxcamera-bst: dup stdout: {}", io::Error::last_os_error());
            flush_and_exit(1);
        }
        unsafe {
            libc::dup2(2, 1);
        }
        serve_proto = Some(unsafe { File::from_raw_fd(fd) });
    }
    let result = match args.mode.as_str() {
        "bokeh" => run_bokeh(&args),
        "faces" => run_faces(&args),
        "scene" => run_scene(&args),
        "filter" => run_filter(&args),
        "serve-filter" => run_serve_filter(&args, serve_proto.take().expect("serve protocol fd")),
        "serve-bokeh" => run_serve_bokeh(&args, serve_proto.take().expect("serve protocol fd")),
        "serve-faces" => run_serve_faces(&args, serve_proto.take().expect("serve protocol fd")),
        other => Err(format!("unknown mode {other}")),
    };
    if let Err(error) = result {
        if args.mode.starts_with("serve-") {
            eprintln!("duxcamera-bst: {error}");
            flush_and_exit(1);
        }
        println!("{{\"ok\":false,\"error\":{}}}", json_escape(&error));
        flush_and_exit(1);
    }
    flush_and_exit(0);
}

fn json_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
