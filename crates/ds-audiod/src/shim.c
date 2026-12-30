// Thin C shim for ds-audiod.
//
// Three things are much safer to write against the Darwin SDK in C than to hand-roll in Rust:
//   * XPC requires Objective-C blocks for event handlers;
//   * Security.framework and CoreFoundation are CF/OSStatus APIs with retained references;
//   * property-list parsing and os_log are plain C APIs.
// Everything else (state machine, peer table, installation, link rhythm) lives in Rust.
// The service name comes from ds5_shared.h so the listener can never drift from the plug-in
// and the launchd plist.

#include "ds5_shared.h"

#include <CommonCrypto/CommonDigest.h>
#include <CoreFoundation/CoreFoundation.h>
#include <Security/SecCode.h>
#include <Security/SecRequirement.h>
#include <Security/SecStaticCode.h>
#include <Security/Security.h>
#include <dispatch/dispatch.h>
#include <libproc.h>
#include <mach/message.h>
#include <os/log.h>
#include <sys/types.h>
#include <xpc/xpc.h>

#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define DS_AUDIOD_SUBSYSTEM "com.hanyd.ds-control.audio"

// xpc_connection_get_audit_token is exported by libSystem's XPC but is not declared in the
// public SDK headers. The ABI is the one libxpc uses: it fills the caller's audit_token_t.
extern void xpc_connection_get_audit_token(xpc_connection_t connection,
                                           audit_token_t *audit_token);

// MARK: - Logging

static os_log_t g_log;
static dispatch_once_t g_log_once;

void ds_audiod_log(int is_error, const char *message) {
    if (!message) {
        message = "(null)";
    }
    dispatch_once(&g_log_once, ^{
        g_log = os_log_create(DS_AUDIOD_SUBSYSTEM, "helper");
        if (!g_log) {
            g_log = OS_LOG_DEFAULT;
        }
    });
    os_log_with_type(g_log, is_error ? OS_LOG_TYPE_ERROR : OS_LOG_TYPE_DEFAULT, "%{public}s", message);
}

// MARK: - XPC

enum {
    DS_XPC_EVT_CONNECTION = 1,
    DS_XPC_EVT_DICTIONARY = 2,
    DS_XPC_EVT_ERROR = 3,
    DS_XPC_EVT_ERROR_INVALID = 4,
    DS_XPC_EVT_OTHER = 5,
};

/** Called from an XPC handler block. For listener events `connection` is NULL and `event` is
 *  either a new connection (kind CONNECTION) or an error. For peer events `connection` is the
 *  peer and `event` is the incoming dictionary or an error. */
typedef void (*ds_xpc_handler)(void *ctx, void *connection, int kind, void *event);

static int ds_xpc_event_kind(xpc_object_t event) {
    xpc_type_t type = xpc_get_type(event);
    if (type == XPC_TYPE_CONNECTION) {
        return DS_XPC_EVT_CONNECTION;
    }
    if (type == XPC_TYPE_DICTIONARY) {
        return DS_XPC_EVT_DICTIONARY;
    }
    if (type == XPC_TYPE_ERROR) {
        if (event == XPC_ERROR_CONNECTION_INVALID) {
            return DS_XPC_EVT_ERROR_INVALID;
        }
        return DS_XPC_EVT_ERROR;
    }
    return DS_XPC_EVT_OTHER;
}

const char *ds_audiod_mach_service_name(void) {
    return DS5_HELPER_MACH_SERVICE;
}

dispatch_queue_t ds_dispatch_queue_create(const char *label) {
    return dispatch_queue_create(label, DISPATCH_QUEUE_SERIAL);
}

xpc_connection_t ds_xpc_listener_create(dispatch_queue_t queue, ds_xpc_handler handler,
                                        void *ctx) {
    // Use the shared header's macro directly: the listener, the HAL plug-in's Info.plist and the
    // launchd plist all name the same Mach service.
    xpc_connection_t listener = xpc_connection_create_mach_service(
        DS5_HELPER_MACH_SERVICE, queue, XPC_CONNECTION_MACH_SERVICE_LISTENER);
    if (!listener) {
        return NULL;
    }
    xpc_connection_set_event_handler(listener, ^(xpc_object_t event) {
        handler(ctx, NULL, ds_xpc_event_kind(event), event);
    });
    xpc_connection_activate(listener);
    return listener;
}

