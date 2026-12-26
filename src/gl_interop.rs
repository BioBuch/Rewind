use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use eframe::glow::{self, HasContext};
use rewind::player::{Nv12Frame, ZeroCopyFrame};

const GL_TEXTURE_2D: u32 = 0x0DE1;
const WGL_ACCESS_READ_ONLY_NV: u32 = 0x0000;
pub const DXGI_VENDOR_AMD: u32 = 0x1002;

type FnWglDxOpenDeviceNv = unsafe extern "system" fn(*mut c_void) -> isize;
type FnWglDxCloseDeviceNv = unsafe extern "system" fn(isize) -> i32;
type FnWglDxRegisterObjectNv =
    unsafe extern "system" fn(isize, *mut c_void, u32, u32, u32) -> isize;
type FnWglDxUnregisterObjectNv = unsafe extern "system" fn(isize, isize) -> i32;
type FnWglDxLockObjectsNv = unsafe extern "system" fn(isize, i32, *mut isize) -> i32;
type FnWglDxUnlockObjectsNv = unsafe extern "system" fn(isize, i32, *mut isize) -> i32;

#[link(name = "opengl32")]
extern "system" {
    fn wglGetProcAddress(name: *const i8) -> *const c_void;
}

fn is_valid_wgl_proc(p: *const c_void) -> bool {
    !p.is_null() && (p as usize) > 3 && (p as isize) != -1
}

pub fn is_vendor_allowlisted(
    gl_vendor: &str,
    gl_renderer: &str,
    dxgi_vendor_id: Option<u32>,
) -> bool {
    let v = gl_vendor.to_ascii_lowercase();
    let r = gl_renderer.to_ascii_lowercase();
    let combined = format!("{v} {r}");
    if combined.contains("nvidia")
        || combined.contains("intel")
        || combined.contains("microsoft")
        || combined.contains("llvmpipe")
        || combined.contains("swiftshader")
        || combined.contains("gdi generic")
        || combined.contains("mesa")
    {
        return false;
    }
    let gl_is_amd = combined.contains("amd")
        || combined.contains("radeon")
        || v.contains("ati technologies")
        || v == "ati";
    if !gl_is_amd {
        return false;
    }
    match dxgi_vendor_id {
        Some(vid) => vid == DXGI_VENDOR_AMD,
        None => true,
    }
}

struct WglDxFns {
    open_device: FnWglDxOpenDeviceNv,
    close_device: FnWglDxCloseDeviceNv,
    register_object: FnWglDxRegisterObjectNv,
    unregister_object: FnWglDxUnregisterObjectNv,
    lock_objects: FnWglDxLockObjectsNv,
    unlock_objects: FnWglDxUnlockObjectsNv,
}

unsafe fn load_wgl_dx_fns() -> Option<WglDxFns> {
    let get = |name: &[u8]| -> Option<*const c_void> {
        let p = wglGetProcAddress(name.as_ptr() as *const i8);
        if is_valid_wgl_proc(p) {
            Some(p)
        } else {
            None
        }
    };
    Some(WglDxFns {
        open_device: std::mem::transmute::<*const c_void, FnWglDxOpenDeviceNv>(
            get(b"wglDXOpenDeviceNV\0")?,
        ),
        close_device: std::mem::transmute::<*const c_void, FnWglDxCloseDeviceNv>(
            get(b"wglDXCloseDeviceNV\0")?,
        ),
        register_object: std::mem::transmute::<*const c_void, FnWglDxRegisterObjectNv>(
            get(b"wglDXRegisterObjectNV\0")?,
        ),
        unregister_object: std::mem::transmute::<*const c_void, FnWglDxUnregisterObjectNv>(
            get(b"wglDXUnregisterObjectNV\0")?,
        ),
        lock_objects: std::mem::transmute::<*const c_void, FnWglDxLockObjectsNv>(
            get(b"wglDXLockObjectsNV\0")?,
        ),
        unlock_objects: std::mem::transmute::<*const c_void, FnWglDxUnlockObjectsNv>(
            get(b"wglDXUnlockObjectsNV\0")?,
        ),
    })
}

struct RegisteredTex {
    tex_raw: usize,
    gl_tex: glow::Texture,
    h_obj: isize,
}

struct InteropState {
    fns: WglDxFns,
    device_gen: u64,
    ring_gen: u64,
    h_dev: isize,
    entries: Vec<RegisteredTex>,
    _keep_frame: Option<ZeroCopyFrame>,
    program: Option<glow::Program>,
    vao: Option<glow::VertexArray>,
    u_tex: Option<glow::UniformLocation>,
    u_swap_rb: Option<glow::UniformLocation>,
    u_size: Option<glow::UniformLocation>,
    u_radius: Option<glow::UniformLocation>,
    failed: bool,
}

unsafe impl Send for InteropState {}

static INTEROP: OnceLock<Mutex<Option<InteropState>>> = OnceLock::new();
static HAS_ACTIVE_RING: AtomicBool = AtomicBool::new(false);
static INTEROP_DISABLED: AtomicBool = AtomicBool::new(false);

pub fn has_active_ring() -> bool {
    HAS_ACTIVE_RING.load(Ordering::Acquire)
}

pub fn probe_support(gl: &glow::Context) -> bool {
    let (vendor, renderer, version) = unsafe {
        (
            gl.get_parameter_string(glow::VENDOR),
            gl.get_parameter_string(glow::RENDERER),
            gl.get_parameter_string(glow::VERSION),
        )
    };
    let _allowlisted = is_vendor_allowlisted(&vendor, &renderer, None);
    INTEROP_DISABLED.store(true, Ordering::Release);
    rewind::log::info(
        "gl_interop",
        &format!(
            "Zero-copy DX11/GL interop disabled, using NV12 GL shader (vendor={vendor}, renderer={renderer}, version={version})"
        ),
    );
    false
}

fn state_mutex() -> &'static Mutex<Option<InteropState>> {
    INTEROP.get_or_init(|| Mutex::new(None))
}

