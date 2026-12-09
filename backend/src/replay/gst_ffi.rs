#![cfg(target_os = "linux")]

use super::ring::CompressedPacket;
use libloading::Library;
use std::{
    ffi::{CStr, CString, c_char, c_int, c_uint, c_void},
    ptr,
    sync::OnceLock,
};

pub const GST_CLOCK_TIME_NONE: u64 = u64::MAX;
pub const GST_BUFFER_FLAG_HEADER: u32 = 0x400;
pub const GST_BUFFER_FLAG_DELTA_UNIT: u32 = 0x2000;
pub const GST_MAP_READ: u32 = 0x1;

pub const GST_STATE_NULL: c_int = 1;
pub const GST_STATE_PLAYING: c_int = 4;

pub const GST_MESSAGE_EOS: c_uint = 0x1;
pub const GST_MESSAGE_ERROR: c_uint = 0x2;

#[repr(C)]
struct GError {
    domain: u32,
    code: c_int,
    message: *const c_char,
}

#[repr(C)]
struct GstBufferLayout {
    mini_object_pad0: [u8; 16],
    flags: u32,
    mini_object_pad1: [u8; 44],
    pool: usize,
    pts: u64,
    dts: u64,
    duration: u64,
    offset: u64,
    offset_end: u64,
}

#[repr(C)]
struct GstMessageLayout {
    mini_object: [u8; 64],
    msg_type: c_uint,
}

#[repr(C)]
struct GstMapInfo {
    memory: usize,
    flags: u32,
    _pad: u32,
    data: *mut u8,
    size: usize,
    maxsize: usize,
    user_data: [usize; 4],
    _gst_reserved: [usize; 4],
}

impl Default for GstMapInfo {
    fn default() -> Self {
        Self {
            memory: 0,
            flags: 0,
            _pad: 0,
            data: ptr::null_mut(),
            size: 0,
            maxsize: 0,
            user_data: [0; 4],
            _gst_reserved: [0; 4],
        }
    }
}

pub enum BusEvent {
    None,
    Eos,
    Error(String),
}

pub struct PulledSample {
    pub packet: CompressedPacket,
    pub caps: Option<String>,
}

type GstInitCheck = unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char, *mut *mut GError) -> c_int;
type GstVersion = unsafe extern "C" fn(*mut c_uint, *mut c_uint, *mut c_uint, *mut c_uint);
type GstElementFactoryFind = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type GstParseLaunch = unsafe extern "C" fn(*const c_char, *mut *mut GError) -> *mut c_void;
type GstBinGetByName = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void;
type GstElementSetState = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type GstElementGetBus = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type GstBusTimedPopFiltered = unsafe extern "C" fn(*mut c_void, u64, c_uint) -> *mut c_void;
type GstMessageParseError = unsafe extern "C" fn(*mut c_void, *mut *mut GError, *mut *mut c_char);
type GstObjectUnref = unsafe extern "C" fn(*mut c_void);
type GstMiniObjectUnref = unsafe extern "C" fn(*mut c_void);
type GstSampleGetBuffer = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type GstSampleGetCaps = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type GstCapsToString = unsafe extern "C" fn(*const c_void) -> *mut c_char;
type GstCapsFromString = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type GstBufferNewAllocate = unsafe extern "C" fn(*mut c_void, usize, *mut c_void) -> *mut c_void;
type GstBufferFill = unsafe extern "C" fn(*mut c_void, usize, *const c_void, usize) -> usize;
type GstBufferMap = unsafe extern "C" fn(*mut c_void, *mut GstMapInfo, u32) -> c_int;
type GstBufferUnmap = unsafe extern "C" fn(*mut c_void, *mut GstMapInfo);
type GstAppSinkTryPullSample = unsafe extern "C" fn(*mut c_void, u64) -> *mut c_void;
type GstAppSinkIsEos = unsafe extern "C" fn(*mut c_void) -> c_int;
type GstAppSrcSetCaps = unsafe extern "C" fn(*mut c_void, *const c_void);
type GstAppSrcPushBuffer = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
type GstAppSrcEndOfStream = unsafe extern "C" fn(*mut c_void) -> c_int;
type GFree = unsafe extern "C" fn(*mut c_void);
type GErrorFree = unsafe extern "C" fn(*mut GError);

