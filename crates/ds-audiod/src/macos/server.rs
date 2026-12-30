//! XPC listener, peer table and message relay.
//!
//! All XPC events arrive on one serial dispatch queue; the server state lives behind a `Mutex`
//! shared with the main thread (which watches for shutdown/build-mismatch exit). Callbacks only
//! do short work: look up a peer, consult `HelperState`, send/cancel XPC messages or update the
//! link rhythm. The wire contract is `ds5_shared.h`.
//!
//! Peers:
//!   * euid 0 or `_coreaudiod` → HAL plug-in;
//!   * any other euid → App, accepted only after `SecCodeCopyGuestWithAttributes` +
//!     `SecCodeCheckValidity` in `shim.c` (helper leaf certificate or Apple dev certificate) or,
//!     for an ad-hoc helper build, the signed bundle identifier or an executable inside `--app`.

use std::collections::HashMap;
use std::ffi::{c_int, c_void, CStr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::helper_state::{Effect, HelperState, Request, IO, OK};

use super::consts::*;
use super::ffi::{self, XpcConnection, XpcObject};
use super::install::{self, BinaryIdentity};
use super::link_rhythm::LinkRhythm;
use super::signing;

// ---- ds5_shared.h keys and op names -----------------------------------------------------------

const XPC_OP: &CStr = c"op";
const XPC_STATUS: &CStr = c"status";
const XPC_CONNECTED: &CStr = c"connected";
const XPC_SHM: &CStr = c"shm";
const XPC_BUILD: &CStr = c"build";
const XPC_FAST: &CStr = c"fast";
const XPC_STATE: &CStr = c"state";
const XPC_MIC: &CStr = c"mic";
const XPC_SPEAKER: &CStr = c"speaker";

const OP_HELLO: &str = "hello";
const OP_PRESENCE: &str = "presence";
const OP_LINK: &str = "link";
const OP_CAPTURE: &str = "capture";
const OP_LEASE: &str = "lease";

const BUILD_MISMATCH_EXIT_DELAY: Duration = Duration::from_millis(200);

static SHUTDOWN: AtomicBool = AtomicBool::new(false);
static EXIT_CODE: AtomicI32 = AtomicI32::new(0);

pub fn request_shutdown() {
    SHUTDOWN.store(true, Ordering::SeqCst);
}

pub fn shutdown_requested() -> bool {
    SHUTDOWN.load(Ordering::SeqCst)
}

pub fn exit_code() -> i32 {
    EXIT_CODE.load(Ordering::SeqCst)
}

#[derive(Clone, Copy)]
struct Peer {
    id: i32,
    plugin: bool,
}

pub struct Server {
    state: HelperState,
    peers: HashMap<usize, Peer>,
    id_to_conn: HashMap<i32, usize>,
    next_peer_id: i32,
    region_addr: usize,
    region_len: usize,
    build: String,
    app_bundle: PathBuf,
    rhythm: LinkRhythm,
    launched_identity: Option<BinaryIdentity>,
    plugin_uid: Option<libc::uid_t>,
    queue_addr: usize,
    exit_at: Option<Instant>,
}

impl Server {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        region_addr: usize,
        region_len: usize,
        build: String,
        app_bundle: PathBuf,
        rhythm: LinkRhythm,
        launched_identity: Option<BinaryIdentity>,
        plugin_uid: Option<libc::uid_t>,
        queue_addr: usize,
    ) -> Self {
        Self {
            state: HelperState::new(),
            peers: HashMap::new(),
            id_to_conn: HashMap::new(),
            next_peer_id: 0,
            region_addr,
            region_len,
            build,
            app_bundle,
            rhythm,
            launched_identity,
            plugin_uid,
            queue_addr,
            exit_at: None,
        }
    }

    pub fn wants_exit(&self) -> bool {
        matches!(self.exit_at, Some(deadline) if Instant::now() >= deadline)
    }

    pub fn restore_rhythm(&mut self) {
        self.rhythm.restore();
    }

    fn schedule_exit(&mut self, delay: Duration) {
        self.exit_at = Some(Instant::now() + delay);
    }

    /// Upstream notices that the App replaced the helper on disk; launchd then restarts it.
    fn binary_replaced(&self) -> bool {
        match self.launched_identity {
            Some(initial) => install::current_binary_identity() != Some(initial),
            None => true,
        }
    }
}

