//! Minimal hand-written bindings to the stable libgphoto2 2.5.x C API.
//! Only the functions PortalFrame needs are declared here.
#![allow(non_camel_case_types, dead_code)]

use std::os::raw::{c_char, c_float, c_int, c_ulong, c_void};

#[repr(C)]
pub struct GPContext {
    _p: [u8; 0],
}
#[repr(C)]
pub struct Camera {
    _p: [u8; 0],
}
#[repr(C)]
pub struct CameraFile {
    _p: [u8; 0],
}
#[repr(C)]
pub struct CameraWidget {
    _p: [u8; 0],
}
#[repr(C)]
pub struct CameraList {
    _p: [u8; 0],
}
#[repr(C)]
pub struct CameraAbilitiesList {
    _p: [u8; 0],
}
#[repr(C)]
pub struct GPPortInfoList {
    _p: [u8; 0],
}
/// `GPPortInfo` is an opaque pointer typedef in libgphoto2 >= 2.5.
pub type GPPortInfo = *mut c_void;

#[repr(C)]
pub struct CameraFilePath {
    pub name: [c_char; 128],
    pub folder: [c_char; 1024],
}

/// Must match the C layout exactly: it is passed *by value* to gp_camera_set_abilities.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CameraAbilities {
    pub model: [c_char; 128],
    pub status: c_int,
    pub port: c_int,
    pub speed: [c_int; 64],
    pub operations: c_int,
    pub file_operations: c_int,
    pub folder_operations: c_int,
    pub usb_vendor: c_int,
    pub usb_product: c_int,
    pub usb_class: c_int,
    pub usb_subclass: c_int,
    pub usb_protocol: c_int,
    pub library: [c_char; 1024],
    pub id: [c_char; 1024],
    pub device_type: c_int,
    pub reserved: [c_int; 7],
}
const _: () = assert!(std::mem::size_of::<CameraAbilities>() == 2504);
const _: () = assert!(std::mem::size_of::<CameraFilePath>() == 1152);

pub const GP_OK: c_int = 0;
pub const GP_ERROR_NOT_SUPPORTED: c_int = -6;
pub const GP_ERROR_CAMERA_BUSY: c_int = -110;

pub const GP_CAPTURE_IMAGE: c_int = 0;
pub const GP_FILE_TYPE_NORMAL: c_int = 1;

pub const GP_EVENT_UNKNOWN: c_int = 0;
pub const GP_EVENT_TIMEOUT: c_int = 1;
pub const GP_EVENT_FILE_ADDED: c_int = 2;
pub const GP_EVENT_FOLDER_ADDED: c_int = 3;
pub const GP_EVENT_CAPTURE_COMPLETE: c_int = 4;
pub const GP_EVENT_FILE_CHANGED: c_int = 5;

pub const GP_WIDGET_WINDOW: c_int = 0;
pub const GP_WIDGET_SECTION: c_int = 1;
pub const GP_WIDGET_TEXT: c_int = 2;
pub const GP_WIDGET_RANGE: c_int = 3;
pub const GP_WIDGET_TOGGLE: c_int = 4;
pub const GP_WIDGET_RADIO: c_int = 5;
pub const GP_WIDGET_MENU: c_int = 6;
pub const GP_WIDGET_BUTTON: c_int = 7;
pub const GP_WIDGET_DATE: c_int = 8;