pub struct GstLib {
    _gst: Library,
    _gst_app: Library,
    _glib: Library,
    gst_version: GstVersion,
    gst_element_factory_find: GstElementFactoryFind,
    gst_parse_launch: GstParseLaunch,
    gst_bin_get_by_name: GstBinGetByName,
    gst_element_set_state: GstElementSetState,
    gst_element_get_bus: GstElementGetBus,
    gst_bus_timed_pop_filtered: GstBusTimedPopFiltered,
    gst_message_parse_error: GstMessageParseError,
    gst_object_unref: GstObjectUnref,
    gst_mini_object_unref: GstMiniObjectUnref,
    gst_sample_get_buffer: GstSampleGetBuffer,
    gst_sample_get_caps: GstSampleGetCaps,
    gst_caps_to_string: GstCapsToString,
    gst_caps_from_string: GstCapsFromString,
    gst_buffer_new_allocate: GstBufferNewAllocate,
    gst_buffer_fill: GstBufferFill,
    gst_buffer_map: GstBufferMap,
    gst_buffer_unmap: GstBufferUnmap,
    gst_app_sink_try_pull_sample: GstAppSinkTryPullSample,
    gst_app_sink_is_eos: GstAppSinkIsEos,
    gst_app_src_set_caps: GstAppSrcSetCaps,
    gst_app_src_push_buffer: GstAppSrcPushBuffer,
    gst_app_src_end_of_stream: GstAppSrcEndOfStream,
    g_free: GFree,
    g_error_free: GErrorFree,
}

unsafe impl Send for GstLib {}
unsafe impl Sync for GstLib {}

static GST: OnceLock<Result<GstLib, String>> = OnceLock::new();

impl GstLib {
    pub fn get() -> Result<&'static Self, String> {
        GST.get_or_init(Self::load).as_ref().map_err(Clone::clone)
    }

    fn load() -> Result<Self, String> {
        unsafe {
            let gst = Library::new("libgstreamer-1.0.so.0")
                .map_err(|e| format!("libgstreamer-1.0.so.0 not available: {e}"))?;
            let gst_app = Library::new("libgstapp-1.0.so.0")
                .map_err(|e| format!("libgstapp-1.0.so.0 not available: {e}"))?;
            let glib = Library::new("libglib-2.0.so.0")
                .map_err(|e| format!("libglib-2.0.so.0 not available: {e}"))?;

            let gst_init_check: GstInitCheck = *gst
                .get(b"gst_init_check\0")
                .map_err(|e| e.to_string())?;
            let g_error_free: GErrorFree = *glib
                .get(b"g_error_free\0")
                .map_err(|e| e.to_string())?;

            let mut err: *mut GError = ptr::null_mut();
            let ok = gst_init_check(ptr::null_mut(), ptr::null_mut(), &mut err);
            if ok == 0 {
                let msg = take_gerror(err, g_error_free);
                return Err(format!("GStreamer initialization failed: {msg}"));
            }

            macro_rules! sym {
                ($lib:expr, $name:literal) => {
                    *$lib.get(concat!($name, "\0").as_bytes()).map_err(|e| e.to_string())?
                };
            }

            let gst_version = sym!(gst, "gst_version");
            let gst_element_factory_find = sym!(gst, "gst_element_factory_find");
            let gst_parse_launch = sym!(gst, "gst_parse_launch");
            let gst_bin_get_by_name = sym!(gst, "gst_bin_get_by_name");
            let gst_element_set_state = sym!(gst, "gst_element_set_state");
            let gst_element_get_bus = sym!(gst, "gst_element_get_bus");
            let gst_bus_timed_pop_filtered = sym!(gst, "gst_bus_timed_pop_filtered");
            let gst_message_parse_error = sym!(gst, "gst_message_parse_error");
            let gst_object_unref = sym!(gst, "gst_object_unref");
            let gst_mini_object_unref = sym!(gst, "gst_mini_object_unref");
            let gst_sample_get_buffer = sym!(gst, "gst_sample_get_buffer");
            let gst_sample_get_caps = sym!(gst, "gst_sample_get_caps");
            let gst_caps_to_string = sym!(gst, "gst_caps_to_string");
            let gst_caps_from_string = sym!(gst, "gst_caps_from_string");
            let gst_buffer_new_allocate = sym!(gst, "gst_buffer_new_allocate");
            let gst_buffer_fill = sym!(gst, "gst_buffer_fill");
            let gst_buffer_map = sym!(gst, "gst_buffer_map");
            let gst_buffer_unmap = sym!(gst, "gst_buffer_unmap");
            let gst_app_sink_try_pull_sample = sym!(gst_app, "gst_app_sink_try_pull_sample");
            let gst_app_sink_is_eos = sym!(gst_app, "gst_app_sink_is_eos");
            let gst_app_src_set_caps = sym!(gst_app, "gst_app_src_set_caps");
            let gst_app_src_push_buffer = sym!(gst_app, "gst_app_src_push_buffer");
            let gst_app_src_end_of_stream = sym!(gst_app, "gst_app_src_end_of_stream");
            let g_free = sym!(glib, "g_free");

            Ok(Self {
                _gst: gst,
                _gst_app: gst_app,
                _glib: glib,
                gst_version,
                gst_element_factory_find,
                gst_parse_launch,
                gst_bin_get_by_name,
                gst_element_set_state,
                gst_element_get_bus,
                gst_bus_timed_pop_filtered,
                gst_message_parse_error,
                gst_object_unref,
                gst_mini_object_unref,
                gst_sample_get_buffer,
                gst_sample_get_caps,
                gst_caps_to_string,
                gst_caps_from_string,
                gst_buffer_new_allocate,
                gst_buffer_fill,
                gst_buffer_map,
                gst_buffer_unmap,
                gst_app_sink_try_pull_sample,
                gst_app_sink_is_eos,
                gst_app_src_set_caps,
                gst_app_src_push_buffer,
                gst_app_src_end_of_stream,
                g_free,
                g_error_free,
            })
        }
    }

    pub fn version(&self) -> (u32, u32, u32) {
        let (mut major, mut minor, mut micro, mut nano) = (0, 0, 0, 0);
        unsafe {
            (self.gst_version)(&mut major, &mut minor, &mut micro, &mut nano);
        }
        (major, minor, micro)
    }

    pub fn has_element(&self, name: &str) -> bool {
        let Ok(cname) = CString::new(name) else {
            return false;
        };
        unsafe {
            let factory = (self.gst_element_factory_find)(cname.as_ptr());
            if factory.is_null() {
                false
            } else {
                (self.gst_object_unref)(factory);
                true
            }
        }
    }

    pub fn parse_pipeline(&'static self, description: &str) -> Result<Pipeline, String> {
        let cdesc = CString::new(description).map_err(|_| "Pipeline description contains NUL")?;
        let mut err: *mut GError = ptr::null_mut();
        let raw = unsafe { (self.gst_parse_launch)(cdesc.as_ptr(), &mut err) };
        if !err.is_null() {
            let msg = unsafe { take_gerror(err, self.g_error_free) };
            if !raw.is_null() {
                unsafe { (self.gst_object_unref)(raw) };
            }
            return Err(format!("GStreamer pipeline error: {msg}"));
        }
        if raw.is_null() {
            return Err("GStreamer failed to construct pipeline".into());
        }
        Ok(Pipeline { lib: self, raw })
    }
}