unsafe fn compile_quad_program(gl: &glow::Context) -> Option<(glow::Program, glow::VertexArray)> {
    let vs_src = r#"#version 150 core
out vec2 v_uv;
void main() {
    vec2 pos = vec2((gl_VertexID == 1) ? 3.0 : -1.0, (gl_VertexID == 2) ? 3.0 : -1.0);
    v_uv = pos * 0.5 + 0.5;
    v_uv.y = 1.0 - v_uv.y;
    gl_Position = vec4(pos, 0.0, 1.0);
}"#;
    let fs_src = r#"#version 150 core
uniform sampler2D u_tex;
uniform int u_swap_rb;
uniform vec2 u_size;
uniform float u_radius;
in vec2 v_uv;
out vec4 o_col;
void main() {
    vec4 c = texture(u_tex, v_uv);
    if (u_swap_rb != 0) {
        c = vec4(c.b, c.g, c.r, 1.0);
    } else {
        c.a = 1.0;
    }
    float r = u_radius;
    if (r > 0.5) {
        vec2 p = (v_uv - 0.5) * u_size;
        vec2 q = abs(p) - (u_size * 0.5 - vec2(r));
        float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
        c.a = 1.0 - smoothstep(-0.75, 0.75, d);
    }
    o_col = c;
}"#;
    let vs = gl.create_shader(glow::VERTEX_SHADER).ok()?;
    gl.shader_source(vs, vs_src);
    gl.compile_shader(vs);
    if !gl.get_shader_compile_status(vs) {
        gl.delete_shader(vs);
        return None;
    }
    let fs = gl.create_shader(glow::FRAGMENT_SHADER).ok()?;
    gl.shader_source(fs, fs_src);
    gl.compile_shader(fs);
    if !gl.get_shader_compile_status(fs) {
        gl.delete_shader(vs);
        gl.delete_shader(fs);
        return None;
    }
    let prog = gl.create_program().ok()?;
    gl.attach_shader(prog, vs);
    gl.attach_shader(prog, fs);
    gl.link_program(prog);
    gl.delete_shader(vs);
    gl.delete_shader(fs);
    if !gl.get_program_link_status(prog) {
        gl.delete_program(prog);
        return None;
    }
    let vao = gl.create_vertex_array().ok()?;
    Some((prog, vao))
}

unsafe fn release_ring_only(gl: &glow::Context, st: &mut InteropState) {
    for e in st.entries.drain(..) {
        if st.h_dev != 0 && e.h_obj != 0 {
            let _ = (st.fns.unregister_object)(st.h_dev, e.h_obj);
        }
        gl.delete_texture(e.gl_tex);
    }
    st.ring_gen = 0;
    st._keep_frame = None;
    HAS_ACTIVE_RING.store(false, Ordering::Release);
}

unsafe fn release_entries(gl: &glow::Context, st: &mut InteropState) {
    release_ring_only(gl, st);
    if st.h_dev != 0 {
        let _ = (st.fns.close_device)(st.h_dev);
        st.h_dev = 0;
    }
    st.device_gen = 0;
}

unsafe fn ensure_ring_ready(
    gl: &glow::Context,
    guard: &mut Option<InteropState>,
    frame: &ZeroCopyFrame,
) -> bool {
    if INTEROP_DISABLED.load(Ordering::Acquire) {
        return false;
    }
    if guard.is_none() {
        let Some(fns) = load_wgl_dx_fns() else {
            INTEROP_DISABLED.store(true, Ordering::Release);
            return false;
        };
        *guard = Some(InteropState {
            fns,
            device_gen: 0,
            ring_gen: 0,
            h_dev: 0,
            entries: Vec::with_capacity(16),
            _keep_frame: None,
            program: None,
            vao: None,
            u_tex: None,
            u_swap_rb: None,
            u_size: None,
            u_radius: None,
            failed: false,
        });
    }
    let Some(st) = guard.as_mut() else {
        return false;
    };
    if st.failed {
        return false;
    }
    if st.program.is_none() {
        if let Some((p, vao)) = compile_quad_program(gl) {
            st.u_tex = gl.get_uniform_location(p, "u_tex");
            st.u_swap_rb = gl.get_uniform_location(p, "u_swap_rb");
            st.u_size = gl.get_uniform_location(p, "u_size");
            st.u_radius = gl.get_uniform_location(p, "u_radius");
            st.program = Some(p);
            st.vao = Some(vao);
        } else {
            st.failed = true;
            return false;
        }
    }
    if st.device_gen != frame.device_gen || st.h_dev == 0 {
        let vendor = gl.get_parameter_string(glow::VENDOR);
        let renderer = gl.get_parameter_string(glow::RENDERER);
        if !is_vendor_allowlisted(&vendor, &renderer, Some(frame.adapter_vendor_id)) {
            rewind::log::info(
                "gl_interop",
                &format!(
                    "Zero-copy DX11/GL interop disabled due to adapter mismatch (gl_vendor={vendor}, dxgi_vendor=0x{:04X})",
                    frame.adapter_vendor_id
                ),
            );
            st.failed = true;
            INTEROP_DISABLED.store(true, Ordering::Release);
            return false;
        }
        let _dx = rewind::player::dx_interop_lock();
        release_entries(gl, st);
        let h_dev = (st.fns.open_device)(frame.device_raw as *mut c_void);
        if h_dev == 0 {
            st.failed = true;
            INTEROP_DISABLED.store(true, Ordering::Release);
            return false;
        }
        st.device_gen = frame.device_gen;
        st.h_dev = h_dev;
    }
    if st.ring_gen != frame.ring_gen {
        let _dx = rewind::player::dx_interop_lock();
        release_ring_only(gl, st);
        st._keep_frame = Some(frame.clone());
        st.ring_gen = frame.ring_gen;
        for &tex_raw in &frame.ring_tex_raws {
            if tex_raw == 0 {
                continue;
            }
            let Ok(gl_tex) = gl.create_texture() else {
                release_ring_only(gl, st);
                st.failed = true;
                INTEROP_DISABLED.store(true, Ordering::Release);
                return false;
            };
            let h_obj = (st.fns.register_object)(
                st.h_dev,
                tex_raw as *mut c_void,
                gl_tex.0.get(),
                GL_TEXTURE_2D,
                WGL_ACCESS_READ_ONLY_NV,
            );
            if h_obj == 0 {
                gl.delete_texture(gl_tex);
                release_ring_only(gl, st);
                st.failed = true;
                INTEROP_DISABLED.store(true, Ordering::Release);
                return false;
            }
            st.entries.push(RegisteredTex {
                tex_raw,
                gl_tex,
                h_obj,
            });
        }
        HAS_ACTIVE_RING.store(!st.entries.is_empty(), Ordering::Release);
    } else {
        st._keep_frame = Some(frame.clone());
    }
    true
}