void ds_xpc_accept(xpc_connection_t connection, dispatch_queue_t queue, ds_xpc_handler handler,
                   void *ctx) {
    xpc_connection_set_target_queue(connection, queue);
    xpc_connection_set_event_handler(connection, ^(xpc_object_t event) {
        handler(ctx, connection, ds_xpc_event_kind(event), event);
    });
    xpc_connection_activate(connection);
}

void ds_xpc_retain(void *object) {
    if (object) {
        xpc_retain((xpc_object_t)object);
    }
}

void ds_xpc_release(void *object) {
    if (object) {
        xpc_release((xpc_object_t)object);
    }
}

void ds_xpc_cancel(xpc_connection_t connection) {
    if (connection) {
        xpc_connection_cancel(connection);
    }
}

uid_t ds_xpc_connection_euid(xpc_connection_t connection) {
    return xpc_connection_get_euid(connection);
}

pid_t ds_xpc_connection_pid(xpc_connection_t connection) {
    return xpc_connection_get_pid(connection);
}

void *ds_xpc_dictionary_create(void) {
    return xpc_dictionary_create(NULL, NULL, 0);
}

void *ds_xpc_reply_create(void *request) {
    if (!request || xpc_get_type((xpc_object_t)request) != XPC_TYPE_DICTIONARY) {
        return NULL;
    }
    return xpc_dictionary_create_reply((xpc_object_t)request);
}

void ds_xpc_dict_set_bool(void *dict, const char *key, bool value) {
    if (dict && key) {
        xpc_dictionary_set_bool((xpc_object_t)dict, key, value);
    }
}

void ds_xpc_dict_set_int64(void *dict, const char *key, int64_t value) {
    if (dict && key) {
        xpc_dictionary_set_int64((xpc_object_t)dict, key, value);
    }
}

void ds_xpc_dict_set_string(void *dict, const char *key, const char *value) {
    if (dict && key && value) {
        xpc_dictionary_set_string((xpc_object_t)dict, key, value);
    }
}

bool ds_xpc_dict_set_shmem(void *dict, const char *key, void *region, size_t size) {
    if (!dict || !key || !region || size == 0) {
        return false;
    }
    xpc_object_t shm = xpc_shmem_create(region, size);
    if (!shm) {
        return false;
    }
    xpc_dictionary_set_value((xpc_object_t)dict, key, shm);
    xpc_release(shm);
    return true;
}

const char *ds_xpc_dict_get_string(void *dict, const char *key) {
    if (!dict || !key) {
        return NULL;
    }
    return xpc_dictionary_get_string((xpc_object_t)dict, key);
}

bool ds_xpc_dict_get_bool(void *dict, const char *key) {
    if (!dict || !key) {
        return false;
    }
    return xpc_dictionary_get_bool((xpc_object_t)dict, key);
}

int64_t ds_xpc_dict_get_int64(void *dict, const char *key) {
    if (!dict || !key) {
        return 0;
    }
    return xpc_dictionary_get_int64((xpc_object_t)dict, key);
}

void ds_xpc_send(xpc_connection_t connection, xpc_object_t message) {
    if (connection && message) {
        xpc_connection_send_message(connection, message);
    }
}

// MARK: - Property lists

int ds_plist_read_string(const char *path, const char *key, char *out, size_t out_size) {
    if (!path || !key || !out || out_size == 0) {
        return -1;
    }
    out[0] = '\0';
    FILE *file = fopen(path, "rb");
    if (!file) {
        return -1;
    }
    if (fseek(file, 0, SEEK_END) != 0) {
        fclose(file);
        return -1;
    }
    long length = ftell(file);
    if (length <= 0 || length > (16 * 1024 * 1024)) {
        fclose(file);
        return -1;
    }
    if (fseek(file, 0, SEEK_SET) != 0) {
        fclose(file);
        return -1;
    }
    uint8_t *bytes = (uint8_t *)malloc((size_t)length);
    if (!bytes) {
        fclose(file);
        return -1;
    }
    size_t got = fread(bytes, 1, (size_t)length, file);
    fclose(file);
    if (got != (size_t)length) {
        free(bytes);
        return -1;
    }
    CFDataRef data = CFDataCreate(kCFAllocatorDefault, bytes, (CFIndex)length);
    free(bytes);
    if (!data) {
        return -1;
    }
    CFPropertyListRef plist =
        CFPropertyListCreateWithData(kCFAllocatorDefault, data, kCFPropertyListImmutable, NULL, NULL);
    CFRelease(data);
    if (!plist) {
        return -1;
    }
    int result = -1;
    if (CFGetTypeID(plist) == CFDictionaryGetTypeID()) {
        CFStringRef key_string =
            CFStringCreateWithCString(kCFAllocatorDefault, key, kCFStringEncodingUTF8);
        if (key_string) {
            CFTypeRef value = CFDictionaryGetValue((CFDictionaryRef)plist, key_string);
            CFRelease(key_string);
            if (value && CFGetTypeID(value) == CFStringGetTypeID() &&
                CFStringGetCString((CFStringRef)value, out, (CFIndex)out_size, kCFStringEncodingUTF8)) {
                result = 0;
            }
        }
    }
    CFRelease(plist);
    return result;
}