unsafe fn take_gerror(err: *mut GError, free: GErrorFree) -> String {
    if err.is_null() {
        return "unknown error".into();
    }
    let msg = unsafe {
        let msg_ptr = (*err).message;
        if msg_ptr.is_null() {
            "unknown error".into()
        } else {
            CStr::from_ptr(msg_ptr).to_string_lossy().into_owned()
        }
    };
    unsafe { free(err) };
    msg
}

pub struct Pipeline {
    lib: &'static GstLib,
    raw: *mut c_void,
}

unsafe impl Send for Pipeline {}
unsafe impl Sync for Pipeline {}

impl Pipeline {
    pub fn by_name(&self, name: &str) -> Option<Element> {
        let cname = CString::new(name).ok()?;
        let raw = unsafe { (self.lib.gst_bin_get_by_name)(self.raw, cname.as_ptr()) };
        (!raw.is_null()).then_some(Element { lib: self.lib, raw })
    }

    pub fn set_state(&self, state: c_int) -> c_int {
        unsafe { (self.lib.gst_element_set_state)(self.raw, state) }
    }

    pub fn poll_bus(&self, timeout_ns: u64) -> BusEvent {
        unsafe {
            let bus = (self.lib.gst_element_get_bus)(self.raw);
            if bus.is_null() {
                return BusEvent::None;
            }
            let msg = (self.lib.gst_bus_timed_pop_filtered)(
                bus,
                timeout_ns,
                GST_MESSAGE_EOS | GST_MESSAGE_ERROR,
            );
            (self.lib.gst_object_unref)(bus);
            if msg.is_null() {
                return BusEvent::None;
            }
            let msg_type = (*(msg as *const GstMessageLayout)).msg_type;
            let event = if (msg_type & GST_MESSAGE_EOS) != 0 {
                BusEvent::Eos
            } else if (msg_type & GST_MESSAGE_ERROR) != 0 {
                let mut err: *mut GError = ptr::null_mut();
                let mut debug: *mut c_char = ptr::null_mut();
                (self.lib.gst_message_parse_error)(msg, &mut err, &mut debug);
                let text = take_gerror(err, self.lib.g_error_free);
                if !debug.is_null() {
                    (self.lib.g_free)(debug as *mut c_void);
                }
                BusEvent::Error(text)
            } else {
                BusEvent::None
            };
            (self.lib.gst_mini_object_unref)(msg);
            event
        }
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        unsafe {
            (self.lib.gst_element_set_state)(self.raw, GST_STATE_NULL);
            (self.lib.gst_object_unref)(self.raw);
        }
    }
}