pub fn release_ring_keep_device(gl: &glow::Context) {
    if let Ok(mut guard) = state_mutex().lock() {
        if let Some(st) = guard.as_mut() {
            let _dx = rewind::player::dx_interop_lock();
            unsafe {
                release_ring_only(gl, st);
            }
        }
    }
}

pub fn paint_dx11_frame(
    gl: &glow::Context,
    info: &egui::PaintCallbackInfo,
    frame: &ZeroCopyFrame,
    nearest: bool,
    radius_px: f32,
) -> bool {
    let Ok(mut guard) = state_mutex().lock() else {
        return false;
    };
    unsafe {
        if !ensure_ring_ready(gl, &mut guard, frame) {
            return false;
        }
        let Some(st) = guard.as_mut() else {
            return false;
        };

        let Some(idx) = st.entries.iter().position(|e| e.tex_raw == frame.tex_raw) else {
            return false;
        };

        frame.mark_displayed();
        let _dx = rewind::player::dx_interop_lock();
        let mut h_obj = st.entries[idx].h_obj;
        let gl_tex = st.entries[idx].gl_tex;
        if (st.fns.lock_objects)(st.h_dev, 1, &mut h_obj) == 0 {
            st.failed = true;
            INTEROP_DISABLED.store(true, Ordering::Release);
            return false;
        }

        let vp = info.viewport_in_pixels();
        gl.viewport(vp.left_px, vp.from_bottom_px, vp.width_px, vp.height_px);
        let prog = st.program.unwrap();
        let vao = st.vao.unwrap();
        let filter = if nearest {
            glow::NEAREST as i32
        } else {
            glow::LINEAR as i32
        };
        if radius_px > 0.5 {
            gl.enable(glow::BLEND);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
        } else {
            gl.disable(glow::BLEND);
        }
        gl.use_program(Some(prog));
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(gl_tex));
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, filter);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, filter);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
        if let Some(loc) = &st.u_tex {
            gl.uniform_1_i32(Some(loc), 0);
        }
        if let Some(loc) = &st.u_swap_rb {
            gl.uniform_1_i32(Some(loc), i32::from(frame.is_bgra));
        }
        if let Some(loc) = &st.u_size {
            gl.uniform_2_f32(Some(loc), vp.width_px.max(1) as f32, vp.height_px.max(1) as f32);
        }
        if let Some(loc) = &st.u_radius {
            gl.uniform_1_f32(Some(loc), radius_px);
        }
        gl.bind_vertex_array(Some(vao));
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
        gl.bind_vertex_array(None);
        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.use_program(None);
        gl.enable(glow::BLEND);
        gl.flush();

        let _ = (st.fns.unlock_objects)(st.h_dev, 1, &mut h_obj);
        true
    }
}

pub fn release_nv12(gl: &glow::Context) {
    if let Ok(mut guard) = nv12_mutex().lock() {
        if let Some(st) = guard.take() {
            unsafe {
                gl.delete_texture(st.y_tex);
                gl.delete_texture(st.uv_tex);
                gl.delete_program(st.program);
                gl.delete_vertex_array(st.vao);
            }
        }
    }
}

pub fn cleanup(gl: &glow::Context) {
    if let Ok(mut guard) = state_mutex().lock() {
        if let Some(st) = guard.as_mut() {
            let _dx = rewind::player::dx_interop_lock();
            unsafe {
                release_entries(gl, st);
                if let Some(p) = st.program.take() {
                    gl.delete_program(p);
                }
                if let Some(v) = st.vao.take() {
                    gl.delete_vertex_array(v);
                }
            }
        }
    }
    if let Ok(mut guard) = nv12_mutex().lock() {
        if let Some(st) = guard.take() {
            unsafe {
                gl.delete_texture(st.y_tex);
                gl.delete_texture(st.uv_tex);
                gl.delete_program(st.program);
                gl.delete_vertex_array(st.vao);
            }
        }
    }
}

struct Nv12GlState {
    program: glow::Program,
    vao: glow::VertexArray,
    y_tex: glow::Texture,
    uv_tex: glow::Texture,
    tex_w: u32,
    tex_h: u32,
    uploaded_seq: u64,
    uploaded_ptr: usize,
    u_y: Option<glow::UniformLocation>,
    u_uv: Option<glow::UniformLocation>,
    u_size: Option<glow::UniformLocation>,
    u_radius: Option<glow::UniformLocation>,
    u_matrix: Option<glow::UniformLocation>,
    u_range: Option<glow::UniformLocation>,
    u_y_bounds: Option<glow::UniformLocation>,
    u_uv_bounds: Option<glow::UniformLocation>,
    u_uv_scale: Option<glow::UniformLocation>,
}

static NV12_GL: OnceLock<Mutex<Option<Nv12GlState>>> = OnceLock::new();

fn nv12_mutex() -> &'static Mutex<Option<Nv12GlState>> {
    NV12_GL.get_or_init(|| Mutex::new(None))
}