fn with_server<T>(ctx: *mut c_void, body: impl FnOnce(&mut Server) -> T) -> T {
    // The pointer is an `Arc<Mutex<Server>>` leaked for the process lifetime by `start_listener`.
    let server_mutex = unsafe { &*(ctx as *const Mutex<Server>) };
    let mut guard = server_mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    body(&mut guard)
}

/// Accept only the App signed like this helper (same leaf certificate and identifier), and in an
/// ad-hoc development build only an App/executable inside the configured bundle. Authentication
/// uses the XPC connection's audit token, never its PID.
fn authorize_normal_peer(server: &Server, connection: XpcConnection) -> Result<(), String> {
    match signing::check_peer(connection, APP_BUNDLE_ID) {
        Ok(()) => Ok(()),
        Err(reason) => {
            if signing::helper_is_signed() {
                return Err(reason);
            }
            // Ad-hoc helper: there is no certificate to pin. Accept only a peer executable inside
            // the App bundle the daemon was started for; resolve the path from the audit token.
            let Some(path) = ffi::connection_path(connection) else {
                return Err(format!(
                    "{reason}; cannot resolve the peer executable path from its audit token"
                ));
            };
            let app = std::fs::canonicalize(&server.app_bundle)
                .unwrap_or_else(|_| server.app_bundle.clone());
            let exe_path = std::fs::canonicalize(&path).unwrap_or_else(|_| PathBuf::from(&path));
            if exe_path.starts_with(&app) {
                ffi::log_info(&format!(
                    "ad-hoc helper accepted peer {} inside {}",
                    exe_path.display(),
                    app.display()
                ));
                Ok(())
            } else {
                Err(format!(
                    "{reason}; peer executable {} is outside {}",
                    exe_path.display(),
                    app.display()
                ))
            }
        }
    }
}

extern "C" fn on_listener_event(
    ctx: *mut c_void,
    _connection: *mut c_void,
    kind: c_int,
    event: *mut c_void,
) {
    match kind {
        ffi::EVT_CONNECTION => accept_peer(ctx, event),
        ffi::EVT_ERROR_INVALID | ffi::EVT_ERROR => {
            ffi::log_error(
                "XPC listener is invalid; launchd must start this helper for its MachServices entry",
            );
            EXIT_CODE.store(1, Ordering::SeqCst);
            request_shutdown();
        }
        _ => {}
    }
}

extern "C" fn on_peer_event(
    ctx: *mut c_void,
    connection: *mut c_void,
    kind: c_int,
    event: *mut c_void,
) {
    if connection.is_null() {
        return;
    }
    if kind == ffi::EVT_DICTIONARY {
        handle_message(ctx, connection as usize, event);
    } else if kind == ffi::EVT_ERROR || kind == ffi::EVT_ERROR_INVALID {
        peer_gone(ctx, connection as usize);
    }
}

fn accept_peer(ctx: *mut c_void, connection: XpcConnection) {
    if connection.is_null() {
        return;
    }
    let euid = ffi::connection_euid(connection);
    let pid = ffi::connection_pid(connection);
    with_server(ctx, |server| {
        let is_plugin = euid == 0 || server.plugin_uid == Some(euid);
        if !is_plugin {
            if let Err(reason) = authorize_normal_peer(server, connection) {
                ffi::log_error(&format!(
                    "rejected XPC connection pid {pid} euid {euid}: {reason}"
                ));
                ffi::cancel(connection);
                return;
            }
        }
        let conn_addr = connection as usize;
        if server.peers.contains_key(&conn_addr) {
            ffi::cancel(connection);
            return;
        }
        server.next_peer_id = server.next_peer_id.wrapping_add(1);
        if server.next_peer_id <= 0 {
            server.next_peer_id = 1;
        }
        let id = server.next_peer_id;
        ffi::retain(connection as XpcObject);
        server.peers.insert(
            conn_addr,
            Peer {
                id,
                plugin: is_plugin,
            },
        );
        server.id_to_conn.insert(id, conn_addr);
        let queue = server.queue_addr as *mut c_void;
        ffi::log_info(&format!(
            "{} connected: pid {pid} euid {euid} peer {id}",
            if is_plugin { "HAL plug-in" } else { "App" }
        ));
        ffi::accept(connection, queue, on_peer_event, ctx);
    });
}

