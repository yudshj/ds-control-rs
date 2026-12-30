//! Rust side of the C shim (`src/shim.c`) plus the shared-region and Darwin notify bindings.
//!
//! XPC event handlers are Objective-C blocks in C; XPC objects are opaque pointers owned through
//! `ds_xpc_retain` / `ds_xpc_release`. Keys are passed as NUL-terminated C strings and copied
//! into Rust strings as soon as they are read, so no borrowed XPC pointer outlives its message.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

pub type XpcObject = *mut c_void;
pub type XpcConnection = *mut c_void;
pub type XpcHandler =
    extern "C" fn(ctx: *mut c_void, connection: *mut c_void, kind: c_int, event: *mut c_void);

pub const EVT_CONNECTION: c_int = 1;
pub const EVT_DICTIONARY: c_int = 2;
pub const EVT_ERROR: c_int = 3;
pub const EVT_ERROR_INVALID: c_int = 4;
#[allow(dead_code)]
pub const EVT_OTHER: c_int = 5;

const LOG_ERROR: c_int = 1;
const LOG_DEFAULT: c_int = 0;

extern "C" {
    // shim.c
    fn ds_audiod_log(is_error: c_int, message: *const c_char);
    fn ds_audiod_mach_service_name() -> *const c_char;
    fn ds_dispatch_queue_create(label: *const c_char) -> *mut c_void;
    fn ds_xpc_listener_create(
        queue: *mut c_void,
        handler: XpcHandler,
        ctx: *mut c_void,
    ) -> XpcConnection;
    fn ds_xpc_accept(
        connection: XpcConnection,
        queue: *mut c_void,
        handler: XpcHandler,
        ctx: *mut c_void,
    );
    fn ds_xpc_retain(object: *mut c_void);
    fn ds_xpc_release(object: *mut c_void);
    fn ds_xpc_cancel(connection: XpcConnection);
    fn ds_xpc_connection_euid(connection: XpcConnection) -> libc::uid_t;
    fn ds_xpc_connection_pid(connection: XpcConnection) -> libc::pid_t;
    fn ds_xpc_dictionary_create() -> *mut c_void;
    fn ds_xpc_reply_create(request: *mut c_void) -> *mut c_void;
    fn ds_xpc_dict_set_bool(dict: *mut c_void, key: *const c_char, value: bool);
    fn ds_xpc_dict_set_int64(dict: *mut c_void, key: *const c_char, value: i64);
    fn ds_xpc_dict_set_string(dict: *mut c_void, key: *const c_char, value: *const c_char);
    fn ds_xpc_dict_set_shmem(
        dict: *mut c_void,
        key: *const c_char,
        region: *mut c_void,
        size: usize,
    ) -> bool;
    fn ds_xpc_dict_get_string(dict: *mut c_void, key: *const c_char) -> *const c_char;
    fn ds_xpc_dict_get_bool(dict: *mut c_void, key: *const c_char) -> bool;
    fn ds_xpc_dict_get_int64(dict: *mut c_void, key: *const c_char) -> i64;
    fn ds_xpc_send(connection: XpcConnection, message: *mut c_void);
    fn ds_plist_read_string(
        path: *const c_char,
        key: *const c_char,
        out: *mut c_char,
        out_size: usize,
    ) -> c_int;
    fn ds_sec_self_leaf_sha1(out_hex: *mut c_char) -> c_int;
    fn ds_sec_check_peer(
        connection: XpcConnection,
        identifier: *const c_char,
        leaf_sha1_hex: *const c_char,
        reason: *mut c_char,
        reason_size: usize,
    ) -> c_int;
    fn ds_sec_check_static_path(
        path: *const c_char,
        identifier: *const c_char,
        leaf_sha1_hex: *const c_char,
        reason: *mut c_char,
        reason_size: usize,
    ) -> c_int;
    fn ds_xpc_connection_path(
        connection: XpcConnection,
        out: *mut c_char,
        out_size: usize,
    ) -> c_int;

    // Drivers/BluetoothAudio/shared (compiled into the same static library)
    pub fn ds5_shm_size() -> usize;
    pub fn ds5_shm_format(mem: *mut c_void, size: usize) -> bool;
    pub fn ds5_shm_check(mem: *const c_void, size: usize) -> bool;
}

// MARK: - Logging

fn c_string_lossy(text: &str) -> CString {
    // os_log takes a plain C string; an interior NUL can only come from a malformed peer value.
    CString::new(text.replace('\0', " "))
        .unwrap_or_else(|_| CString::new("(invalid log text)").unwrap())
}