// MARK: - Code signing

static void ds_set_reason(char *reason, size_t reason_size, const char *format, ...) {
    if (!reason || reason_size == 0) {
        return;
    }
    va_list args;
    va_start(args, format);
    vsnprintf(reason, reason_size, format, args);
    va_end(args);
}

static void ds_hex_sha1(const uint8_t *data, size_t length, char out_hex[41]) {
    uint8_t digest[CC_SHA1_DIGEST_LENGTH];
    CC_SHA1(data, (CC_LONG)length, digest);
    static const char digits[] = "0123456789ABCDEF";
    for (int i = 0; i < CC_SHA1_DIGEST_LENGTH; i++) {
        out_hex[i * 2] = digits[digest[i] >> 4];
        out_hex[i * 2 + 1] = digits[digest[i] & 0x0F];
    }
    out_hex[40] = '\0';
}

/** SHA-1 of this helper's leaf signing certificate, uppercase hex (the form `certificate leaf =
 *  H"..."` expects). Returns 0 with a hash, 1 when this build carries no certificate (ad-hoc or
 *  unsigned), -1 on an unexpected failure. */
int ds_sec_self_leaf_sha1(char out_hex[41]) {
    if (!out_hex) {
        return -1;
    }
    out_hex[0] = '\0';
    SecCodeRef code = NULL;
    SecStaticCodeRef static_code = NULL;
    CFDictionaryRef info = NULL;
    int result = -1;

    if (SecCodeCopySelf(kSecCSDefaultFlags, &code) != errSecSuccess || !code) {
        return 1; // unsigned / ad-hoc: there is no certificate to pin
    }
    if (SecCodeCopyStaticCode(code, kSecCSDefaultFlags, &static_code) != errSecSuccess ||
        !static_code) {
        CFRelease(code);
        return -1;
    }
    if (SecCodeCopySigningInformation(static_code, kSecCSSigningInformation, &info) !=
            errSecSuccess ||
        !info) {
        result = 1;
        goto done;
    }
    CFTypeRef certificates = CFDictionaryGetValue(info, kSecCodeInfoCertificates);
    if (!certificates || CFGetTypeID(certificates) != CFArrayGetTypeID() ||
        CFArrayGetCount((CFArrayRef)certificates) == 0) {
        result = 1;
        goto done;
    }
    SecCertificateRef leaf =
        (SecCertificateRef)CFArrayGetValueAtIndex((CFArrayRef)certificates, 0);
    CFDataRef der = SecCertificateCopyData(leaf);
    if (!der) {
        result = -1;
        goto done;
    }
    ds_hex_sha1(CFDataGetBytePtr(der), (size_t)CFDataGetLength(der), out_hex);
    CFRelease(der);
    result = 0;

done:
    if (info) {
        CFRelease(info);
    }
    if (static_code) {
        CFRelease(static_code);
    }
    if (code) {
        CFRelease(code);
    }
    return result;
}

static int ds_make_leaf_requirement(const char *identifier, const char *leaf_sha1_hex, char *out,
                                    size_t out_size) {
    if (!leaf_sha1_hex || !*leaf_sha1_hex || !out || out_size == 0) {
        return -1;
    }
    int written;
    if (identifier && *identifier) {
        written = snprintf(out, out_size, "identifier \"%s\" and certificate leaf = H\"%s\"",
                           identifier, leaf_sha1_hex);
    } else {
        written = snprintf(out, out_size, "certificate leaf = H\"%s\"", leaf_sha1_hex);
    }
    return written > 0 && (size_t)written < out_size ? 0 : -1;
}

