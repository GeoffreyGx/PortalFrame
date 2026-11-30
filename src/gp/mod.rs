//! Safe(ish) wrapper around libgphoto2. Everything here must be used from a
//! single thread: libgphoto2 camera handles are not thread-safe.

mod ffi;

use std::ffi::{CStr, CString, c_void};
use std::fmt;
use std::os::raw::{c_char, c_int};
use std::ptr;

#[derive(Debug, Clone)]
pub struct Error {
    pub code: i32,
    pub msg: String,
}

impl Error {
    fn from_code(code: c_int) -> Self {
        let msg = unsafe {
            let p = ffi::gp_result_as_string(code);
            if p.is_null() { format!("error {code}") } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
        };
        Error { code, msg }
    }
    pub fn other(msg: impl Into<String>) -> Self {
        Error { code: -1, msg: msg.into() }
    }
    pub fn is_busy(&self) -> bool {
        self.code == ffi::GP_ERROR_CAMERA_BUSY
    }
    /// Errors that mean the camera is gone (unplugged, Wi-Fi dropped...).
    pub fn is_fatal(&self) -> bool {
        // GP_ERROR_IO, IO_READ, IO_WRITE, IO_USB_FIND, IO_USB_CLAIM
        matches!(self.code, -7 | -34 | -35 | -52 | -53)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.msg, self.code)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

fn check(code: c_int) -> Result<c_int> {
    if code < ffi::GP_OK { Err(Error::from_code(code)) } else { Ok(code) }
}

fn cstr(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap()
}

unsafe fn from_c(p: *const c_char) -> String {
    if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

fn from_c_array(a: &[c_char]) -> String {
    let bytes: Vec<u8> = a.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

// ---------------------------------------------------------------------------
// Public data types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedCamera {
    pub model: String,
    pub port: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CamPath {
    pub folder: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetKind {
    Window,
    Section,
    Text,
    Range,
    Toggle,
    Radio,
    Menu,
    Button,
    Date,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    None,
    Text(String),
    Float(f32),
    Int(i32),
}

impl Value {
    pub fn as_text(&self) -> String {
        match self {
            Value::None => String::new(),
            Value::Text(s) => s.clone(),
            Value::Float(f) => format!("{f}"),
            Value::Int(i) => i.to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ConfigNode {
    pub name: String,
    pub label: String,
    pub kind: WidgetKind,
    pub readonly: bool,
    pub value: Value,
    pub choices: Vec<String>,
    pub range: (f32, f32, f32),
    pub children: Vec<ConfigNode>,
}

impl ConfigNode {
    pub fn find(&self, name: &str) -> Option<&ConfigNode> {
        if self.name == name && !matches!(self.kind, WidgetKind::Window | WidgetKind::Section) {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find(name))
    }

    pub fn find_mut(&mut self, name: &str) -> Option<&mut ConfigNode> {
        if self.name == name && !matches!(self.kind, WidgetKind::Window | WidgetKind::Section) {
            return Some(self);
        }
        self.children.iter_mut().find_map(|c| c.find_mut(name))
    }
}

pub enum Event {
    Timeout,
    FileAdded(CamPath),
    CaptureComplete,
    Unknown(String),
    Other,
}

// ---------------------------------------------------------------------------
// Context + camera
// ---------------------------------------------------------------------------

struct Context(*mut ffi::GPContext);

impl Context {
    fn new() -> Result<Self> {
        let p = unsafe { ffi::gp_context_new() };
        if p.is_null() { Err(Error::other("could not create gphoto2 context")) } else { Ok(Context(p)) }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        unsafe { ffi::gp_context_unref(self.0) }
    }
}

/// List cameras currently visible to libgphoto2 (USB, and some serial/IP).
pub fn autodetect() -> Result<Vec<DetectedCamera>> {
    let ctx = Context::new()?;
    unsafe {
        let mut list = ptr::null_mut();
        check(ffi::gp_list_new(&mut list))?;
        let r = ffi::gp_camera_autodetect(list, ctx.0);
        let mut out = Vec::new();
        if r >= 0 {
            for i in 0..ffi::gp_list_count(list) {
                let (mut n, mut v) = (ptr::null(), ptr::null());
                ffi::gp_list_get_name(list, i, &mut n);
                ffi::gp_list_get_value(list, i, &mut v);
                out.push(DetectedCamera { model: from_c(n), port: from_c(v) });
            }
        }
        ffi::gp_list_free(list);
        check(r)?;
        // Some drivers list the same camera twice (e.g. "usb:" generic + specific)
        out.dedup();
        Ok(out)
    }
}

pub struct Camera {
    cam: *mut ffi::Camera,
    ctx: Context,
    pub model: String,
}

impl Camera {
    /// Open a camera. `model`/`port` None = first auto-detected camera.
    /// For Wi-Fi use model "PTP/IP Camera" and port "ptpip:192.168.1.2".
    pub fn open(model: Option<&str>, port: Option<&str>) -> Result<Camera> {
        let ctx = Context::new()?;
        let mut cam = ptr::null_mut();
        unsafe {
            check(ffi::gp_camera_new(&mut cam))?;
            let camera = Camera { cam, ctx, model: model.unwrap_or("Camera").to_string() };

            if let Some(model) = model {
                let mut al = ptr::null_mut();
                check(ffi::gp_abilities_list_new(&mut al))?;
                let r = (|| -> Result<()> {
                    check(ffi::gp_abilities_list_load(al, camera.ctx.0))?;
                    let idx = check(ffi::gp_abilities_list_lookup_model(al, cstr(model).as_ptr()))?;
                    let mut ab: ffi::CameraAbilities = std::mem::zeroed();
                    check(ffi::gp_abilities_list_get_abilities(al, idx, &mut ab))?;
                    check(ffi::gp_camera_set_abilities(camera.cam, ab))?;
                    Ok(())
                })();
                ffi::gp_abilities_list_free(al);
                r?;
            }

            if let Some(port) = port {
                let mut pl = ptr::null_mut();
                check(ffi::gp_port_info_list_new(&mut pl))?;
                let r = (|| -> Result<()> {
                    check(ffi::gp_port_info_list_load(pl))?;
                    // lookup_path also matches generic entries such as "ptpip:" + any IP
                    let idx = check(ffi::gp_port_info_list_lookup_path(pl, cstr(port).as_ptr()))?;
                    let mut info: ffi::GPPortInfo = ptr::null_mut();
                    check(ffi::gp_port_info_list_get_info(pl, idx, &mut info))?;
                    check(ffi::gp_camera_set_port_info(camera.cam, info))?;
                    Ok(())
                })();
                // The camera keeps its own copy of the port info.
                ffi::gp_port_info_list_free(pl);
                r?;
            }

            check(ffi::gp_camera_init(camera.cam, camera.ctx.0))?;
            Ok(camera)
        }
    }

    // ---- configuration --------------------------------------------------

    pub fn config(&self) -> Result<ConfigNode> {
        unsafe {
            let mut root = ptr::null_mut();
            check(ffi::gp_camera_get_config(self.cam, &mut root, self.ctx.0))?;
            let node = read_widget(root);
            ffi::gp_widget_free(root);
            Ok(node)
        }
    }

    /// Read one setting without fetching the whole tree (cheap; used for polling).
    pub fn get_config(&self, name: &str) -> Result<ConfigNode> {
        let cname = cstr(name);
        unsafe {
            let mut w = ptr::null_mut();
            check(ffi::gp_camera_get_single_config(self.cam, cname.as_ptr(), &mut w, self.ctx.0))?;
            let node = read_widget(w);
            ffi::gp_widget_free(w);
            Ok(node)
        }
    }

    pub fn set_config(&self, name: &str, value: &Value) -> Result<()> {
        let cname = cstr(name);
        unsafe {
            // Fast path: single-config API (only touches one property).
            let mut w = ptr::null_mut();
            let r = ffi::gp_camera_get_single_config(self.cam, cname.as_ptr(), &mut w, self.ctx.0);
            if r >= 0 {
                let res = write_widget(w, value)
                    .and_then(|_| check(ffi::gp_camera_set_single_config(self.cam, cname.as_ptr(), w, self.ctx.0)));
                ffi::gp_widget_free(w);
                return res.map(|_| ());
            }
            // Slow path: full tree.
            let mut root = ptr::null_mut();
            check(ffi::gp_camera_get_config(self.cam, &mut root, self.ctx.0))?;
            let mut child = ptr::null_mut();
            let res = check(ffi::gp_widget_get_child_by_name(root, cname.as_ptr(), &mut child))
                .and_then(|_| write_widget(child, value))
                .and_then(|_| check(ffi::gp_camera_set_config(self.cam, root, self.ctx.0)));
            ffi::gp_widget_free(root);
            res.map(|_| ())
        }
    }

    // ---- capture --------------------------------------------------------

    /// Grab one live-view frame (JPEG bytes on virtually every camera).
    pub fn capture_preview(&self) -> Result<Vec<u8>> {
        unsafe {
            let file = CamFile::new()?;
            check(ffi::gp_camera_capture_preview(self.cam, file.0, self.ctx.0))?;
            file.data()
        }
    }

    pub fn capture(&self) -> Result<CamPath> {
        unsafe {
            let mut p: ffi::CameraFilePath = std::mem::zeroed();
            check(ffi::gp_camera_capture(self.cam, ffi::GP_CAPTURE_IMAGE, &mut p, self.ctx.0))?;
            Ok(CamPath { folder: from_c_array(&p.folder), name: from_c_array(&p.name) })
        }
    }

    pub fn download(&self, path: &CamPath) -> Result<Vec<u8>> {
        unsafe {
            let file = CamFile::new()?;
            check(ffi::gp_camera_file_get(
                self.cam,
                cstr(&path.folder).as_ptr(),
                cstr(&path.name).as_ptr(),
                ffi::GP_FILE_TYPE_NORMAL,
                file.0,
                self.ctx.0,
            ))?;
            file.data()
        }
    }

    pub fn delete(&self, path: &CamPath) -> Result<()> {
        unsafe {
            check(ffi::gp_camera_file_delete(
                self.cam,
                cstr(&path.folder).as_ptr(),
                cstr(&path.name).as_ptr(),
                self.ctx.0,
            ))
            .map(|_| ())
        }
    }

    pub fn wait_event(&self, timeout_ms: i32) -> Result<Event> {
        unsafe {
            let mut kind: c_int = 0;
            let mut data: *mut c_void = ptr::null_mut();
            check(ffi::gp_camera_wait_for_event(self.cam, timeout_ms, &mut kind, &mut data, self.ctx.0))?;
            let ev = match kind {
                ffi::GP_EVENT_TIMEOUT => Event::Timeout,
                ffi::GP_EVENT_FILE_ADDED if !data.is_null() => {
                    let p = &*(data as *const ffi::CameraFilePath);
                    Event::FileAdded(CamPath { folder: from_c_array(&p.folder), name: from_c_array(&p.name) })
                }
                ffi::GP_EVENT_CAPTURE_COMPLETE => Event::CaptureComplete,
                ffi::GP_EVENT_UNKNOWN => Event::Unknown(from_c(data as *const c_char)),
                _ => Event::Other,
            };
            if !data.is_null() {
                libc_free(data);
            }
            Ok(ev)
        }
    }
}

/// Moves a freshly opened camera from the connection thread to the worker.
/// libgphoto2 handles are not thread-affine; they just must never be used by two
/// threads at once, and ownership guarantees that.
pub struct SendCamera(pub Camera);
unsafe impl Send for SendCamera {}

impl Drop for Camera {
    fn drop(&mut self) {
        unsafe {
            ffi::gp_camera_exit(self.cam, self.ctx.0);
            ffi::gp_camera_unref(self.cam);
        }
    }
}

unsafe extern "C" {
    #[link_name = "free"]
    fn libc_free(p: *mut c_void);
}

struct CamFile(*mut ffi::CameraFile);

impl CamFile {
    fn new() -> Result<Self> {
        let mut f = ptr::null_mut();
        check(unsafe { ffi::gp_file_new(&mut f) })?;
        Ok(CamFile(f))
    }
    fn data(&self) -> Result<Vec<u8>> {
        unsafe {
            let mut d: *const c_char = ptr::null();
            let mut size = 0;
            check(ffi::gp_file_get_data_and_size(self.0, &mut d, &mut size))?;
            if d.is_null() || size == 0 {
                return Err(Error::other("camera returned an empty file"));
            }
            Ok(std::slice::from_raw_parts(d as *const u8, size as usize).to_vec())
        }
    }
}

impl Drop for CamFile {
    fn drop(&mut self) {
        unsafe { ffi::gp_file_unref(self.0) };
    }
}

// ---------------------------------------------------------------------------
// Widget helpers
// ---------------------------------------------------------------------------

unsafe fn widget_kind(w: *mut ffi::CameraWidget) -> WidgetKind {
    let mut t: c_int = 0;
    unsafe { ffi::gp_widget_get_type(w, &mut t) };
    match t {
        ffi::GP_WIDGET_WINDOW => WidgetKind::Window,
        ffi::GP_WIDGET_SECTION => WidgetKind::Section,
        ffi::GP_WIDGET_TEXT => WidgetKind::Text,
        ffi::GP_WIDGET_RANGE => WidgetKind::Range,
        ffi::GP_WIDGET_TOGGLE => WidgetKind::Toggle,
        ffi::GP_WIDGET_RADIO => WidgetKind::Radio,
        ffi::GP_WIDGET_MENU => WidgetKind::Menu,
        ffi::GP_WIDGET_BUTTON => WidgetKind::Button,
        _ => WidgetKind::Date,
    }
}

unsafe fn read_widget(w: *mut ffi::CameraWidget) -> ConfigNode {
    unsafe {
        let kind = widget_kind(w);
        let (mut n, mut l) = (ptr::null(), ptr::null());
        ffi::gp_widget_get_name(w, &mut n);
        ffi::gp_widget_get_label(w, &mut l);
        let mut ro: c_int = 0;
        ffi::gp_widget_get_readonly(w, &mut ro);

        let mut node = ConfigNode {
            name: from_c(n),
            label: from_c(l),
            kind,
            readonly: ro != 0,
            value: Value::None,
            choices: Vec::new(),
            range: (0.0, 0.0, 0.0),
            children: Vec::new(),
        };

        match kind {
            WidgetKind::Window | WidgetKind::Section => {
                for i in 0..ffi::gp_widget_count_children(w).max(0) {
                    let mut c = ptr::null_mut();
                    if ffi::gp_widget_get_child(w, i, &mut c) >= 0 && !c.is_null() {
                        node.children.push(read_widget(c));
                    }
                }
            }
            WidgetKind::Text | WidgetKind::Radio | WidgetKind::Menu => {
                let mut s: *const c_char = ptr::null();
                if ffi::gp_widget_get_value(w, &mut s as *mut _ as *mut c_void) >= 0 {
                    node.value = Value::Text(from_c(s));
                }
                if kind != WidgetKind::Text {
                    for i in 0..ffi::gp_widget_count_choices(w).max(0) {
                        let mut c: *const c_char = ptr::null();
                        if ffi::gp_widget_get_choice(w, i, &mut c) >= 0 {
                            node.choices.push(from_c(c));
                        }
                    }
                }
            }
            WidgetKind::Range => {
                let mut f: f32 = 0.0;
                if ffi::gp_widget_get_value(w, &mut f as *mut _ as *mut c_void) >= 0 {
                    node.value = Value::Float(f);
                }
                let (mut a, mut b, mut c) = (0.0f32, 0.0f32, 0.0f32);
                ffi::gp_widget_get_range(w, &mut a, &mut b, &mut c);
                node.range = (a, b, c);
            }
            WidgetKind::Toggle | WidgetKind::Date => {
                let mut i: c_int = 0;
                if ffi::gp_widget_get_value(w, &mut i as *mut _ as *mut c_void) >= 0 {
                    node.value = Value::Int(i);
                }
            }
            WidgetKind::Button => {}
        }
        node
    }
}

unsafe fn write_widget(w: *mut ffi::CameraWidget, value: &Value) -> Result<()> {
    unsafe {
        let r = match widget_kind(w) {
            WidgetKind::Text | WidgetKind::Radio | WidgetKind::Menu => {
                let s = cstr(&value.as_text());
                ffi::gp_widget_set_value(w, s.as_ptr() as *const c_void)
            }
            WidgetKind::Range => {
                let f: f32 = match value {
                    Value::Float(f) => *f,
                    Value::Int(i) => *i as f32,
                    Value::Text(s) => s.trim().parse().map_err(|_| Error::other("not a number"))?,
                    Value::None => return Err(Error::other("no value")),
                };
                ffi::gp_widget_set_value(w, &f as *const f32 as *const c_void)
            }
            WidgetKind::Toggle | WidgetKind::Date => {
                let i: c_int = match value {
                    Value::Int(i) => *i,
                    Value::Float(f) => *f as c_int,
                    Value::Text(s) => s.trim().parse().map_err(|_| Error::other("not a number"))?,
                    Value::None => return Err(Error::other("no value")),
                };
                ffi::gp_widget_set_value(w, &i as *const c_int as *const c_void)
            }
            _ => return Err(Error::other("widget is not settable")),
        };
        check(r).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autodetect_runs() {
        // No camera attached in CI: must succeed with a (possibly empty) list.
        let list = autodetect().expect("autodetect");
        println!("detected: {list:?}");
    }

    #[test]
    fn ptpip_port_and_abilities_resolve() {
        // Unroutable TEST-NET address: abilities + port lookup must succeed,
        // only the network init may fail.
        match Camera::open(Some("PTP/IP Camera"), Some("ptpip:192.0.2.1")) {
            Ok(_) => {}
            Err(e) => {
                println!("init failed as expected: {e}");
                assert!(e.code != -105, "model lookup failed: {e}");
                assert!(e.code != -5, "port lookup failed: {e}");
            }
        }
    }
}
