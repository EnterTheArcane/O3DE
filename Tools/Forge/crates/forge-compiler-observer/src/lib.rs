// SPDX-License-Identifier: Apache-2.0 OR MIT

#![cfg(windows)]

use std::cell::Cell;
use std::ffi::c_void;
use std::mem;
use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};

use forge_process::file_observation::JOURNAL_HANDLE;
use windows_detours::{Transaction, find_payload_ex, static_detour};
use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Win32::Foundation::{
    GENERIC_ALL, GENERIC_READ, GetLastError, HANDLE, HINSTANCE, HWND, NTSTATUS, SetLastError,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_NAME_OPENED, FILE_READ_DATA, FILE_TYPE_DISK, GetFileType, GetFinalPathNameByHandleW,
    WriteFile,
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
    let Some(handle) = find_payload_ex(&JOURNAL_HANDLE).and_then(|bytes| bytes.try_into().ok())
    else {
        return 0;
    };
    let journal = u64::from_le_bytes(handle) as usize as HANDLE;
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
        let status = original(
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
        );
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
        let status = original(file, access, attributes, status_block, share, options);
        observe(file, access, status);
        status
    }
}

unsafe fn observe(file: *mut HANDLE, access: u32, status: NTSTATUS) {
    if status < 0 || file.is_null() || access & (GENERIC_ALL | GENERIC_READ | FILE_READ_DATA) == 0 {
        return;
    }
    let journal = JOURNAL.load(Ordering::Acquire);
    if journal.is_null() {
        return;
    }
    let saved_error = unsafe { GetLastError() };
    let _ = OBSERVING.try_with(|observing| {
        if !observing.replace(true) {
            record(journal, unsafe { *file });
            observing.set(false);
        }
    });
    unsafe { SetLastError(saved_error) };
}

fn record(journal: HANDLE, file: HANDLE) {
    // Query the opened handle so relative opens and NT pathname aliases report the same path.
    if unsafe { GetFileType(file) } != FILE_TYPE_DISK {
        return;
    }
    let mut small = [0; 512];
    let path_len = |buffer: &mut [u16]| unsafe {
        GetFinalPathNameByHandleW(
            file,
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            FILE_NAME_OPENED,
        ) as usize
    };
    let len = path_len(&mut small);
    if len > 0 && len < small.len() {
        write_record(journal, &small[..=len]);
    } else if len >= small.len() && len <= 32_768 {
        let mut large = vec![0; len + 1];
        let len = path_len(&mut large);
        if len > 0 && len < large.len() {
            write_record(journal, &large[..=len]);
        }
    }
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