static SecRequirementRef ds_requirement_from_text(const char *text) {
    CFStringRef string =
        CFStringCreateWithCString(kCFAllocatorDefault, text, kCFStringEncodingUTF8);
    if (!string) {
        return NULL;
    }
    SecRequirementRef requirement = NULL;
    OSStatus status = SecRequirementCreateWithString(string, kSecCSDefaultFlags, &requirement);
    CFRelease(string);
    return status == errSecSuccess ? requirement : NULL;
}

/** 0 when `code` passes `text`, otherwise the OSStatus (or -1 if the requirement is malformed). */
static int ds_check_guest_requirement(SecCodeRef code, const char *text) {
    SecRequirementRef requirement = ds_requirement_from_text(text);
    if (!requirement) {
        return -1;
    }
    OSStatus status = SecCodeCheckValidity(code, kSecCSDefaultFlags, requirement);
    CFRelease(requirement);
    return status == errSecSuccess ? 0 : (int)status;
}

/**
 * Validate a normal-user peer using the XPC connection's audit token wrapped as
 * kSecGuestAttributeAudit (a CFData containing audit_token_t), then
 * SecCodeCopyGuestWithAttributes + SecCodeCheckValidity. The audit token identifies the exact
 * process behind the connection, so there is no PID-reuse race.
 *
 * With a signed helper (`leaf_sha1_hex` non-empty) the peer must carry the helper's own leaf
 * certificate and our App bundle identifier. There is deliberately no "anchor apple generic"
 * fallback without a Team ID constraint: the helper's own certificate is the only authority.
 * With an ad-hoc helper there is no certificate to pin, so the peer must at least be correctly
 * signed with our bundle identifier; Rust additionally requires a dev build to live inside the
 * configured App bundle (resolved through the same audit token).
 *
 * Returns 0 to accept, non-zero to reject; `reason` explains a rejection for the log.
 */
int ds_sec_check_peer(xpc_connection_t connection, const char *identifier,
                      const char *leaf_sha1_hex, char *reason, size_t reason_size) {
    if (reason && reason_size) {
        reason[0] = '\0';
    }
    if (!connection) {
        ds_set_reason(reason, reason_size, "null peer connection");
        return 2;
    }
    // Capture the peer's audit token once, from the XPC connection itself. This is the identity
    // used for all signing checks below and for the ad-hoc executable-path fallback.
    audit_token_t token;
    memset(&token, 0, sizeof token);
    xpc_connection_get_audit_token(connection, &token);
    CFDataRef token_data = CFDataCreate(kCFAllocatorDefault, (const UInt8 *)&token,
                                        (CFIndex)sizeof token);
    if (!token_data) {
        ds_set_reason(reason, reason_size, "cannot allocate audit token data");
        return 2;
    }
    const void *keys[1] = {kSecGuestAttributeAudit};
    const void *values[1] = {token_data};
    CFDictionaryRef attributes =
        CFDictionaryCreate(kCFAllocatorDefault, keys, values, 1, &kCFTypeDictionaryKeyCallBacks,
                           &kCFTypeDictionaryValueCallBacks);
    CFRelease(token_data);
    if (!attributes) {
        ds_set_reason(reason, reason_size, "cannot allocate guest attributes");
        return 2;
    }
    SecCodeRef guest = NULL;
    OSStatus status = SecCodeCopyGuestWithAttributes(NULL, attributes, kSecCSDefaultFlags, &guest);
    CFRelease(attributes);
    if (status != errSecSuccess || !guest) {
        // PID only for the log message; it is never used for authorization.
        pid_t pid = xpc_connection_get_pid(connection);
        ds_set_reason(reason, reason_size,
                      "SecCodeCopyGuestWithAttributes(audit token of pid %d) failed: %d",
                      (int)pid, (int)status);
        return 3;
    }

    int accepted = 0;
    char requirement[512];
    if (leaf_sha1_hex && *leaf_sha1_hex) {
        if (identifier && *identifier &&
            ds_make_leaf_requirement(identifier, leaf_sha1_hex, requirement,
                                     sizeof requirement) == 0 &&
            ds_check_guest_requirement(guest, requirement) == 0) {
            accepted = 1;
        }
        if (!accepted) {
            ds_set_reason(reason, reason_size,
                          "peer is not signed with the helper's certificate and identifier \"%s\"",
                          identifier ? identifier : "");
        }
    } else {
        if (identifier && *identifier) {
            int written =
                snprintf(requirement, sizeof requirement, "identifier \"%s\"", identifier);
            if (written > 0 && (size_t)written < sizeof requirement &&
                ds_check_guest_requirement(guest, requirement) == 0) {
                accepted = 1;
            }
        }
        if (!accepted) {
            ds_set_reason(reason, reason_size,
                          "peer code signature does not match identifier \"%s\"",
                          identifier ? identifier : "");
        }
    }
    CFRelease(guest);
    return accepted ? 0 : 4;
}