pub fn nv12_shader_header(glsl_ver: &str) -> Option<&'static str> {
    let start = glsl_ver.find(|c: char| c.is_ascii_digit())?;
    let es = glsl_ver[..start].to_ascii_lowercase().contains(" es ");
    let ver = glsl_ver[start..]
        .split(|c: char| !c.is_ascii_digit() && c != '.')
        .next()
        .unwrap_or("");
    let mut parts = ver.split('.');
    let maj: u32 = parts.next()?.parse().ok()?;
    let min: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    if es {
        (maj >= 3).then_some("#version 300 es\nprecision highp float;\nprecision highp int;\n")
    } else if maj > 1 || (maj == 1 && min >= 40) {
        Some("#version 140\n")
    } else {
        None
    }
}

unsafe fn compile_nv12_program(gl: &glow::Context) -> Option<(glow::Program, glow::VertexArray)> {
    let glsl_ver = gl.get_parameter_string(glow::SHADING_LANGUAGE_VERSION);
    let header = nv12_shader_header(&glsl_ver)?;
    let vs_src = format!(
        "{header}out vec2 v_uv;
void main() {{
    vec2 pos = vec2((gl_VertexID == 1) ? 3.0 : -1.0, (gl_VertexID == 2) ? 3.0 : -1.0);
    v_uv = pos * 0.5 + 0.5;
    v_uv.y = 1.0 - v_uv.y;
    gl_Position = vec4(pos, 0.0, 1.0);
}}"
    );
    let fs_src = format!(
        "{header}uniform sampler2D u_y;
uniform sampler2D u_uv;
uniform vec2 u_size;
uniform float u_radius;
uniform int u_matrix;
uniform int u_range;
uniform vec4 u_y_bounds;
uniform vec4 u_uv_bounds;
uniform vec2 u_uv_scale;
in vec2 v_uv;
out vec4 o_col;
void main() {{
    vec2 y_uv = clamp(v_uv, u_y_bounds.xy, u_y_bounds.zw);
    vec2 c_uv = clamp(v_uv * u_uv_scale, u_uv_bounds.xy, u_uv_bounds.zw);
    float y = texture(u_y, y_uv).r;
    vec2 uv = texture(u_uv, c_uv).rg - vec2(0.5);
    if (u_range != 2) {{
        y = (y - 16.0 / 255.0) * (255.0 / 219.0);
        uv *= (255.0 / 224.0);
    }}
    vec3 rgb;
    if (u_matrix != 0) {{
        rgb = vec3(
            y + 1.5748 * uv.y,
            y - 0.1873 * uv.x - 0.4681 * uv.y,
            y + 1.8556 * uv.x
        );
    }} else {{
        rgb = vec3(
            y + 1.4020 * uv.y,
            y - 0.3441 * uv.x - 0.7141 * uv.y,
            y + 1.7720 * uv.x
        );
    }}
    vec4 c = vec4(clamp(rgb, 0.0, 1.0), 1.0);
    float r = u_radius;
    if (r > 0.5) {{
        vec2 p = (v_uv - 0.5) * u_size;
        vec2 q = abs(p) - (u_size * 0.5 - vec2(r));
        float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
        c.a = 1.0 - smoothstep(-0.75, 0.75, d);
    }}
    o_col = c;
}}"
    );
    let vs = gl.create_shader(glow::VERTEX_SHADER).ok()?;
    gl.shader_source(vs, &vs_src);
    gl.compile_shader(vs);
    if !gl.get_shader_compile_status(vs) {
        let log = gl.get_shader_info_log(vs);
        rewind::log::warn("gl_interop", &format!("NV12 vertex shader compile failed: {}", log.trim()));
        gl.delete_shader(vs);
        return None;
    }
    let fs = gl.create_shader(glow::FRAGMENT_SHADER).ok()?;
    gl.shader_source(fs, &fs_src);
    gl.compile_shader(fs);
    if !gl.get_shader_compile_status(fs) {
        let log = gl.get_shader_info_log(fs);
        rewind::log::warn("gl_interop", &format!("NV12 fragment shader compile failed: {}", log.trim()));
        gl.delete_shader(vs);
        gl.delete_shader(fs);
        return None;
    }
    let prog = gl.create_program().ok()?;
    gl.attach_shader(prog, vs);
    gl.attach_shader(prog, fs);
    gl.link_program(prog);
    gl.delete_shader(vs);
    gl.delete_shader(fs);
    if !gl.get_program_link_status(prog) {
        let log = gl.get_program_info_log(prog);
        rewind::log::warn("gl_interop", &format!("NV12 shader link failed: {}", log.trim()));
        gl.delete_program(prog);
        return None;
    }
    let vao = gl.create_vertex_array().ok()?;
    Some((prog, vao))
}

unsafe fn new_nv12_state(gl: &glow::Context) -> Option<Nv12GlState> {
    let (program, vao) = compile_nv12_program(gl)?;
    let Ok(y_tex) = gl.create_texture() else {
        gl.delete_program(program);
        gl.delete_vertex_array(vao);
        return None;
    };
    let Ok(uv_tex) = gl.create_texture() else {
        gl.delete_texture(y_tex);
        gl.delete_program(program);
        gl.delete_vertex_array(vao);
        return None;
    };
    Some(Nv12GlState {
        program,
        vao,
        y_tex,
        uv_tex,
        tex_w: 0,
        tex_h: 0,
        uploaded_seq: 0,
        uploaded_ptr: 0,
        u_y: gl.get_uniform_location(program, "u_y"),
        u_uv: gl.get_uniform_location(program, "u_uv"),
        u_size: gl.get_uniform_location(program, "u_size"),
        u_radius: gl.get_uniform_location(program, "u_radius"),
        u_matrix: gl.get_uniform_location(program, "u_matrix"),
        u_range: gl.get_uniform_location(program, "u_range"),
        u_y_bounds: gl.get_uniform_location(program, "u_y_bounds"),
        u_uv_bounds: gl.get_uniform_location(program, "u_uv_bounds"),
        u_uv_scale: gl.get_uniform_location(program, "u_uv_scale"),
    })
}

static NV12_PREPARED: AtomicBool = AtomicBool::new(false);
static NV12_GL_FAILED: AtomicBool = AtomicBool::new(false);
static NV12_LOGGED: AtomicBool = AtomicBool::new(false);

