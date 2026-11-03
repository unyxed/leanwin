//! Making a System Restore point (S12).
//!
//! Why it exists: before any change to Windows-managed storage LeanWin makes a restore point, so
//! the user has a way back. This follows Microsoft's "Using System Restore" sample step for step:
//! initialise COM, set COM security so that the System Restore service may call back into this
//! process (an explicit security descriptor for Administrators, Local Service, Network Service,
//! Self and Local System), load `srclient.dll` at run time (it can be missing on a server), call
//! `SRSetRestorePointW` with `BEGIN_SYSTEM_CHANGE`, then with `END_SYSTEM_CHANGE` and the
//! sequence number it returned.
//!
//! By default Windows skips making a new point when one was made in the last 24 hours, and still
//! reports success with the earlier point's sequence number (docs for `SRSetRestorePointW`). So a
//! success here means "a restore point exists from the last day", not "a new one was made".
//!
//! `CoInitializeSecurity` can run only once in a process, and only before other COM security use,
//! so [`prepare_com`] does the set-up once and remembers the answer; the elevated instance calls it
//! first thing.
//!
//! Nothing here can be exercised on a developer machine without really making a restore point, so
//! only the request-building part has unit tests. The call itself is verified in Windows Sandbox.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::{FARPROC, HLOCAL, LocalFree, WIN32_ERROR};
use windows::Win32::Security::Authorization::{
    EXPLICIT_ACCESS_W, NO_MULTIPLE_TRUSTEE, SET_ACCESS, SetEntriesInAclW, TRUSTEE_IS_GROUP,
    TRUSTEE_IS_SID, TRUSTEE_W,
};
use windows::Win32::Security::{
    ACE_FLAGS, ACL, CreateWellKnownSid, InitializeSecurityDescriptor, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_DESCRIPTOR, SECURITY_MAX_SID_SIZE, SetSecurityDescriptorDacl,
    SetSecurityDescriptorGroup, SetSecurityDescriptorOwner, WELL_KNOWN_SID_TYPE,
    WinBuiltinAdministratorsSid, WinLocalServiceSid, WinLocalSystemSid, WinNetworkServiceSid,
    WinSelfSid,
};
use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, COM_RIGHTS_EXECUTE, COM_RIGHTS_EXECUTE_LOCAL, CoInitializeEx,
    CoInitializeSecurity, EOAC_DISABLE_AAA, EOAC_NO_CUSTOM_MARSHAL,
    EOLE_AUTHENTICATION_CAPABILITIES, RPC_C_AUTHN_LEVEL_PKT_PRIVACY, RPC_C_IMP_LEVEL_IDENTIFY,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Restore::{
    APPLICATION_INSTALL, BEGIN_SYSTEM_CHANGE, END_SYSTEM_CHANGE, MAX_DESC_W,
    RESTOREPOINTINFO_EVENT_TYPE, RESTOREPOINTINFOW, STATEMGRSTATUS,
};
use windows::core::{BOOL, PWSTR, s, w};

/// `SECURITY_DESCRIPTOR_REVISION` from the Windows headers.
const SECURITY_DESCRIPTOR_REVISION: u32 = 1;

use crate::error::WinError;

/// `SRSetRestorePointW`, as loaded from `srclient.dll`.
type SetRestorePoint =
    unsafe extern "system" fn(*const RESTOREPOINTINFOW, *mut STATEMGRSTATUS) -> BOOL;

/// Builds the request structure. The description is cut to what fits (255 units plus the
/// terminating zero) and is always zero-terminated.
#[must_use]
pub fn build_request(
    event: RESTOREPOINTINFO_EVENT_TYPE,
    sequence_number: i64,
    description: &str,
) -> RESTOREPOINTINFOW {
    // The structure is packed, so fill a plain array first and put it in whole.
    let mut text = [0_u16; MAX_DESC_W as usize];
    for (slot, unit) in text
        .iter_mut()
        .take(MAX_DESC_W as usize - 1)
        .zip(description.encode_utf16())
    {
        *slot = unit;
    }
    RESTOREPOINTINFOW {
        dwEventType: event,
        dwRestorePtType: APPLICATION_INSTALL,
        llSequenceNumber: sequence_number,
        szDescription: text,
    }
}

/// The result of the one-time COM set-up, so every caller sees the same answer.
static COM_PREPARED: std::sync::OnceLock<Result<(), WinError>> = std::sync::OnceLock::new();