/** Validate a file or bundle on disk against the helper's leaf certificate. `identifier` may be
 *  NULL for the helper binary itself (only the signing certificate is pinned). Returns 0 when the
 *  file is valid and carries the pinned certificate, non-zero otherwise. An ad-hoc helper (empty
 *  leaf hash) accepts the file: there is nothing to pin in a local development build. */
int ds_sec_check_static_path(const char *path, const char *identifier, const char *leaf_sha1_hex,
                             char *reason, size_t reason_size) {
    if (reason && reason_size) {
        reason[0] = '\0';
    }
    if (!path || !*path) {
        ds_set_reason(reason, reason_size, "empty path");
        return 2;
    }
    if (!leaf_sha1_hex || !*leaf_sha1_hex) {
        return 0;
    }
    char requirement_text[512];
    if (ds_make_leaf_requirement(identifier, leaf_sha1_hex, requirement_text,
                                 sizeof requirement_text) != 0) {
        ds_set_reason(reason, reason_size, "cannot build signing requirement");
        return 2;
    }
    CFStringRef path_string =
        CFStringCreateWithCString(kCFAllocatorDefault, path, kCFStringEncodingUTF8);
    if (!path_string) {
        ds_set_reason(reason, reason_size, "cannot allocate path");
        return 2;
    }
    CFURLRef url =
        CFURLCreateWithFileSystemPath(kCFAllocatorDefault, path_string, kCFURLPOSIXPathStyle, false);
    CFRelease(path_string);
    if (!url) {
        ds_set_reason(reason, reason_size, "cannot allocate file URL");
        return 2;
    }
    SecStaticCodeRef static_code = NULL;
    OSStatus status = SecStaticCodeCreateWithPath(url, kSecCSDefaultFlags, &static_code);
    CFRelease(url);
    if (status != errSecSuccess || !static_code) {
        ds_set_reason(reason, reason_size, "SecStaticCodeCreateWithPath failed: %d", (int)status);
        return 3;
    }
    SecRequirementRef requirement = ds_requirement_from_text(requirement_text);
    if (!requirement) {
        CFRelease(static_code);
        ds_set_reason(reason, reason_size, "cannot parse signing requirement");
        return 2;
    }
    status = SecStaticCodeCheckValidity(static_code, kSecCSDefaultFlags, requirement);
    CFRelease(requirement);
    CFRelease(static_code);
    if (status != errSecSuccess) {
        ds_set_reason(reason, reason_size, "static code check failed: %d", (int)status);
        return 4;
    }
    return 0;
}

/** Path of a peer's executable, resolved from the same XPC audit token used for authentication
 *  (no PID-reuse race), for the ad-hoc development fallback. Returns 0 on success
 *  (NUL-terminated in `out`), -1 when the path is unknown. */
int ds_xpc_connection_path(xpc_connection_t connection, char *out, size_t out_size) {
    if (!connection || !out || out_size == 0) {
        return -1;
    }
    out[0] = '\0';
    audit_token_t token;
    memset(&token, 0, sizeof token);
    xpc_connection_get_audit_token(connection, &token);
    char buffer[PROC_PIDPATHINFO_MAXSIZE];
    int length = proc_pidpath_audittoken(&token, buffer, sizeof buffer);
    if (length <= 0) {
        return -1;
    }
    if ((size_t)length >= out_size) {
        length = (int)out_size - 1;
    }
    memcpy(out, buffer, (size_t)length);
    out[length] = '\0';
    return 0;
}