fn peer_gone(ctx: *mut c_void, conn_addr: usize) {
    with_server(ctx, |server| {
        let Some(peer) = server.peers.remove(&conn_addr) else {
            return;
        };
        server.id_to_conn.remove(&peer.id);
        ffi::log_info(&format!(
            "{} peer {} disconnected",
            if peer.plugin { "HAL plug-in" } else { "App" },
            peer.id
        ));
        let effects = server.state.gone(peer.id);
        apply_effects(server, effects);
        ffi::cancel(conn_addr as XpcConnection);
        ffi::release(conn_addr as XpcObject);
    });
}

fn handle_message(ctx: *mut c_void, conn_addr: usize, message: XpcObject) {
    if message.is_null() {
        return;
    }
    with_server(ctx, |server| {
        let Some(peer) = server.peers.get(&conn_addr).copied() else {
            return;
        };
        let connection = conn_addr as XpcConnection;
        let Some(op) = ffi::dict_get_string(message, XPC_OP) else {
            if peer.plugin {
                reply_status(connection, message, IO);
            }
            return;
        };
        if peer.plugin {
            handle_plugin_message(server, peer, connection, message, &op);
        } else {
            handle_app_message(server, peer, connection, message, &op);
        }
    });
}

fn handle_plugin_message(
    server: &mut Server,
    peer: Peer,
    connection: XpcConnection,
    message: XpcObject,
    op: &str,
) {
    if op == OP_HELLO {
        let effects = server.state.plugin_hello(peer.id);
        apply_effects(server, effects);
        let Some(reply) = ffi::reply_create(message) else {
            return;
        };
        ffi::dict_set_int64(reply, XPC_STATUS, OK as i64);
        ffi::dict_set_bool(reply, XPC_CONNECTED, server.state.connected());
        if !ffi::dict_set_shmem(
            reply,
            XPC_SHM,
            server.region_addr as *mut c_void,
            server.region_len,
        ) {
            ffi::log_error("xpc_shmem_create failed while replying to the plug-in hello");
        }
        ffi::send(connection, reply);
        ffi::release(reply);
        ffi::log_info(&format!(
            "HAL plug-in hello from peer {} (connected={})",
            peer.id,
            server.state.connected()
        ));
        return;
    }
    if let Some(request) = Request::parse(op) {
        let (status, effects) = server.state.request(request, peer.id);
        reply_status(connection, message, status);
        apply_effects(server, effects);
    } else {
        reply_status(connection, message, IO);
    }
}

fn handle_app_message(
    server: &mut Server,
    peer: Peer,
    connection: XpcConnection,
    message: XpcObject,
    op: &str,
) {
    match op {
        OP_HELLO => {
            let app_build = ffi::dict_get_string(message, XPC_BUILD);
            let builds_differ = match &app_build {
                Some(build) => build != &server.build,
                None => {
                    ffi::log_error("App hello has no build field; assuming it matches this helper");
                    false
                }
            };
            let effects = server.state.app_hello(peer.id);
            apply_effects(server, effects);
            let Some(reply) = ffi::reply_create(message) else {
                return;
            };
            ffi::dict_set_int64(reply, XPC_STATUS, OK as i64);
            if !ffi::dict_set_shmem(
                reply,
                XPC_SHM,
                server.region_addr as *mut c_void,
                server.region_len,
            ) {
                ffi::log_error("xpc_shmem_create failed while replying to the App hello");
            }
            ffi::dict_set_string(reply, XPC_BUILD, &server.build);
            ffi::send(connection, reply);
            ffi::release(reply);
            ffi::log_info(&format!(
                "App hello from peer {} (app build {:?}, helper build {:?})",
                peer.id,
                app_build.as_deref().unwrap_or("missing"),
                server.build
            ));

            // A newer App carries a newer helper; take it when signed like this one, then exit so
            // launchd starts the replacement. A build mismatch also asks for a restart.
            let updated = install::update_helper_from_app(&server.app_bundle);
            let replaced = server.binary_replaced();
            if builds_differ || replaced {
                if builds_differ {
                    ffi::log_info(
                        "App and helper builds differ; exiting after the hello reply so launchd starts the current binary",
                    );
                }
                if replaced {
                    ffi::log_info(
                        "helper binary was replaced on disk; exiting after the hello reply so launchd starts the new one",
                    );
                }
                if builds_differ && !updated && !replaced {
                    ffi::log_info("no signed replacement helper was copied from the App bundle");
                }
                server.schedule_exit(BUILD_MISMATCH_EXIT_DELAY);
            }
        }
        OP_PRESENCE => {
            let connected = ffi::dict_get_bool(message, XPC_CONNECTED);
            let effects = server.state.presence(connected, peer.id);
            apply_effects(server, effects);
        }
        OP_LINK => {
            let fast = ffi::dict_get_bool(message, XPC_FAST);
            let effects = server.state.link(fast, peer.id);
            apply_effects(server, effects);
        }
        OP_CAPTURE => {
            if let Some(text) = ffi::dict_get_string(message, XPC_STATE) {
                ffi::log_info(&format!("capture {text}"));
            }
        }
        // App ops are notifications (no reply). Unknown ops are ignored for forward compatibility.
        _ => {}
    }
}

