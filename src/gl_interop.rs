use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use eframe::glow::{self, HasContext};
use rewind::player::ZeroCopyFrame;

const GL_TEXTURE_2D: u32 = 0x0DE1;
const WGL_ACCESS_READ_ONLY_NV: u32 = 0x0000;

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
        if p.is_null() {
            None
        } else {
            Some(p)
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

pub fn has_active_ring() -> bool {
    HAS_ACTIVE_RING.load(Ordering::Acquire)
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
    if (u_radius > 0.5) {
        vec2 p = (v_uv - 0.5) * u_size;
        vec2 q = abs(p) - (u_size * 0.5 - vec2(u_radius));
        float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - u_radius;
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
    if guard.is_none() {
        let Some(fns) = load_wgl_dx_fns() else {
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
        release_entries(gl, st);
        let h_dev = (st.fns.open_device)(frame.device_raw as *mut c_void);
        if h_dev == 0 {
            st.failed = true;
            return false;
        }
        st.device_gen = frame.device_gen;
        st.h_dev = h_dev;
    }
    if st.ring_gen != frame.ring_gen {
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

pub fn prewarm_ring(gl: &glow::Context, frame: &ZeroCopyFrame) -> bool {
    let Ok(mut guard) = state_mutex().lock() else {
        return false;
    };
    unsafe { ensure_ring_ready(gl, &mut guard, frame) }
}

pub fn release_ring_keep_device(gl: &glow::Context) {
    if let Ok(mut guard) = state_mutex().lock() {
        if let Some(st) = guard.as_mut() {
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

        let mut h_obj = st.entries[idx].h_obj;
        let gl_tex = st.entries[idx].gl_tex;
        if (st.fns.lock_objects)(st.h_dev, 1, &mut h_obj) == 0 {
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

        let _ = (st.fns.unlock_objects)(st.h_dev, 1, &mut h_obj);
        true
    }
}

pub fn cleanup(gl: &glow::Context) {
    if let Ok(mut guard) = state_mutex().lock() {
        if let Some(st) = guard.as_mut() {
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
}
