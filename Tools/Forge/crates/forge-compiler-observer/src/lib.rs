// SPDX-License-Identifier: Apache-2.0 OR MIT

#![cfg(windows)]

use std::cell::Cell;
use std::ffi::c_void;
use std::fs::File;
use std::mem;
use std::os::windows::io::FromRawHandle;
use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Mutex, OnceLock};

use forge_process::file_observation::{JOURNAL_HANDLE, request_input};
use windows_detours::{Transaction, find_payload_ex, static_detour};
use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{FILE_OPEN, FILE_SYNCHRONOUS_IO_NONALERT};
use windows_sys::Win32::Foundation::{
    CloseHandle, GENERIC_ALL, GENERIC_READ, GetLastError, HANDLE, HINSTANCE, HWND, NTSTATUS,
    STATUS_SHARING_VIOLATION, SetLastError,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_EXECUTE, FILE_NAME_NORMALIZED, FILE_NAME_OPENED, FILE_READ_ATTRIBUTES, FILE_READ_DATA,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_DISK, GetFileType,
    GetFinalPathNameByHandleW, SYNCHRONIZE, WriteFile,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows_sys::core::{BOOL, w};

type CreateFile = unsafe extern "system" fn(
    *mut HANDLE,
    u32,
    *const OBJECT_ATTRIBUTES,
    *mut IO_STATUS_BLOCK,
    *const i64,
    u32,
    u32,
    u32,
    u32,
    *const c_void,
    u32,
) -> NTSTATUS;
type OpenFile = unsafe extern "system" fn(
    *mut HANDLE,
    u32,
    *const OBJECT_ATTRIBUTES,
    *mut IO_STATUS_BLOCK,
    u32,
    u32,
) -> NTSTATUS;

unsafe extern "system" {
    fn DetourFinishHelperProcess(window: HWND, instance: HINSTANCE, command: *mut u8, show: i32);
}

static_detour! {
    static CREATE_FILE: CreateFile;
    static OPEN_FILE: OpenFile;
}

static JOURNAL: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static INPUTS: OnceLock<Mutex<(File, File)>> = OnceLock::new();
const FILE_CONTENT_ACCESS: u32 = GENERIC_ALL | GENERIC_READ | FILE_READ_DATA | FILE_EXECUTE;
thread_local! { static OBSERVING: Cell<bool> = const { Cell::new(false) }; }

// The MSVC worker and observed compiler share an architecture. Detours still requires
// the helper export for the PE import entry, even without a cross-bitness helper.
#[unsafe(no_mangle)]
unsafe extern "system" fn ForgeDetourHelper(
    window: HWND,
    instance: HINSTANCE,
    command: *mut u8,
    show: i32,
) {
    unsafe { DetourFinishHelperProcess(window, instance, command, show) };
}

#[unsafe(no_mangle)]
extern "system" fn DllMain(_instance: HINSTANCE, reason: u32, _reserved: *mut c_void) -> BOOL {
    if reason != DLL_PROCESS_ATTACH || windows_detours::is_helper_process() {
        return 1;
    }
    let Some(payload) = find_payload_ex(&JOURNAL_HANDLE) else {
        return 0;
    };
    let handle = |bytes: &[u8]| u64::from_le_bytes(bytes.try_into().unwrap()) as usize as HANDLE;
    let journal = match payload.len() {
        24 => {
            // The payload carries distinct handles duplicated into this compiler process.
            let requests = unsafe { File::from_raw_handle(handle(&payload[8..16])) };
            let replies = unsafe { File::from_raw_handle(handle(&payload[16..24])) };
            let _ = INPUTS.set(Mutex::new((requests, replies)));
            handle(&payload[..8])
        }
        8 => handle(payload),
        _ => return 0,
    };
    if windows_detours::restore_after_with().is_err() || install().is_err() {
        return 0;
    }
    JOURNAL.store(journal, Ordering::Release);
    i32::from(write_record(journal, &[0]))
}

fn install() -> Result<(), ()> {
    // ntdll is already loaded. Resolve the entry points without loading another DLL
    // under the loader lock. Our compiler's primary thread is still starting up.
    unsafe {
        let ntdll = GetModuleHandleW(w!("ntdll.dll"));
        if ntdll.is_null() {
            return Err(());
        }
        let create = GetProcAddress(ntdll, c"NtCreateFile".as_ptr().cast()).ok_or(())?;
        let open = GetProcAddress(ntdll, c"NtOpenFile".as_ptr().cast()).ok_or(())?;
        CREATE_FILE.initialize(create as *mut c_void, create_file as *mut c_void);
        OPEN_FILE.initialize(open as *mut c_void, open_file as *mut c_void);
        let mut transaction = Transaction::new().map_err(|_| ())?;
        transaction.update_current_thread().map_err(|_| ())?;
        transaction.attach(&CREATE_FILE).map_err(|_| ())?;
        transaction.attach(&OPEN_FILE).map_err(|_| ())?;
        transaction.commit().map_err(|_| ())
    }
}

unsafe extern "system" fn create_file(
    file: *mut HANDLE,
    access: u32,
    attributes: *const OBJECT_ATTRIBUTES,
    status_block: *mut IO_STATUS_BLOCK,
    allocation: *const i64,
    flags: u32,
    share: u32,
    disposition: u32,
    options: u32,
    extended_attributes: *const c_void,
    extended_size: u32,
) -> NTSTATUS {
    // Detours replaces the original slot with a same-signature trampoline.
    unsafe {
        let original: CreateFile = mem::transmute(CREATE_FILE.get_original());
        let open = || {
            original(
                file,
                access,
                attributes,
                status_block,
                allocation,
                flags,
                share,
                disposition,
                options,
                extended_attributes,
                extended_size,
            )
        };
        let mut status = open();
        if disposition == FILE_OPEN && provide_input(attributes, access, status) {
            status = open();
        }
        observe(file, access, status);
        status
    }
}

unsafe extern "system" fn open_file(
    file: *mut HANDLE,
    access: u32,
    attributes: *const OBJECT_ATTRIBUTES,
    status_block: *mut IO_STATUS_BLOCK,
    share: u32,
    options: u32,
) -> NTSTATUS {
    unsafe {
        let original: OpenFile = mem::transmute(OPEN_FILE.get_original());
        let open = || original(file, access, attributes, status_block, share, options);
        let mut status = open();
        if provide_input(attributes, access, status) {
            status = open();
        }
        observe(file, access, status);
        status
    }
}

unsafe fn provide_input(
    attributes: *const OBJECT_ATTRIBUTES,
    access: u32,
    status: NTSTATUS,
) -> bool {
    if status != STATUS_SHARING_VIOLATION || access & FILE_CONTENT_ACCESS == 0 {
        return false;
    }
    let Some(pipes) = INPUTS.get() else {
        return false;
    };
    without_recursion(|| unsafe {
        // On a guarded input, metadata access succeeds without granting access to its bytes.
        let open: OpenFile = mem::transmute(OPEN_FILE.get_original());
        let mut file = ptr::null_mut();
        let mut io = IO_STATUS_BLOCK::default();
        let status = open(
            &mut file,
            FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            attributes,
            &mut io,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_SYNCHRONOUS_IO_NONALERT,
        );
        if status < 0 {
            return false;
        }
        let path = with_file_path(file, FILE_NAME_NORMALIZED, |path| {
            let Ok(mut pipes) = pipes.lock() else {
                return false;
            };
            let (request, reply) = &mut *pipes;
            request_input(request, reply, &path[..path.len() - 1]).unwrap_or(false)
        });
        let _ = CloseHandle(file);
        path
    })
}

unsafe fn observe(file: *mut HANDLE, access: u32, status: NTSTATUS) {
    if status < 0 || file.is_null() || access & FILE_CONTENT_ACCESS == 0 {
        return;
    }
    let journal = JOURNAL.load(Ordering::Acquire);
    if journal.is_null() {
        return;
    }
    without_recursion(|| {
        with_file_path(unsafe { *file }, FILE_NAME_OPENED, |path| {
            write_record(journal, path)
        })
    });
}

fn without_recursion(action: impl FnOnce() -> bool) -> bool {
    let saved_error = unsafe { GetLastError() };
    let result = OBSERVING
        .try_with(|observing| {
            if observing.replace(true) {
                return false;
            }
            let result = action();
            observing.set(false);
            result
        })
        .unwrap_or(false);
    unsafe { SetLastError(saved_error) };
    result
}

fn with_file_path(file: HANDLE, flags: u32, action: impl FnOnce(&[u16]) -> bool) -> bool {
    // Query the opened handle so relative opens and NT pathname aliases report the same path.
    if unsafe { GetFileType(file) } != FILE_TYPE_DISK {
        return false;
    }
    let mut small = [0; 512];
    let path_len = |buffer: &mut [u16]| unsafe {
        GetFinalPathNameByHandleW(file, buffer.as_mut_ptr(), buffer.len() as u32, flags) as usize
    };
    let len = path_len(&mut small);
    if len > 0 && len < small.len() {
        return action(&small[..=len]);
    } else if len >= small.len() && len <= 32_768 {
        let mut large = vec![0; len + 1];
        let len = path_len(&mut large);
        if len > 0 && len < large.len() {
            return action(&large[..=len]);
        }
    }
    false
}

fn write_record(journal: HANDLE, units: &[u16]) -> bool {
    let len = mem::size_of_val(units) as u32;
    let mut written = 0;
    // The worker duplicated a synchronous file handle. One write records an entire path.
    let success = unsafe {
        WriteFile(
            journal,
            units.as_ptr().cast(),
            len,
            &mut written,
            ptr::null_mut(),
        )
    };
    success != 0 && written == len
}
