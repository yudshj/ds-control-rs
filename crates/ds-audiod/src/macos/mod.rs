//! macOS implementation of ds-audiod: CLI modes, daemon lifecycle and signal handling.

mod consts;
mod ffi;
mod install;
mod link_rhythm;
#[cfg(test)]
mod port_tests;
mod server;
mod signing;

use std::ffi::c_int;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use consts::MACH_SERVICE;

extern "C" {
    fn signal(sig: c_int, handler: usize) -> usize;
}

/// Darwin `SIG_IGN` (from `<sys/signal.h>`); we declared `signal` ourselves to avoid changing
/// handler pointer types across libc versions.
const SIG_IGN: usize = 1;

extern "C" fn handle_stop_signal(_sig: c_int) {
    // Async-signal-safe: only sets an atomic flag; the main loop restores the link rhythm.
    server::request_shutdown();
}

enum CliCommand {
    Install(String),
    Reinstall(String),
    CleanLegacy,
    Daemon,
}

fn print_usage() {
    eprintln!(
        "usage:\n  \
         ds-audiod [--app <AppPath>]          run the root helper daemon (launchd)\n  \
         ds-audiod --install <AppPath>        install the helper and LaunchDaemon\n  \
         ds-audiod --reinstall <AppPath>      clean this version's old state, then install\n  \
         ds-audiod --clean-legacy             stop and remove old upstream/experimental audio kits"
    );
}

fn parse_args(args: &[String]) -> Result<(CliCommand, Option<String>), String> {
    let mut command: Option<CliCommand> = None;
    let mut daemon_app: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--install" | "--reinstall" => {
                let Some(value) = args.get(index + 1) else {
                    return Err(format!("{arg} requires an App bundle path"));
                };
                command = Some(if arg == "--install" {
                    CliCommand::Install(value.clone())
                } else {
                    CliCommand::Reinstall(value.clone())
                });
                index += 2;
            }
            "--clean-legacy" => {
                command = Some(CliCommand::CleanLegacy);
                index += 1;
            }
            "--app" => {
                let Some(value) = args.get(index + 1) else {
                    return Err("--app requires an App bundle path".to_string());
                };
                daemon_app = Some(value.clone());
                index += 2;
            }
            value if value.starts_with("--app=") => {
                daemon_app = Some(value["--app=".len()..].to_string());
                index += 1;
            }
            "--help" | "-h" => {
                print_usage();
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok((command.unwrap_or(CliCommand::Daemon), daemon_app))
}

fn require_root() -> bool {
    if install::is_root() {
        true
    } else {
        eprintln!("ds-audiod: must be run as root (through administrator privileges)");
        false
    }
}

fn run_cli(operation: impl FnOnce() -> Result<(), String>) -> ! {
    if !require_root() {
        std::process::exit(1);
    }
    match operation() {
        Ok(()) => std::process::exit(0),
        Err(error) => {
            eprintln!("ds-audiod: {error}");
            std::process::exit(1);
        }
    }
}

fn coreaudiod_uid() -> Option<libc::uid_t> {
    let name = std::ffi::CString::new("_coreaudiod").ok()?;
    unsafe {
        let passwd = libc::getpwnam(name.as_ptr());
        if passwd.is_null() {
            None
        } else {
            Some((*passwd).pw_uid)
        }
    }
}

fn install_signal_handlers() {
    let handler: extern "C" fn(c_int) = handle_stop_signal;
    let handler = handler as usize;
    unsafe {
        signal(libc::SIGPIPE, SIG_IGN);
        for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            signal(sig, handler);
        }
    }
}

fn run_daemon(app_arg: Option<String>) -> ! {
    if !require_root() {
        std::process::exit(1);
    }
    install_signal_handlers();

    let app_bundle = install::resolve_app_bundle(app_arg.as_deref());
    let build = install::read_app_build(&app_bundle);
    signing::init();

    // Crash recovery first: a previous helper may have stopped while holding the fast rhythm.
    let mut rhythm = link_rhythm::LinkRhythm::new();
    rhythm.restore();

    ffi::log_info(&format!(
        "starting build {:?} for {}",
        build,
        app_bundle.display()
    ));

    // Remove legacy kits and install a changed HAL plug-in; coreaudiod restarts only when
    // something actually changed.
    if install::startup_sync(&app_bundle) {
        install::restart_coreaudiod();
    }
    if server::shutdown_requested() {
        rhythm.restore();
        std::process::exit(0);
    }

    let (region_addr, region_len) = match ffi::allocate_shared_region() {
        Ok(values) => values,
        Err(error) => {
            ffi::log_error(&format!("cannot allocate shared audio region: {error}"));
            rhythm.restore();
            std::process::exit(1);
        }
    };

    let queue = ffi::queue_create(MACH_SERVICE);
    if queue.is_null() {
        ffi::log_error("dispatch_queue_create returned NULL");
        rhythm.restore();
        std::process::exit(1);
    }

    let launched_identity = install::current_binary_identity();
    let plugin_uid = coreaudiod_uid();
    let server = Arc::new(Mutex::new(server::Server::new(
        region_addr,
        region_len,
        build.clone(),
        app_bundle,
        rhythm,
        launched_identity,
        plugin_uid,
        queue as usize,
    )));

    let _listener = match server::start_listener(&server, queue) {
        Ok(listener) => listener,
        Err(error) => {
            ffi::log_error(&format!("cannot listen on {MACH_SERVICE}: {error}"));
            let mut guard = server
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.restore_rhythm();
            std::process::exit(1);
        }
    };

    ffi::log_info(&format!(
        "started build {:?}; listening on {MACH_SERVICE} (region {region_len} bytes at {region_addr:#x})",
        build
    ));

    loop {
        if server::shutdown_requested() {
            break;
        }
        let wants_exit = {
            let guard = server
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.wants_exit()
        };
        if wants_exit {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }

    {
        let mut guard = server
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.restore_rhythm();
    }
    ffi::log_info("stopped; link rhythm restored");
    std::process::exit(server::exit_code());
}

pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (command, daemon_app) = match parse_args(&args) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("ds-audiod: {error}");
            print_usage();
            std::process::exit(2);
        }
    };
    match command {
        CliCommand::Install(app) => run_cli(|| install::cmd_install(&app)),
        CliCommand::Reinstall(app) => run_cli(|| install::cmd_reinstall(&app)),
        CliCommand::CleanLegacy => {
            if !require_root() {
                std::process::exit(1);
            }
            let changed = install::remove_legacy_kit();
            if changed {
                install::restart_coreaudiod();
            }
            std::process::exit(0);
        }
        CliCommand::Daemon => run_daemon(daemon_app),
    }
}
