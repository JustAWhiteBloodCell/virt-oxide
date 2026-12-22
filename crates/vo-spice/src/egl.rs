//! Reading SPICE OpenGL buffers back through the GPU that made them.
//!
//! QEMU passes the guest's GPU buffer without saying how its pixels are laid
//! out (AMD and Intel tile them), so it can't be read from memory directly.
//! Handed back to the same GPU through EGL, whose driver knows the layout,
//! it reads out as a plain picture; virt-viewer shows it the same way.
//! libEGL is loaded when first needed, so hosts without it still start.

use std::ffi::{CStr, c_char, c_void};
use std::os::fd::{AsRawFd, BorrowedFd};

use glow::HasContext;
use libloading::Library;

type Ptr = *mut c_void;
type EglInt = i32;

const EGL_NONE: EglInt = 0x3038;
const EGL_EXTENSIONS: EglInt = 0x3055;
const EGL_HEIGHT: EglInt = 0x3056;
const EGL_WIDTH: EglInt = 0x3057;
const EGL_CONTEXT_CLIENT_VERSION: EglInt = 0x3098;
const EGL_OPENGL_ES_API: u32 = 0x30A0;
const EGL_PLATFORM_DEVICE_EXT: u32 = 0x313F;
const EGL_DRM_DEVICE_FILE_EXT: EglInt = 0x3233;
const EGL_LINUX_DMA_BUF_EXT: u32 = 0x3270;
const EGL_LINUX_DRM_FOURCC_EXT: EglInt = 0x3271;
const EGL_DMA_BUF_PLANE0_FD_EXT: EglInt = 0x3272;
const EGL_DMA_BUF_PLANE0_OFFSET_EXT: EglInt = 0x3273;
const EGL_DMA_BUF_PLANE0_PITCH_EXT: EglInt = 0x3274;
const EGL_DRM_RENDER_NODE_FILE_EXT: EglInt = 0x3377;

type GetProcAddress = unsafe extern "C" fn(*const c_char) -> Ptr;
type QueryString = unsafe extern "C" fn(Ptr, EglInt) -> *const c_char;
type GetError = unsafe extern "C" fn() -> EglInt;
type Initialize = unsafe extern "C" fn(Ptr, *mut EglInt, *mut EglInt) -> u32;
type BindApi = unsafe extern "C" fn(u32) -> u32;
type CreateContext = unsafe extern "C" fn(Ptr, Ptr, Ptr, *const EglInt) -> Ptr;
type MakeCurrent = unsafe extern "C" fn(Ptr, Ptr, Ptr, Ptr) -> u32;
type QueryDevices = unsafe extern "C" fn(EglInt, *mut Ptr, *mut EglInt) -> u32;
type QueryDeviceString = unsafe extern "C" fn(Ptr, EglInt) -> *const c_char;
type GetPlatformDisplay = unsafe extern "C" fn(u32, Ptr, *const EglInt) -> Ptr;
type CreateImage = unsafe extern "C" fn(Ptr, Ptr, u32, Ptr, *const EglInt) -> Ptr;
type DestroyImage = unsafe extern "C" fn(Ptr, Ptr) -> u32;
type ImageTargetTexture = unsafe extern "C" fn(u32, Ptr);

/// An EGL context on one GPU, with no window, current on the display
/// thread when used.
pub struct Egl {
    _lib: Library,
    display: Ptr,
    context: Ptr,
    get_error: GetError,
    make_current: MakeCurrent,
    create_image: CreateImage,
    destroy_image: DestroyImage,
    image_target: ImageTargetTexture,
    gl: glow::Context,
    framebuffer: glow::Framebuffer,
    /// Buffers imported lately, the one shown first: QEMU passes the same
    /// few buffers over and over (a new scanout for nearly every frame),
    /// so each is imported once.
    images: Vec<Imported>,
    /// The GPU, by render node, for messages.
    pub node: String,
}

/// A buffer imported into the GPU: its EGL image and the texture over it.
struct Imported {
    /// The dmabuf (device and inode, which the kernel never reuses while
    /// it lives) and how it was described.
    key: (u64, u64, u32, u32, u32, u32),
    image: Ptr,
    texture: glow::Texture,
}

/// How many buffers stay imported.
const KEEP: usize = 4;

// SAFETY: used only from the display thread, made current before each use.
unsafe impl Send for Egl {}

/// What a buffer's import needs to know.
pub struct Buffer<'a> {
    pub fd: BorrowedFd<'a>,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub fourcc: u32,
}

fn has(list: *const c_char, ext: &str) -> bool {
    !list.is_null()
        // SAFETY: EGL returns a NUL-terminated string that lives on.
        && unsafe { CStr::from_ptr(list) }
            .to_string_lossy()
            .split(' ')
            .any(|e| e == ext)
}