unsafe extern "C" {
    // Context
    pub fn gp_context_new() -> *mut GPContext;
    pub fn gp_context_unref(ctx: *mut GPContext);

    // Camera
    pub fn gp_camera_new(camera: *mut *mut Camera) -> c_int;
    pub fn gp_camera_init(camera: *mut Camera, ctx: *mut GPContext) -> c_int;
    pub fn gp_camera_exit(camera: *mut Camera, ctx: *mut GPContext) -> c_int;
    pub fn gp_camera_unref(camera: *mut Camera) -> c_int;
    pub fn gp_camera_set_abilities(camera: *mut Camera, abilities: CameraAbilities) -> c_int;
    pub fn gp_camera_set_port_info(camera: *mut Camera, info: GPPortInfo) -> c_int;
    pub fn gp_camera_autodetect(list: *mut CameraList, ctx: *mut GPContext) -> c_int;

    pub fn gp_camera_get_config(camera: *mut Camera, window: *mut *mut CameraWidget, ctx: *mut GPContext) -> c_int;
    pub fn gp_camera_set_config(camera: *mut Camera, window: *mut CameraWidget, ctx: *mut GPContext) -> c_int;
    pub fn gp_camera_get_single_config(
        camera: *mut Camera,
        name: *const c_char,
        widget: *mut *mut CameraWidget,
        ctx: *mut GPContext,
    ) -> c_int;
    pub fn gp_camera_set_single_config(
        camera: *mut Camera,
        name: *const c_char,
        widget: *mut CameraWidget,
        ctx: *mut GPContext,
    ) -> c_int;

    pub fn gp_camera_capture(camera: *mut Camera, kind: c_int, path: *mut CameraFilePath, ctx: *mut GPContext)
    -> c_int;
    pub fn gp_camera_capture_preview(camera: *mut Camera, file: *mut CameraFile, ctx: *mut GPContext) -> c_int;
    pub fn gp_camera_wait_for_event(
        camera: *mut Camera,
        timeout_ms: c_int,
        event_type: *mut c_int,
        event_data: *mut *mut c_void,
        ctx: *mut GPContext,
    ) -> c_int;
    pub fn gp_camera_file_get(
        camera: *mut Camera,
        folder: *const c_char,
        file: *const c_char,
        kind: c_int,
        camera_file: *mut CameraFile,
        ctx: *mut GPContext,
    ) -> c_int;
    pub fn gp_camera_file_delete(
        camera: *mut Camera,
        folder: *const c_char,
        file: *const c_char,
        ctx: *mut GPContext,
    ) -> c_int;

    // Files
    pub fn gp_file_new(file: *mut *mut CameraFile) -> c_int;
    pub fn gp_file_unref(file: *mut CameraFile) -> c_int;
    pub fn gp_file_get_data_and_size(file: *mut CameraFile, data: *mut *const c_char, size: *mut c_ulong) -> c_int;

    // Lists
    pub fn gp_list_new(list: *mut *mut CameraList) -> c_int;
    pub fn gp_list_free(list: *mut CameraList) -> c_int;
    pub fn gp_list_count(list: *mut CameraList) -> c_int;
    pub fn gp_list_get_name(list: *mut CameraList, index: c_int, name: *mut *const c_char) -> c_int;
    pub fn gp_list_get_value(list: *mut CameraList, index: c_int, value: *mut *const c_char) -> c_int;

    // Abilities
    pub fn gp_abilities_list_new(list: *mut *mut CameraAbilitiesList) -> c_int;
    pub fn gp_abilities_list_free(list: *mut CameraAbilitiesList) -> c_int;
    pub fn gp_abilities_list_load(list: *mut CameraAbilitiesList, ctx: *mut GPContext) -> c_int;
    pub fn gp_abilities_list_lookup_model(list: *mut CameraAbilitiesList, model: *const c_char) -> c_int;
    pub fn gp_abilities_list_get_abilities(
        list: *mut CameraAbilitiesList,
        index: c_int,
        abilities: *mut CameraAbilities,
    ) -> c_int;

    // Ports
    pub fn gp_port_info_list_new(list: *mut *mut GPPortInfoList) -> c_int;
    pub fn gp_port_info_list_free(list: *mut GPPortInfoList) -> c_int;
    pub fn gp_port_info_list_load(list: *mut GPPortInfoList) -> c_int;
    pub fn gp_port_info_list_lookup_path(list: *mut GPPortInfoList, path: *const c_char) -> c_int;
    pub fn gp_port_info_list_get_info(list: *mut GPPortInfoList, n: c_int, info: *mut GPPortInfo) -> c_int;

    // Widgets
    pub fn gp_widget_free(widget: *mut CameraWidget) -> c_int;
    pub fn gp_widget_count_children(widget: *mut CameraWidget) -> c_int;
    pub fn gp_widget_get_child(widget: *mut CameraWidget, n: c_int, child: *mut *mut CameraWidget) -> c_int;
    pub fn gp_widget_get_child_by_name(
        widget: *mut CameraWidget,
        name: *const c_char,
        child: *mut *mut CameraWidget,
    ) -> c_int;
    pub fn gp_widget_get_name(widget: *mut CameraWidget, name: *mut *const c_char) -> c_int;
    pub fn gp_widget_get_label(widget: *mut CameraWidget, label: *mut *const c_char) -> c_int;
    pub fn gp_widget_get_type(widget: *mut CameraWidget, kind: *mut c_int) -> c_int;
    pub fn gp_widget_get_readonly(widget: *mut CameraWidget, readonly: *mut c_int) -> c_int;
    pub fn gp_widget_get_value(widget: *mut CameraWidget, value: *mut c_void) -> c_int;
    pub fn gp_widget_set_value(widget: *mut CameraWidget, value: *const c_void) -> c_int;
    pub fn gp_widget_get_range(
        widget: *mut CameraWidget,
        min: *mut c_float,
        max: *mut c_float,
        increment: *mut c_float,
    ) -> c_int;
    pub fn gp_widget_count_choices(widget: *mut CameraWidget) -> c_int;
    pub fn gp_widget_get_choice(widget: *mut CameraWidget, n: c_int, choice: *mut *const c_char) -> c_int;

    // Misc
    pub fn gp_result_as_string(result: c_int) -> *const c_char;
}