/// Initialises COM and its process-wide security, once. `CoInitializeSecurity` must run before
/// anything else in the process touches COM security (otherwise Windows answers `RPC_E_TOO_LATE`
/// and the System Restore service cannot call back), so the administrator copy of this program
/// calls it as the very first thing it does. Calling it again, or from `create_restore_point`,
/// gives the stored answer and does nothing more. It makes no restore point.
pub fn prepare_com() -> Result<(), WinError> {
    *COM_PREPARED.get_or_init(|| {
        // SAFETY: plain COM initialisation; no pointers are passed.
        let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if init.is_err() {
            return Err(WinError {
                api: "CoInitializeEx",
                hresult: init.0,
            });
        }
        initialise_com_security()
    })
}

/// Makes a restore point (or confirms Windows reused one from the last 24 hours). Returns the
/// sequence number Windows reports.
pub fn create_restore_point(description: &str) -> Result<i64, WinError> {
    prepare_com()?;

    // SAFETY: the library name is a static NUL-terminated wide string.
    let library = unsafe { LoadLibraryW(w!("srclient.dll")) }
        .map_err(|e| WinError::from_windows("LoadLibraryW", &e))?;
    // SAFETY: `library` is the live module handle just returned; the name is a static
    // NUL-terminated ANSI string.
    let entry: FARPROC = unsafe { GetProcAddress(library, s!("SRSetRestorePointW")) };
    let Some(entry) = entry else {
        return Err(WinError {
            api: "GetProcAddress",
            hresult: 0x8007_007F_u32.cast_signed(), // ERROR_PROC_NOT_FOUND
        });
    };
    // SAFETY: `SRSetRestorePointW` has exactly this signature (Microsoft documentation: BOOL
    // SRSetRestorePointW(PRESTOREPOINTINFOW, PSTATEMGRSTATUS)); only the pointer type changes.
    let set_restore_point: SetRestorePoint = unsafe { std::mem::transmute(entry) };

    let mut status = STATEMGRSTATUS::default();
    let begin = build_request(BEGIN_SYSTEM_CHANGE, 0, description);
    // SAFETY: both pointers refer to live, initialised structures that outlive the call.
    let ok = unsafe { set_restore_point(&raw const begin, &raw mut status) };
    if !ok.as_bool() {
        return Err(status_error(status.nStatus));
    }
    let sequence_number = status.llSequenceNumber;

    // Tell Windows the change is complete, using the sequence number it gave us.
    let end = build_request(END_SYSTEM_CHANGE, sequence_number, description);
    // SAFETY: as above.
    let ok = unsafe { set_restore_point(&raw const end, &raw mut status) };
    if !ok.as_bool() {
        return Err(status_error(status.nStatus));
    }
    Ok(sequence_number)
}

fn status_error(status: WIN32_ERROR) -> WinError {
    // Win32 error codes are carried as HRESULTs with the Win32 facility (0x8007xxxx).
    WinError {
        api: "SRSetRestorePointW",
        hresult: (0x8007_0000_u32 | (status.0 & 0xFFFF)).cast_signed(),
    }
}

fn win_error(api: &'static str, e: &windows::core::Error) -> WinError {
    WinError::from_windows(api, e)
}

/// Lets the System Restore service call back into this process, as the sample does.
fn initialise_com_security() -> Result<(), WinError> {
    const SID_WORDS: usize = (SECURITY_MAX_SID_SIZE as usize).div_ceil(size_of::<u64>());
    let kinds: [WELL_KNOWN_SID_TYPE; 5] = [
        WinBuiltinAdministratorsSid,
        WinLocalServiceSid,
        WinNetworkServiceSid,
        WinSelfSid,
        WinLocalSystemSid,
    ];
    // Eight-byte aligned buffers, as in the sample, one per SID.
    let mut sids = [[0_u64; SID_WORDS]; 5];
    for (buffer, kind) in sids.iter_mut().zip(kinds) {
        let mut size = SECURITY_MAX_SID_SIZE;
        // SAFETY: `buffer` is writable for `size` bytes (SECURITY_MAX_SID_SIZE), and `size` is
        // passed by pointer as the API requires.
        unsafe {
            CreateWellKnownSid(
                kind,
                None,
                Some(PSID(buffer.as_mut_ptr().cast::<c_void>())),
                &raw mut size,
            )
        }
        .map_err(|e| win_error("CreateWellKnownSid", &e))?;
    }

    let access = |sid: &mut [u64; SID_WORDS]| EXPLICIT_ACCESS_W {
        grfAccessPermissions: COM_RIGHTS_EXECUTE | COM_RIGHTS_EXECUTE_LOCAL,
        grfAccessMode: SET_ACCESS,
        grfInheritance: ACE_FLAGS(0),
        Trustee: TRUSTEE_W {
            pMultipleTrustee: std::ptr::null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_GROUP,
            ptstrName: PWSTR(sid.as_mut_ptr().cast::<u16>()),
        },
    };
    let entries: Vec<EXPLICIT_ACCESS_W> = sids.iter_mut().map(access).collect();

    let mut acl: *mut ACL = std::ptr::null_mut();
    // SAFETY: `entries` is a valid slice whose trustees point into `sids`, which outlives the
    // call; `acl` receives a pointer that is released with LocalFree below.
    let rc = unsafe { SetEntriesInAclW(Some(&entries), None, &raw mut acl) };
    if rc.0 != 0 || acl.is_null() {
        return Err(status_error(rc));
    }

    let result = apply_security(&mut sids, acl);
    // SAFETY: `acl` was allocated by SetEntriesInAclW and is freed exactly once, here.
    unsafe {
        let _ = LocalFree(Some(HLOCAL(acl.cast::<c_void>())));
    }
    result
}