impl Egl {
    /// EGL on the GPU whose render node is `node`, or the first GPU EGL
    /// lists that has one.
    pub fn open(node: Option<&str>) -> Result<Self, String> {
        // SAFETY: libEGL's entry points, called as the EGL spec gives them.
        unsafe { Self::open_unsafe(node) }
    }

    unsafe fn open_unsafe(node: Option<&str>) -> Result<Self, String> {
        let lib = unsafe { Library::new("libEGL.so.1") }
            .map_err(|e| format!("EGL isn't installed ({e})"))?;
        macro_rules! sym {
            ($name:literal, $ty:ty) => {
                *unsafe { lib.get::<$ty>(concat!($name, "\0").as_bytes()) }
                    .map_err(|e| format!("libEGL has no {}: {e}", $name))?
            };
        }
        let get_proc: GetProcAddress = sym!("eglGetProcAddress", GetProcAddress);
        let query_string: QueryString = sym!("eglQueryString", QueryString);
        let get_error: GetError = sym!("eglGetError", GetError);
        let initialize: Initialize = sym!("eglInitialize", Initialize);
        let bind_api: BindApi = sym!("eglBindAPI", BindApi);
        let create_context: CreateContext = sym!("eglCreateContext", CreateContext);
        let make_current: MakeCurrent = sym!("eglMakeCurrent", MakeCurrent);
        let ext = |name: &CStr| -> Result<Ptr, String> {
            let p = unsafe { get_proc(name.as_ptr()) };
            if p.is_null() {
                Err(format!("EGL has no {}", name.to_string_lossy()))
            } else {
                Ok(p)
            }
        };
        let client = unsafe { query_string(std::ptr::null_mut(), EGL_EXTENSIONS) };
        if !has(client, "EGL_EXT_platform_device") {
            return Err("EGL can't pick a GPU (no EGL_EXT_platform_device)".into());
        }
        let query_devices: QueryDevices =
            unsafe { std::mem::transmute(ext(c"eglQueryDevicesEXT")?) };
        let device_string: QueryDeviceString =
            unsafe { std::mem::transmute(ext(c"eglQueryDeviceStringEXT")?) };
        let platform_display: GetPlatformDisplay =
            unsafe { std::mem::transmute(ext(c"eglGetPlatformDisplayEXT")?) };

        let mut devices = [std::ptr::null_mut(); 16];
        let mut n = 0;
        if unsafe { query_devices(16, devices.as_mut_ptr(), &mut n) } == 0 {
            return Err("EGL couldn't list the GPUs".into());
        }
        let file = |d: Ptr, what: EglInt| {
            let s = unsafe { device_string(d, what) };
            (!s.is_null()).then(|| unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned())
        };
        let mut found = None;
        for &d in &devices[..n.max(0) as usize] {
            let Some(render) = file(d, EGL_DRM_RENDER_NODE_FILE_EXT) else {
                continue;
            };
            let card = file(d, EGL_DRM_DEVICE_FILE_EXT);
            let wanted = match node {
                Some(want) => render == want || card.as_deref() == Some(want),
                None => true,
            };
            if wanted {
                found = Some((d, render));
                break;
            }
        }
        let (device, render) = found.ok_or_else(|| match node {
            Some(n) => format!("EGL has no GPU with the render node {n}"),
            None => "EGL lists no GPU".into(),
        })?;

        let display =
            unsafe { platform_display(EGL_PLATFORM_DEVICE_EXT, device, [EGL_NONE].as_ptr()) };
        if display.is_null()
            || unsafe { initialize(display, std::ptr::null_mut(), std::ptr::null_mut()) } == 0
        {
            return Err(format!(
                "EGL couldn't open {render} (error {:#x})",
                unsafe { get_error() }
            ));
        }
        let exts = unsafe { query_string(display, EGL_EXTENSIONS) };
        for need in [
            "EGL_EXT_image_dma_buf_import",
            "EGL_KHR_surfaceless_context",
            "EGL_KHR_no_config_context",
        ] {
            if !has(exts, need) {
                return Err(format!("EGL on {render} lacks {need}"));
            }
        }
        unsafe { bind_api(EGL_OPENGL_ES_API) };
        let attrs = [EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE];
        let context = unsafe {
            create_context(
                display,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                attrs.as_ptr(),
            )
        };
        let none = std::ptr::null_mut();
        if context.is_null() || unsafe { make_current(display, none, none, context) } == 0 {
            return Err(format!(
                "EGL couldn't make an OpenGL ES context on {render} (error {:#x})",
                unsafe { get_error() }
            ));
        }
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name| get_proc(name.as_ptr()) as *const _)
        };
        let framebuffer = unsafe { gl.create_framebuffer() }?;
        Ok(Self {
            create_image: unsafe {
                std::mem::transmute::<Ptr, CreateImage>(ext(c"eglCreateImageKHR")?)
            },
            destroy_image: unsafe {
                std::mem::transmute::<Ptr, DestroyImage>(ext(c"eglDestroyImageKHR")?)
            },
            image_target: unsafe {
                std::mem::transmute::<Ptr, ImageTargetTexture>(ext(
                    c"glEGLImageTargetTexture2DOES",
                )?)
            },
            _lib: lib,
            display,
            context,
            get_error,
            make_current,
            gl,
            framebuffer,
            images: Vec::new(),
            node: render,
        })
    }

    fn current(&self) {
        let none = std::ptr::null_mut();
        // SAFETY: our display and context, on the thread that uses them.
        unsafe { (self.make_current)(self.display, none, none, self.context) };
    }

    /// Shows `buffer` from now on, in place of the one before.
    pub fn import(&mut self, b: &Buffer) -> Result<(), String> {
        self.current();
        let st = device_and_inode(b.fd)?;
        let key = (st.0, st.1, b.width, b.height, b.stride, b.fourcc);
        if let Some(i) = self.images.iter().position(|m| m.key == key) {
            let m = self.images.remove(i);
            self.images.insert(0, m);
            return self.attach();
        }
        let attrs = [
            EGL_WIDTH,
            b.width as EglInt,
            EGL_HEIGHT,
            b.height as EglInt,
            EGL_LINUX_DRM_FOURCC_EXT,
            b.fourcc as EglInt,
            EGL_DMA_BUF_PLANE0_FD_EXT,
            b.fd.as_raw_fd(),
            EGL_DMA_BUF_PLANE0_OFFSET_EXT,
            0,
            EGL_DMA_BUF_PLANE0_PITCH_EXT,
            b.stride as EglInt,
            EGL_NONE,
        ];
        // SAFETY: EGL_LINUX_DMA_BUF_EXT takes no context or client buffer;
        // the driver takes its own reference to the fd.
        let image = unsafe {
            (self.create_image)(
                self.display,
                std::ptr::null_mut(),
                EGL_LINUX_DMA_BUF_EXT,
                std::ptr::null_mut(),
                attrs.as_ptr(),
            )
        };
        if image.is_null() {
            return Err(format!(
                "{} wouldn't take the GPU buffer (EGL error {:#x})",
                self.node,
                // SAFETY: no arguments.
                unsafe { (self.get_error)() }
            ));
        }
        // SAFETY: a texture of our own over the image, on our context.
        let texture = unsafe {
            let gl = &self.gl;
            let tex = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::NEAREST as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::NEAREST as i32,
            );
            (self.image_target)(glow::TEXTURE_2D, image);
            tex
        };
        self.images.insert(
            0,
            Imported {
                key,
                image,
                texture,
            },
        );
        while self.images.len() > KEEP {
            let old = self.images.pop().expect("more than KEEP");
            self.free(old);
        }
        self.attach()
    }

    /// Points the framebuffer we read from at the buffer shown.
    fn attach(&mut self) -> Result<(), String> {
        let tex = self.images.first().map(|m| m.texture);
        // SAFETY: our framebuffer and texture, on our context.
        unsafe {
            let gl = &self.gl;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                tex,
                0,
            );
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            if status != glow::FRAMEBUFFER_COMPLETE {
                let m = self.images.remove(0);
                self.free(m);
                return Err(format!(
                    "{} can't read the GPU buffer back (framebuffer status {status:#x})",
                    self.node
                ));
            }
        }
        Ok(())
    }

    /// Reads `w`x`h` pixels at (`x`, `y`) in the buffer's own rows (row 0
    /// first in memory) as RGBA.
    pub fn read(&mut self, x: i32, y: i32, w: i32, h: i32, rgba: &mut [u8]) -> Result<(), String> {
        if self.images.is_empty() {
            return Err("no GPU buffer to read".into());
        }
        self.current();
        // SAFETY: reads into a slice of exactly w*h*4 bytes.
        unsafe {
            let gl = &self.gl;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            gl.read_pixels(
                x,
                y,
                w,
                h,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(rgba)),
            );
        }
        Ok(())
    }

    fn free(&mut self, m: Imported) {
        // SAFETY: ours, made in `import`.
        unsafe {
            self.gl.delete_texture(m.texture);
            (self.destroy_image)(self.display, m.image);
        }
    }
}

/// The device and inode of `fd`.
fn device_and_inode(fd: BorrowedFd) -> Result<(u64, u64), String> {
    // SAFETY: fstat fills in a stat buffer for a descriptor we hold.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut st) } != 0 {
        return Err(format!(
            "the GPU buffer can't be looked at: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok((st.st_dev, st.st_ino))
}

impl Drop for Egl {
    fn drop(&mut self) {
        self.current();
        for m in std::mem::take(&mut self.images) {
            self.free(m);
        }
    }
}