pub struct Element {
    lib: &'static GstLib,
    raw: *mut c_void,
}

unsafe impl Send for Element {}
unsafe impl Sync for Element {}

impl Element {
    pub fn is_eos(&self) -> bool {
        unsafe { (self.lib.gst_app_sink_is_eos)(self.raw) != 0 }
    }

    pub fn try_pull_sample(&self, timeout_ns: u64) -> Option<PulledSample> {
        unsafe {
            let sample = (self.lib.gst_app_sink_try_pull_sample)(self.raw, timeout_ns);
            if sample.is_null() {
                return None;
            }
            let buf = (self.lib.gst_sample_get_buffer)(sample);
            if buf.is_null() {
                (self.lib.gst_mini_object_unref)(sample);
                return None;
            }

            let caps_ptr = (self.lib.gst_sample_get_caps)(sample);
            let caps = if !caps_ptr.is_null() {
                let s = (self.lib.gst_caps_to_string)(caps_ptr);
                if !s.is_null() {
                    let owned = CStr::from_ptr(s).to_string_lossy().into_owned();
                    (self.lib.g_free)(s as *mut c_void);
                    Some(owned)
                } else {
                    None
                }
            } else {
                None
            };

            let layout = &*(buf as *const GstBufferLayout);
            let pts_ns = layout.pts;
            let dts_ns = layout.dts;
            let duration_ns = layout.duration;
            let flags = layout.flags;
            let keyframe = (flags & GST_BUFFER_FLAG_DELTA_UNIT) == 0;
            let header = (flags & GST_BUFFER_FLAG_HEADER) != 0;

            let mut map = GstMapInfo::default();
            let data = if (self.lib.gst_buffer_map)(buf, &mut map, GST_MAP_READ) != 0 {
                let bytes = if map.data.is_null() || map.size == 0 {
                    Vec::new()
                } else {
                    std::slice::from_raw_parts(map.data, map.size).to_vec()
                };
                (self.lib.gst_buffer_unmap)(buf, &mut map);
                bytes
            } else {
                Vec::new()
            };

            (self.lib.gst_mini_object_unref)(sample);
            Some(PulledSample {
                packet: CompressedPacket {
                    pts_ns,
                    dts_ns,
                    duration_ns,
                    keyframe,
                    header,
                    data,
                },
                caps,
            })
        }
    }

    pub fn set_appsrc_caps(&self, caps_str: &str) -> Result<(), String> {
        let ccaps = CString::new(caps_str).map_err(|_| "Invalid caps string")?;
        unsafe {
            let caps = (self.lib.gst_caps_from_string)(ccaps.as_ptr());
            if caps.is_null() {
                return Err(format!("Could not parse GStreamer caps: {caps_str}"));
            }
            (self.lib.gst_app_src_set_caps)(self.raw, caps);
            (self.lib.gst_mini_object_unref)(caps);
        }
        Ok(())
    }

    pub fn push_appsrc_packet(&self, pkt: &CompressedPacket) -> Result<(), String> {
        unsafe {
            let buf = (self.lib.gst_buffer_new_allocate)(
                ptr::null_mut(),
                pkt.data.len(),
                ptr::null_mut(),
            );
            if buf.is_null() {
                return Err("Could not allocate GStreamer buffer".into());
            }
            if !pkt.data.is_empty() {
                (self.lib.gst_buffer_fill)(
                    buf,
                    0,
                    pkt.data.as_ptr() as *const c_void,
                    pkt.data.len(),
                );
            }
            let layout = &mut *(buf as *mut GstBufferLayout);
            layout.pts = pkt.pts_ns;
            layout.dts = pkt.dts_ns;
            layout.duration = pkt.duration_ns;
            if !pkt.keyframe {
                layout.flags |= GST_BUFFER_FLAG_DELTA_UNIT;
            }
            if pkt.header {
                layout.flags |= GST_BUFFER_FLAG_HEADER;
            }
            let flow = (self.lib.gst_app_src_push_buffer)(self.raw, buf);
            if flow != 0 {
                return Err(format!("appsrc push_buffer returned flow {flow}"));
            }
        }
        Ok(())
    }

    pub fn end_of_stream(&self) -> Result<(), String> {
        let flow = unsafe { (self.lib.gst_app_src_end_of_stream)(self.raw) };
        if flow != 0 {
            return Err(format!("appsrc end_of_stream returned flow {flow}"));
        }
        Ok(())
    }
}

impl Drop for Element {
    fn drop(&mut self) {
        unsafe {
            (self.lib.gst_object_unref)(self.raw);
        }
    }
}