fn apply_security(sids: &mut [[u64; 9]; 5], acl: *mut ACL) -> Result<(), WinError> {
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let psd = PSECURITY_DESCRIPTOR((&raw mut descriptor).cast::<c_void>());
    let administrators = PSID(sids[0].as_mut_ptr().cast::<c_void>());
    // SAFETY: `descriptor` lives for this whole function and `psd` points to it; `administrators`
    // points into `sids`, and `acl` into memory owned by the caller, both valid for the calls.
    unsafe {
        InitializeSecurityDescriptor(psd, SECURITY_DESCRIPTOR_REVISION)
            .map_err(|e| win_error("InitializeSecurityDescriptor", &e))?;
        SetSecurityDescriptorOwner(psd, Some(administrators), false)
            .map_err(|e| win_error("SetSecurityDescriptorOwner", &e))?;
        SetSecurityDescriptorGroup(psd, Some(administrators), false)
            .map_err(|e| win_error("SetSecurityDescriptorGroup", &e))?;
        SetSecurityDescriptorDacl(psd, true, Some(acl.cast_const()), false)
            .map_err(|e| win_error("SetSecurityDescriptorDacl", &e))?;
        CoInitializeSecurity(
            Some(psd),
            -1,
            None,
            None,
            RPC_C_AUTHN_LEVEL_PKT_PRIVACY,
            RPC_C_IMP_LEVEL_IDENTIFY,
            None,
            EOLE_AUTHENTICATION_CAPABILITIES(EOAC_DISABLE_AAA.0 | EOAC_NO_CUSTOM_MARSHAL.0),
            None,
        )
    }
    .map_err(|e| win_error("CoInitializeSecurity", &e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(request: &RESTOREPOINTINFOW) -> [u16; MAX_DESC_W as usize] {
        request.szDescription // a copy: the structure is packed
    }

    fn text(request: &RESTOREPOINTINFOW) -> String {
        let all = units(request);
        let end = all.iter().position(|&u| u == 0).unwrap_or(all.len());
        String::from_utf16_lossy(&all[..end])
    }

    #[test]
    fn the_request_carries_the_event_number_and_description() {
        let request = build_request(BEGIN_SYSTEM_CHANGE, 0, "LeanWin: before cleaning");
        assert_eq!({ request.dwEventType }, BEGIN_SYSTEM_CHANGE);
        assert_eq!({ request.dwRestorePtType }, APPLICATION_INSTALL);
        assert_eq!({ request.llSequenceNumber }, 0);
        assert_eq!(text(&request), "LeanWin: before cleaning");
        let end = build_request(END_SYSTEM_CHANGE, 42, "x");
        assert_eq!(
            ({ end.dwEventType }, { end.llSequenceNumber }),
            (END_SYSTEM_CHANGE, 42)
        );
    }

    #[test]
    fn a_long_description_is_cut_and_stays_zero_terminated() {
        let request = build_request(BEGIN_SYSTEM_CHANGE, 0, &"é".repeat(1000));
        assert_eq!(units(&request)[MAX_DESC_W as usize - 1], 0);
        assert_eq!(text(&request).chars().count(), MAX_DESC_W as usize - 1);
    }

    #[test]
    fn an_empty_description_is_all_zero() {
        let request = build_request(BEGIN_SYSTEM_CHANGE, 0, "");
        assert!(units(&request).iter().all(|&u| u == 0));
    }

    #[test]
    fn win32_status_codes_become_hresults() {
        let e = status_error(WIN32_ERROR(1058)); // ERROR_SERVICE_DISABLED
        assert_eq!(e.hresult.cast_unsigned(), 0x8007_0422);
    }
}