pub fn log_info(message: &str) {
    let c = c_string_lossy(message);
    unsafe { ds_audiod_log(LOG_DEFAULT, c.as_ptr()) };
}

pub fn log_error(message: &str) {
    let c = c_string_lossy(message);
    unsafe { ds_audiod_log(LOG_ERROR, c.as_ptr()) };
}

/// The Mach service name from `DS5_HELPER_MACH_SERVICE`; checked against our Rust constant at start.
pub fn mach_service_from_header() -> String {
    unsafe {
        let ptr = ds_audiod_mach_service_name();
        if ptr.is_null() {
            String::new()
        } else {
            CStr::from_ptr(ptr).to_string_lossy().into_owned()
        }
    }
}

// MARK: - Dispatch and XPC

pub fn queue_create(label: &str) -> *mut c_void {
    let c = c_string_lossy(label);
    unsafe { ds_dispatch_queue_create(c.as_ptr()) }
}

pub fn listener_create(queue: *mut c_void, handler: XpcHandler, ctx: *mut c_void) -> XpcConnection {
    unsafe { ds_xpc_listener_create(queue, handler, ctx) }
}

pub fn accept(
    connection: XpcConnection,
    queue: *mut c_void,
    handler: XpcHandler,
    ctx: *mut c_void,
) {
    unsafe { ds_xpc_accept(connection, queue, handler, ctx) };
}

pub fn retain(object: XpcObject) {
    unsafe { ds_xpc_retain(object) };
}

pub fn release(object: XpcObject) {
    unsafe { ds_xpc_release(object) };
}

pub fn cancel(connection: XpcConnection) {
    unsafe { ds_xpc_cancel(connection) };
}

pub fn connection_euid(connection: XpcConnection) -> libc::uid_t {
    unsafe { ds_xpc_connection_euid(connection) }
}

pub fn connection_pid(connection: XpcConnection) -> libc::pid_t {
    unsafe { ds_xpc_connection_pid(connection) }
}

pub fn dictionary_create() -> XpcObject {
    unsafe { ds_xpc_dictionary_create() }
}

pub fn reply_create(request: XpcObject) -> Option<XpcObject> {
    let reply = unsafe { ds_xpc_reply_create(request) };
    if reply.is_null() {
        None
    } else {
        Some(reply)
    }
}

pub fn dict_set_bool(dict: XpcObject, key: &CStr, value: bool) {
    unsafe { ds_xpc_dict_set_bool(dict, key.as_ptr(), value) };
}

pub fn dict_set_int64(dict: XpcObject, key: &CStr, value: i64) {
    unsafe { ds_xpc_dict_set_int64(dict, key.as_ptr(), value) };
}

pub fn dict_set_string(dict: XpcObject, key: &CStr, value: &str) {
    let c = c_string_lossy(value);
    unsafe { ds_xpc_dict_set_string(dict, key.as_ptr(), c.as_ptr()) };
}

pub fn dict_set_shmem(dict: XpcObject, key: &CStr, region: *mut c_void, size: usize) -> bool {
    unsafe { ds_xpc_dict_set_shmem(dict, key.as_ptr(), region, size) }
}

pub fn dict_get_string(dict: XpcObject, key: &CStr) -> Option<String> {
    unsafe {
        let ptr = ds_xpc_dict_get_string(dict, key.as_ptr());
        if ptr.is_null() {
            None
        } else {
            Some(CStr::from_ptr(ptr).to_string_lossy().into_owned())
        }
    }
}

pub fn dict_get_bool(dict: XpcObject, key: &CStr) -> bool {
    unsafe { ds_xpc_dict_get_bool(dict, key.as_ptr()) }
}

#[allow(dead_code)]
pub fn dict_get_int64(dict: XpcObject, key: &CStr) -> i64 {
    unsafe { ds_xpc_dict_get_int64(dict, key.as_ptr()) }
}

pub fn send(connection: XpcConnection, message: XpcObject) {
    unsafe { ds_xpc_send(connection, message) };
}

// MARK: - Plists

pub fn plist_read_string(path: &Path, key: &str) -> Option<String> {
    let path_c = CString::new(path.as_os_str().as_bytes()).ok()?;
    let key_c = CString::new(key).ok()?;
    let mut buffer = [0 as c_char; 1024];
    let status = unsafe {
        ds_plist_read_string(
            path_c.as_ptr(),
            key_c.as_ptr(),
            buffer.as_mut_ptr(),
            buffer.len(),
        )
    };
    if status != 0 {
        return None;
    }
    let text = unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_string_lossy();
    if text.is_empty() {
        None
    } else {
        Some(text.into_owned())
    }
}