fn reply_status(connection: XpcConnection, request: XpcObject, status: i32) {
    let Some(reply) = ffi::reply_create(request) else {
        return;
    };
    ffi::dict_set_int64(reply, XPC_STATUS, status as i64);
    ffi::send(connection, reply);
    ffi::release(reply);
}

fn send_lease(connection: XpcConnection, mic: bool, speaker: bool) {
    let dict = ffi::dictionary_create();
    if dict.is_null() {
        return;
    }
    ffi::dict_set_string(dict, XPC_OP, OP_LEASE);
    ffi::dict_set_bool(dict, XPC_MIC, mic);
    ffi::dict_set_bool(dict, XPC_SPEAKER, speaker);
    ffi::send(connection, dict);
    ffi::release(dict);
}

fn send_presence(connection: XpcConnection, connected: bool) {
    let dict = ffi::dictionary_create();
    if dict.is_null() {
        return;
    }
    ffi::dict_set_string(dict, XPC_OP, OP_PRESENCE);
    ffi::dict_set_bool(dict, XPC_CONNECTED, connected);
    ffi::send(connection, dict);
    ffi::release(dict);
}

fn apply_effects(server: &mut Server, effects: Vec<Effect>) {
    for effect in effects {
        match effect {
            Effect::Lease { app, mic, speaker } => {
                if let Some(&conn_addr) = server.id_to_conn.get(&app) {
                    send_lease(conn_addr as XpcConnection, mic, speaker);
                }
                ffi::log_info(&format!(
                    "lease mic={mic} speaker={speaker} -> App peer {app}"
                ));
            }
            Effect::Presence { plugin, connected } => {
                if let Some(&conn_addr) = server.id_to_conn.get(&plugin) {
                    send_presence(conn_addr as XpcConnection, connected);
                }
                ffi::log_info(&format!(
                    "presence connected={connected} -> HAL plug-in peer {plugin}"
                ));
            }
            Effect::Link { fast } => {
                server.rhythm.hold(fast);
            }
            Effect::Cancel(id) => {
                if let Some(conn_addr) = server.id_to_conn.remove(&id) {
                    if let Some(peer) = server.peers.remove(&conn_addr) {
                        ffi::log_info(&format!(
                            "cancelling replaced {} peer {id}",
                            if peer.plugin { "HAL plug-in" } else { "App" }
                        ));
                    }
                    ffi::cancel(conn_addr as XpcConnection);
                    ffi::release(conn_addr as XpcObject);
                }
            }
        }
    }
}

/// Check `MACH_SERVICE` against `DS5_HELPER_MACH_SERVICE` and create the XPC Mach service
/// listener. The `Arc` is leaked once as the callback context for the process lifetime.
pub fn start_listener(
    server: &Arc<Mutex<Server>>,
    queue: *mut c_void,
) -> Result<XpcConnection, String> {
    let header_service = ffi::mach_service_from_header();
    if header_service != MACH_SERVICE {
        return Err(format!(
            "MACH_SERVICE ({MACH_SERVICE}) does not match DS5_HELPER_MACH_SERVICE ({header_service}) from ds5_shared.h"
        ));
    }
    let ctx = Arc::into_raw(Arc::clone(server)) as *mut c_void;
    let listener = ffi::listener_create(queue, on_listener_event, ctx);
    if listener.is_null() {
        unsafe {
            drop(Arc::from_raw(ctx as *const Mutex<Server>));
        }
        return Err(format!(
            "xpc_connection_create_mach_service({MACH_SERVICE}) returned NULL"
        ));
    }
    Ok(listener)
}