pub fn nv12_prepared() -> bool {
    NV12_PREPARED.load(Ordering::Acquire)
}

pub fn nv12_gl_available() -> bool {
    !NV12_GL_FAILED.load(Ordering::Acquire)
}

unsafe fn init_nv12_state(gl: &glow::Context, guard: &mut Option<Nv12GlState>) -> bool {
    if guard.is_some() {
        return true;
    }
    if NV12_GL_FAILED.load(Ordering::Acquire) {
        return false;
    }
    *guard = new_nv12_state(gl);
    let ok = guard.is_some();
    if !ok {
        NV12_GL_FAILED.store(true, Ordering::Release);
    }
    if !NV12_LOGGED.swap(true, Ordering::AcqRel) {
        let vendor = gl.get_parameter_string(glow::VENDOR);
        let renderer = gl.get_parameter_string(glow::RENDERER);
        let version = gl.get_parameter_string(glow::VERSION);
        let glsl = gl.get_parameter_string(glow::SHADING_LANGUAGE_VERSION);
        if ok {
            rewind::log::info(
                "gl_interop",
                &format!("NV12 GL ready (vendor={vendor}, renderer={renderer}, version={version}, glsl={glsl})"),
            );
        } else {
            rewind::log::warn(
                "gl_interop",
                &format!("NV12 GL unavailable, using CPU RGBA fallback (vendor={vendor}, renderer={renderer}, version={version}, glsl={glsl})"),
            );
        }
    }
    ok
}