// MARK: - Code signing

pub fn self_leaf_sha1() -> Option<String> {
    let mut buffer = [0 as c_char; 41];
    let status = unsafe { ds_sec_self_leaf_sha1(buffer.as_mut_ptr()) };
    match status {
        0 => {
            let text = unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_string_lossy();
            if text.is_empty() {
                None
            } else {
                Some(text.into_owned())
            }
        }
        _ => None,
    }
}

pub fn check_peer(
    connection: XpcConnection,
    identifier: &str,
    leaf_sha1: Option<&str>,
) -> Result<(), String> {
    let identifier_c = CString::new(identifier).map_err(|_| "invalid identifier".to_string())?;
    let leaf_c = leaf_sha1.and_then(|leaf| CString::new(leaf).ok());
    let leaf_ptr = leaf_c.as_ref().map_or(ptr::null(), |c| c.as_ptr());
    let mut reason = [0 as c_char; 256];
    let status = unsafe {
        ds_sec_check_peer(
            connection,
            identifier_c.as_ptr(),
            leaf_ptr,
            reason.as_mut_ptr(),
            reason.len(),
        )
    };
    if status == 0 {
        Ok(())
    } else {
        let text = unsafe { CStr::from_ptr(reason.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        Err(if text.is_empty() {
            format!("code signing check failed ({status})")
        } else {
            text
        })
    }
}

pub fn check_static_path(
    path: &Path,
    identifier: Option<&str>,
    leaf_sha1: Option<&str>,
) -> Result<(), String> {
    let path_c =
        CString::new(path.as_os_str().as_bytes()).map_err(|_| "invalid path".to_string())?;
    let identifier_c = match identifier {
        Some(value) => Some(CString::new(value).map_err(|_| "invalid identifier".to_string())?),
        None => None,
    };
    let leaf_c = match leaf_sha1 {
        Some(value) => {
            Some(CString::new(value).map_err(|_| "invalid certificate hash".to_string())?)
        }
        None => None,
    };
    let mut reason = [0 as c_char; 256];
    let status = unsafe {
        ds_sec_check_static_path(
            path_c.as_ptr(),
            identifier_c.as_ref().map_or(ptr::null(), |c| c.as_ptr()),
            leaf_c.as_ref().map_or(ptr::null(), |c| c.as_ptr()),
            reason.as_mut_ptr(),
            reason.len(),
        )
    };
    if status == 0 {
        Ok(())
    } else {
        let text = unsafe { CStr::from_ptr(reason.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        Err(if text.is_empty() {
            format!("static code signature check failed ({status})")
        } else {
            text
        })
    }
}

/// Executable path of a peer, from its XPC audit token (used only by the ad-hoc dev fallback).
pub fn connection_path(connection: XpcConnection) -> Option<String> {
    let mut buffer = [0 as c_char; 4096];
    let status = unsafe { ds_xpc_connection_path(connection, buffer.as_mut_ptr(), buffer.len()) };
    if status != 0 {
        return None;
    }
    let text = unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_string_lossy();
    if text.is_empty() {
        None
    } else {
        Some(text.into_owned())
    }
}

// MARK: - Shared audio region

/// Allocate the page-aligned shared region the helper owns and format it with `ds5_shm_format`.
/// The region intentionally stays mapped for the lifetime of the process; both peers map it from
/// the `xpc_shmem` object handed out in replies.
pub fn allocate_shared_region() -> Result<(usize, usize), String> {
    let size = unsafe { ds5_shm_size() };
    if size == 0 {
        return Err("ds5_shm_size() returned 0".to_string());
    }
    unsafe {
        let memory = libc::mmap(
            ptr::null_mut(),
            size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_ANON | libc::MAP_SHARED,
            -1,
            0,
        );
        if memory == libc::MAP_FAILED {
            return Err(format!(
                "mmap({size}) failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        if !ds5_shm_format(memory, size) {
            libc::munmap(memory, size);
            return Err("ds5_shm_format rejected the shared region".to_string());
        }
        if !ds5_shm_check(memory as *const c_void, size) {
            libc::munmap(memory, size);
            return Err("ds5_shm_check failed after formatting".to_string());
        }
        Ok((memory as usize, size))
    }
}