pub fn prepare_nv12(gl: &glow::Context) {
    if let Ok(mut guard) = nv12_mutex().lock() {
        unsafe {
            let _ = init_nv12_state(gl, &mut guard);
        }
    }
    NV12_PREPARED.store(true, Ordering::Release);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nv12PlaneLayout {
    pub w: u32,
    pub h: u32,
    pub stride: u32,
    pub coded_h: u32,
    pub uv_w: u32,
    pub uv_h: u32,
    pub y_off: usize,
    pub y_bytes: usize,
    pub uv_off: usize,
    pub uv_bytes: usize,
}

pub fn compute_nv12_plane_layout(frame: &Nv12Frame) -> Option<Nv12PlaneLayout> {
    let w = frame.width;
    let h = frame.height;
    if w == 0 || h == 0 {
        return None;
    }
    let stride = frame.stride.max(w.saturating_add(frame.crop_x));
    let vis_h = h.saturating_add(frame.crop_y);
    let inferred_h = ((frame.data.len() * 2) / (3 * (stride as usize).max(1))) as u32;
    let coded_h = if frame.coded_height > vis_h {
        frame.coded_height
    } else {
        frame.coded_height.max(inferred_h).max(vis_h)
    };
    let cx = (frame.crop_x as usize).min((stride as usize).saturating_sub(w as usize));
    let cy = (frame.crop_y as usize).min((coded_h as usize).saturating_sub(h as usize));
    let uv_w = w.div_ceil(2);
    let uv_h = h.div_ceil(2);
    let y_bytes = (stride as usize).checked_mul(coded_h as usize)?;
    let uv_bytes = (stride as usize).checked_mul((cy / 2).saturating_add(uv_h as usize))?;
    let total_need = y_bytes.checked_add(uv_bytes)?;
    let y_off = cy.saturating_mul(stride as usize).saturating_add(cx);
    let uv_off = (cy / 2)
        .saturating_mul(stride as usize)
        .saturating_add(cx & !1);
    if frame.data.len() < total_need || y_off >= y_bytes || uv_off >= uv_bytes {
        return None;
    }
    Some(Nv12PlaneLayout {
        w,
        h,
        stride,
        coded_h,
        uv_w,
        uv_h,
        y_off,
        y_bytes,
        uv_off,
        uv_bytes,
    })
}

pub fn nv12_uv_clamp_bounds(w: u32, h: u32) -> ([f32; 4], [f32; 4], [f32; 2]) {
    let wf = w.max(1) as f32;
    let hf = h.max(1) as f32;
    let uv_w = w.max(1).div_ceil(2) as f32;
    let uv_h = h.max(1).div_ceil(2) as f32;
    let y_bounds = [0.5 / wf, 0.5 / hf, (wf - 0.5) / wf, (hf - 0.5) / hf];
    let uv_bounds = [
        0.5 / uv_w,
        0.5 / uv_h,
        (wf * 0.5 - 0.5).max(0.5) / uv_w,
        (hf * 0.5 - 0.5).max(0.5) / uv_h,
    ];
    let uv_scale = [(wf * 0.5) / uv_w, (hf * 0.5) / uv_h];
    (y_bounds, uv_bounds, uv_scale)
}

pub fn can_upload_nv12_layout(layout: &Nv12PlaneLayout) -> bool {
    if !layout.stride.is_multiple_of(2) || layout.w == 0 || layout.h == 0 || layout.uv_w == 0 || layout.uv_h == 0 {
        return false;
    }
    let stride = layout.stride as usize;
    let y_need = (layout.h as usize - 1)
        .checked_mul(stride)
        .and_then(|n| n.checked_add(layout.w as usize))
        .and_then(|n| n.checked_add(layout.y_off));
    let uv_need = (layout.uv_h as usize - 1)
        .checked_mul(stride)
        .and_then(|n| n.checked_add(layout.uv_w as usize * 2))
        .and_then(|n| n.checked_add(layout.uv_off));
    y_need.is_some_and(|n| n <= layout.y_bytes) && uv_need.is_some_and(|n| n <= layout.uv_bytes)
}

pub fn can_upload_nv12_frame(frame: &Nv12Frame) -> bool {
    compute_nv12_plane_layout(frame).is_some_and(|l| can_upload_nv12_layout(&l))
}

pub fn nv12_to_color_image_into(
    frame: &Nv12Frame,
    mut pixels: Vec<egui::Color32>,
) -> Option<egui::ColorImage> {
    let layout = compute_nv12_plane_layout(frame)?;
    let w = layout.w as usize;
    let h = layout.h as usize;
    let stride = layout.stride as usize;
    let data = &frame.data;
    let limited = frame.nominal_range != 2;
    let bt709 = frame.yuv_matrix_bit != 0;
    let uv_base = layout.y_bytes + layout.uv_off;
    let count = w.checked_mul(h)?;
    pixels.resize(count, egui::Color32::BLACK);
    for row in 0..h {
        let y_row = layout.y_off + row * stride;
        let uv_row = uv_base + (row / 2) * stride;
        let out_row = &mut pixels[row * w..(row + 1) * w];
        for (col, px) in out_row.iter_mut().enumerate() {
            let y_raw = data[y_row + col] as f32 * (1.0 / 255.0);
            let uv_idx = (uv_row + (col / 2) * 2).min(data.len().saturating_sub(2));
            let u_raw = data[uv_idx] as f32 * (1.0 / 255.0) - 0.5;
            let v_raw = data[uv_idx + 1] as f32 * (1.0 / 255.0) - 0.5;
            let (y, u, v) = if limited {
                (
                    (y_raw - 16.0 / 255.0) * (255.0 / 219.0),
                    u_raw * (255.0 / 224.0),
                    v_raw * (255.0 / 224.0),
                )
            } else {
                (y_raw, u_raw, v_raw)
            };
            let (r, g, b) = if bt709 {
                (
                    y + 1.5748 * v,
                    y - 0.1873 * u - 0.4681 * v,
                    y + 1.8556 * u,
                )
            } else {
                (
                    y + 1.4020 * v,
                    y - 0.3441 * u - 0.7141 * v,
                    y + 1.7720 * u,
                )
            };
            *px = egui::Color32::from_rgb(
                (r.clamp(0.0, 1.0) * 255.0).round() as u8,
                (g.clamp(0.0, 1.0) * 255.0).round() as u8,
                (b.clamp(0.0, 1.0) * 255.0).round() as u8,
            );
        }
    }
    Some(egui::ColorImage { size: [w, h], pixels })
}

pub fn paint_nv12_frame(
    gl: &glow::Context,
    info: &eframe::egui::PaintCallbackInfo,
    frame: &Nv12Frame,
    nearest: bool,
    radius_px: f32,
) -> bool {
    if NV12_GL_FAILED.load(Ordering::Acquire) {
        return false;
    }
    let Some(layout) = compute_nv12_plane_layout(frame).filter(can_upload_nv12_layout) else {
        return false;
    };
    let w = layout.w;
    let h = layout.h;
    let stride = layout.stride;
    let uv_w = layout.uv_w;
    let uv_h = layout.uv_h;
    let y_off = layout.y_off;
    let y_bytes = layout.y_bytes;
    let uv_off = layout.uv_off;
    let uv_bytes = layout.uv_bytes;
    let Ok(mut guard) = nv12_mutex().lock() else {
        return false;
    };
    unsafe {
        if !init_nv12_state(gl, &mut guard) {
            return false;
        }
        let Some(st) = guard.as_mut() else {
            return false;
        };
        let data_ptr = frame.data.as_ptr() as usize;
        let need_realloc = st.tex_w != w || st.tex_h != h;
        let need_upload = need_realloc || st.uploaded_seq != frame.seq || st.uploaded_ptr != data_ptr;
        let filter = if nearest {
            glow::NEAREST as i32
        } else {
            glow::LINEAR as i32
        };

        if need_upload {
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(st.y_tex));
            gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, stride as i32);
            if need_realloc {
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::R8 as i32,
                    w as i32,
                    h as i32,
                    0,
                    glow::RED,
                    glow::UNSIGNED_BYTE,
                    Some(&frame.data[y_off..y_bytes]),
                );
            } else {
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    0,
                    0,
                    w as i32,
                    h as i32,
                    glow::RED,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(&frame.data[y_off..y_bytes]),
                );
            }
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(st.uv_tex));
            gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, (stride / 2) as i32);
            let uv_slice = &frame.data[y_bytes + uv_off..y_bytes + uv_bytes];
            if need_realloc {
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RG8 as i32,
                    uv_w as i32,
                    uv_h as i32,
                    0,
                    glow::RG,
                    glow::UNSIGNED_BYTE,
                    Some(uv_slice),
                );
            } else {
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    0,
                    0,
                    uv_w as i32,
                    uv_h as i32,
                    glow::RG,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(uv_slice),
                );
            }
            gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, 0);
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            st.tex_w = w;
            st.tex_h = h;
            st.uploaded_seq = frame.seq;
            st.uploaded_ptr = data_ptr;
        }

        let vp = info.viewport_in_pixels();
        gl.viewport(vp.left_px, vp.from_bottom_px, vp.width_px, vp.height_px);
        if radius_px > 0.5 {
            gl.enable(glow::BLEND);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
        } else {
            gl.disable(glow::BLEND);
        }
        gl.use_program(Some(st.program));
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(st.y_tex));
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, filter);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, filter);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
        gl.active_texture(glow::TEXTURE1);
        gl.bind_texture(glow::TEXTURE_2D, Some(st.uv_tex));
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
        if let Some(loc) = &st.u_y {
            gl.uniform_1_i32(Some(loc), 0);
        }
        if let Some(loc) = &st.u_uv {
            gl.uniform_1_i32(Some(loc), 1);
        }
        if let Some(loc) = &st.u_size {
            gl.uniform_2_f32(Some(loc), vp.width_px.max(1) as f32, vp.height_px.max(1) as f32);
        }
        if let Some(loc) = &st.u_radius {
            gl.uniform_1_f32(Some(loc), radius_px);
        }
        if let Some(loc) = &st.u_matrix {
            gl.uniform_1_i32(Some(loc), frame.yuv_matrix_bit as i32);
        }
        if let Some(loc) = &st.u_range {
            gl.uniform_1_i32(Some(loc), frame.nominal_range as i32);
        }
        let (y_bounds, uv_bounds, uv_scale) = nv12_uv_clamp_bounds(w, h);
        if let Some(loc) = &st.u_y_bounds {
            gl.uniform_4_f32(Some(loc), y_bounds[0], y_bounds[1], y_bounds[2], y_bounds[3]);
        }
        if let Some(loc) = &st.u_uv_bounds {
            gl.uniform_4_f32(Some(loc), uv_bounds[0], uv_bounds[1], uv_bounds[2], uv_bounds[3]);
        }
        if let Some(loc) = &st.u_uv_scale {
            gl.uniform_2_f32(Some(loc), uv_scale[0], uv_scale[1]);
        }
        gl.bind_vertex_array(Some(st.vao));
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
        gl.bind_vertex_array(None);
        gl.active_texture(glow::TEXTURE1);
        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.use_program(None);
        gl.enable(glow::BLEND);
        true
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rewind::player::Nv12Frame;

    use super::{
        can_upload_nv12_frame, compute_nv12_plane_layout, is_vendor_allowlisted,
        nv12_shader_header, nv12_to_color_image_into, nv12_uv_clamp_bounds, DXGI_VENDOR_AMD,
    };

    #[test]
    fn vendor_allowlist_blocks_nvidia_intel_and_software() {
        assert!(!is_vendor_allowlisted(
            "NVIDIA Corporation",
            "NVIDIA GeForce RTX 4070/PCIe/SSE2",
            None
        ));
        assert!(!is_vendor_allowlisted(
            "NVIDIA Corporation",
            "NVIDIA GeForce RTX 4070/PCIe/SSE2",
            Some(0x10DE)
        ));
        assert!(!is_vendor_allowlisted(
            "NVIDIA Corporation",
            "NVIDIA GeForce RTX 4070/PCIe/SSE2",
            Some(DXGI_VENDOR_AMD)
        ));
        assert!(!is_vendor_allowlisted(
            "Intel",
            "Intel(R) UHD Graphics 770",
            None
        ));
        assert!(!is_vendor_allowlisted(
            "Intel",
            "Intel(R) UHD Graphics 770",
            Some(0x8086)
        ));
        assert!(!is_vendor_allowlisted(
            "Microsoft Corporation",
            "GDI Generic",
            None
        ));
        assert!(!is_vendor_allowlisted("Mesa", "llvmpipe", None));
    }

    #[test]
    fn vendor_allowlist_permits_only_same_adapter_amd() {
        assert!(is_vendor_allowlisted(
            "ATI Technologies Inc.",
            "AMD Radeon RX 580 Series",
            None
        ));
        assert!(is_vendor_allowlisted(
            "ATI Technologies Inc.",
            "AMD Radeon RX 580 Series",
            Some(DXGI_VENDOR_AMD)
        ));
        assert!(!is_vendor_allowlisted(
            "ATI Technologies Inc.",
            "AMD Radeon(TM) Graphics",
            Some(0x10DE)
        ));
        assert!(!is_vendor_allowlisted(
            "ATI Technologies Inc.",
            "AMD Radeon RX 580 Series",
            Some(0)
        ));
    }

    #[test]
    fn nv12_layout_skips_1088_padding_and_infers_coded_height() {
        let w = 1440_u32;
        let h = 1080_u32;
        let coded_h = 1088_u32;
        let stride = 1440_usize;
        let total = stride * coded_h as usize * 3 / 2;
        let mut data = vec![0_u8; total];
        data[..stride * h as usize].fill(200);
        data[stride * coded_h as usize..].fill(128);

        let frame = Nv12Frame {
            width: w,
            height: h,
            stride: stride as u32,
            coded_height: h,
            crop_x: 0,
            crop_y: 0,
            yuv_matrix_bit: 1,
            nominal_range: 1,
            data: Arc::new(data),
            seq: 1,
        };
        let layout = compute_nv12_plane_layout(&frame).expect("valid layout");
        assert_eq!(layout.coded_h, coded_h);
        assert_eq!(layout.y_off, 0);
        assert_eq!(layout.y_bytes, stride * coded_h as usize);
        assert_eq!(layout.uv_off, 0);
        assert_eq!(frame.data[layout.y_bytes + layout.uv_off], 128);
    }

    #[test]
    fn nv12_layout_respects_aperture_crop_offsets() {
        let w = 16_u32;
        let h = 12_u32;
        let stride = 24_usize;
        let coded_h = 20_usize;
        let crop_x = 4_u32;
        let crop_y = 4_u32;
        let mut data = vec![0_u8; stride * coded_h * 3 / 2];
        for row in crop_y as usize..(crop_y + h) as usize {
            data[row * stride + crop_x as usize..row * stride + crop_x as usize + w as usize]
                .fill(210);
        }
        let uv_base = stride * coded_h;
        for uv_row in (crop_y as usize / 2)..(crop_y as usize / 2 + h as usize / 2) {
            data[uv_base + uv_row * stride + (crop_x as usize & !1)
                ..uv_base + uv_row * stride + (crop_x as usize & !1) + w as usize]
                .fill(128);
        }
        let frame = Nv12Frame {
            width: w,
            height: h,
            stride: stride as u32,
            coded_height: coded_h as u32,
            crop_x,
            crop_y,
            yuv_matrix_bit: 1,
            nominal_range: 1,
            data: Arc::new(data),
            seq: 2,
        };
        let layout = compute_nv12_plane_layout(&frame).expect("valid cropped layout");
        assert_eq!(layout.y_off, 4 * stride + 4);
        assert_eq!(layout.uv_off, 2 * stride + 4);
        assert_eq!(frame.data[layout.y_off], 210);
        assert_eq!(frame.data[layout.y_bytes + layout.uv_off], 128);
    }

    #[test]
    fn nv12_uv_clamp_bounds_stay_inside_half_texel() {
        let (yb, uvb, scale) = nv12_uv_clamp_bounds(1440, 1080);
        assert!((yb[0] - 0.5 / 1440.0).abs() < 1e-6);
        assert!((yb[2] - (1.0 - 0.5 / 1440.0)).abs() < 1e-6);
        assert!((uvb[0] - 0.5 / 720.0).abs() < 1e-6);
        assert!((uvb[3] - (1.0 - 0.5 / 540.0)).abs() < 1e-6);
        assert!((scale[0] - 1.0).abs() < 1e-6);
        assert!((scale[1] - 1.0).abs() < 1e-6);

        let (_, odd_uvb, odd_scale) = nv12_uv_clamp_bounds(1439, 1079);
        assert!(odd_uvb[2] < 1.0 - 0.5 / 720.0);
        assert!(odd_uvb[3] < 1.0 - 0.5 / 540.0);
        assert!(odd_scale[0] < 1.0);
        assert!(odd_scale[1] < 1.0);
    }

    #[test]
    fn nv12_shader_header_selects_core_140_es_300_and_rejects_old_gl() {
        assert_eq!(nv12_shader_header("1.40"), Some("#version 140\n"));
        assert_eq!(nv12_shader_header("1.50 NVIDIA via Cg compiler"), Some("#version 140\n"));
        assert_eq!(nv12_shader_header("3.30 - Build 31.0.101"), Some("#version 140\n"));
        assert_eq!(nv12_shader_header("4.60"), Some("#version 140\n"));
        assert_eq!(
            nv12_shader_header("OpenGL ES GLSL ES 3.00 (ANGLE)"),
            Some("#version 300 es\nprecision highp float;\nprecision highp int;\n")
        );
        assert_eq!(
            nv12_shader_header("OpenGL ES GLSL ES 3.20"),
            Some("#version 300 es\nprecision highp float;\nprecision highp int;\n")
        );
        assert_eq!(nv12_shader_header("1.20"), None);
        assert_eq!(nv12_shader_header("1.30"), None);
        assert_eq!(nv12_shader_header("OpenGL ES GLSL ES 1.00"), None);
        assert_eq!(nv12_shader_header(""), None);
    }

    #[test]
    fn nv12_gl_upload_guard_rejects_odd_stride_and_short_cropped_uv_slice() {
        let odd_stride = Nv12Frame {
            width: 15,
            height: 11,
            stride: 17,
            coded_height: 12,
            crop_x: 0,
            crop_y: 0,
            yuv_matrix_bit: 1,
            nominal_range: 1,
            data: Arc::new(vec![128_u8; 17 * 12 * 3 / 2 + 17]),
            seq: 1,
        };
        assert!(!can_upload_nv12_frame(&odd_stride));
        let img = nv12_to_color_image_into(&odd_stride, Vec::new())
            .expect("cpu fallback handles odd stride");
        assert_eq!(img.size, [15, 11]);

        let cropped_odd = Nv12Frame {
            width: 15,
            height: 10,
            stride: 16,
            coded_height: 10,
            crop_x: 2,
            crop_y: 0,
            yuv_matrix_bit: 1,
            nominal_range: 1,
            data: Arc::new(vec![128_u8; 17 * 10 * 3 / 2]),
            seq: 2,
        };
        assert!(!can_upload_nv12_frame(&cropped_odd));
        let img = nv12_to_color_image_into(&cropped_odd, Vec::new())
            .expect("cpu fallback handles cropped odd width");
        assert_eq!(img.size, [15, 10]);

        let even = Nv12Frame {
            width: 16,
            height: 10,
            stride: 20,
            coded_height: 12,
            crop_x: 2,
            crop_y: 2,
            yuv_matrix_bit: 1,
            nominal_range: 1,
            data: Arc::new(vec![128_u8; 20 * 12 * 3 / 2]),
            seq: 3,
        };
        assert!(can_upload_nv12_frame(&even));
    }

    #[test]
    fn nv12_to_color_image_matches_bt709_bt601_ranges_and_crops() {
        let make = |y: u8, u: u8, v: u8, matrix: u32, range: u32| {
            let (w, h, stride, coded_h) = (8_u32, 6_u32, 12_usize, 8_usize);
            let mut data = vec![0_u8; stride * coded_h * 3 / 2];
            for row in 2..8 {
                for col in 2..10 {
                    data[row * stride + col] = y;
                }
            }
            let uv_base = stride * coded_h;
            for row in 1..4 {
                for col in (2..10).step_by(2) {
                    data[uv_base + row * stride + col] = u;
                    data[uv_base + row * stride + col + 1] = v;
                }
            }
            let frame = Nv12Frame {
                width: w,
                height: h,
                stride: stride as u32,
                coded_height: coded_h as u32,
                crop_x: 2,
                crop_y: 2,
                yuv_matrix_bit: matrix,
                nominal_range: range,
                data: Arc::new(data),
                seq: 1,
            };
            let img = nv12_to_color_image_into(&frame, Vec::new()).expect("convert nv12");
            assert_eq!(img.size, [8, 6]);
            img.pixels[0]
        };

        let black_lim = make(16, 128, 128, 1, 1);
        assert!(black_lim.r() <= 1 && black_lim.g() <= 1 && black_lim.b() <= 1);
        let white_lim = make(235, 128, 128, 1, 1);
        assert!(white_lim.r() >= 254 && white_lim.g() >= 254 && white_lim.b() >= 254);
        let gray_lim = make(80, 128, 128, 1, 1);
        assert!((gray_lim.r() as i32 - 75).abs() <= 1);
        let gray_full = make(80, 128, 128, 1, 2);
        assert!((gray_full.r() as i32 - 80).abs() <= 1);
        let dark_full = make(16, 128, 128, 1, 2);
        assert!((dark_full.r() as i32 - 16).abs() <= 1);
        let bright_full = make(245, 128, 128, 1, 2);
        assert!((bright_full.r() as i32 - 245).abs() <= 1);
        let red_709 = make(63, 102, 240, 1, 1);
        assert!(red_709.r() >= 245 && red_709.g() <= 10 && red_709.b() <= 10);
        let red_601 = make(81, 90, 240, 0, 1);
        assert!(red_601.r() >= 245 && red_601.g() <= 10 && red_601.b() <= 10);
    }
}
