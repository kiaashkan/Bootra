//! BootraMount: WinPE startup helper and ISO mounter.
//!
//!   BootraMount.exe --start
//! Runs the whole WinPE startup flow with no console window at any
//! point (this is a GUI-subsystem binary; winpeshl.ini launches it
//! directly, so no cmd window is ever created): wpeinit, find the
//! Bootra partitions, read the chosen ISO from the GRUB environment
//! block, mount it (native Virtual Disk API, ImDisk driver as
//! fallback), launch Windows Setup and wait for it. Partition
//! search does not rely on drive letters: after scanning letters
//! it enumerates volume GUID paths (the hidden FAT32 boot
//! partition has no letter on the host, and Windows 7 PE may not
//! assign it one - on real hardware that produced "Bootra boot
//! partition not found" while Windows 10 PE worked), retries for
//! a bounded time while USB volumes enumerate, and assigns a
//! letter to a letterless volume where possible. The ImDisk
//! files for this architecture are also embedded in this binary,
//! so the Windows 7 mount fallback installs only those embedded
//! copies, never files from the writable USB (v0.7.6). When
//! Setup closes, a dialog asks whether to restart or shut down
//! (or start Setup again). Errors are shown in a dialog, never in
//! a console, followed by the same restart/shut-down choice.
//!
//!   BootraMount.exe <path-to-iso>
//! Mounts one ISO and writes the assigned drive letter to stdout
//! (errors to stderr, with a nonzero exit code). This is a
//! GUI-subsystem binary, so no console window is created for it:
//! that output is only visible if the caller supplied an inherited
//! or redirected stdout/stderr handle.
//!
//! Built for x86_64 and i686; embedded in Bootra.exe, written to the
//! USB boot partition, and injected into boot.wim by wimboot (both
//! architectures; winpeshl.ini lists both and the wrong-architecture
//! one simply fails to launch). No dependencies.
//!
//! Windows 7 compatibility: this file is deliberately core-only
//! Rust (#![no_std], no allocator crate, fixed/heap buffers via
//! HeapAlloc, Win32 APIs only). The previous std-based build
//! imported Windows 8+/10+ APIs from the current Rust std
//! (bcryptprimitives ProcessPrng, api-ms-win-core-synch
//! WaitOnAddress, ...), so it could not even launch in Windows
//! 7/8 PE and Windows 7 ISO boot was broken. Every API imported
//! here exists in Windows 7; the Virtual Disk API is loaded
//! dynamically so a PE without it (or where ISO attach is not
//! supported, as on Windows 7) falls back to ImDisk instead of
//! failing to start. Build with build-helper.py in this folder,
//! which also verifies the import table of both binaries.

#![cfg_attr(windows, no_std)]
#![cfg_attr(windows, no_main)]

#[cfg(windows)]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    unsafe { imp::exit_process(3) }
}

// Stack probing for large frames on x86_64 (the compiler emits
// calls to ___chkstk_ms; there is no CRT to provide it).
#[cfg(all(windows, target_arch = "x86_64"))]
core::arch::global_asm!(
    ".globl ___chkstk_ms",
    "___chkstk_ms:",
    "push rcx",
    "push rax",
    "cmp rax, 0x1000",
    "lea rcx, [rsp + 24]",
    "jb 2f",
    "1:",
    "sub rcx, 0x1000",
    "or qword ptr [rcx], 0",
    "sub rax, 0x1000",
    "cmp rax, 0x1000",
    "ja 1b",
    "2:",
    "pop rax",
    "pop rcx",
    "ret",
);

#[cfg(windows)]
mod imp {
    use core::ffi::c_void;
    use core::sync::atomic::{AtomicI32, Ordering};

    pub type Handle = *mut c_void;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const INVALID_HANDLE: isize = -1;

    // ------------------------------------------------------------------
    // Win32 imports. Every one of these exists in Windows 7.
    // (build-helper.py verifies this list against the built
    // binaries' import tables.)
    // ------------------------------------------------------------------

    extern "system" {
        // kernel32
        fn ExitProcess(code: u32) -> !;
        fn GetLogicalDrives() -> u32;
        fn CloseHandle(handle: Handle) -> i32;
        fn Sleep(ms: u32);
        fn GetCurrentProcessId() -> u32;
        fn GetCurrentProcess() -> Handle;
        fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> Handle;
        fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
        fn GetModuleHandleW(name: *const u16) -> Handle;
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            security: *mut c_void,
            disposition: u32,
            flags: u32,
            template: Handle,
        ) -> Handle;
        fn ReadFile(
            file: Handle,
            buffer: *mut c_void,
            bytes_to_read: u32,
            bytes_read: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn GetFileAttributesW(name: *const u16) -> u32;
        fn CreateProcessW(
            application: *const u16,
            command_line: *mut u16,
            process_security: *mut c_void,
            thread_security: *mut c_void,
            inherit_handles: i32,
            flags: u32,
            environment: *mut c_void,
            current_directory: *const u16,
            startup_info: *mut StartupInfoW,
            process_info: *mut ProcessInfo,
        ) -> i32;
        fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
        fn GetExitCodeProcess(process: Handle, exit_code: *mut u32) -> i32;
        fn GetCommandLineW() -> *mut u16;
        fn GetEnvironmentVariableW(name: *const u16, buffer: *mut u16, size: u32) -> u32;
        fn GetModuleFileNameW(module: Handle, buffer: *mut u16, size: u32) -> u32;
        fn GetStdHandle(which: i32) -> Handle;
        fn WriteFile(
            file: Handle,
            buffer: *const c_void,
            bytes_to_write: u32,
            bytes_written: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn LoadLibraryW(name: *const u16) -> Handle;
        fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
        fn GetLastError() -> u32;
        fn SetErrorMode(mode: u32) -> u32;
        fn FindFirstVolumeW(volume_name: *mut u16, buffer_len: u32) -> Handle;
        fn FindNextVolumeW(find: Handle, volume_name: *mut u16, buffer_len: u32) -> i32;
        fn FindVolumeClose(find: Handle) -> i32;
        fn SetVolumeMountPointW(mount_point: *const u16, volume_name: *const u16) -> i32;
        fn GetVolumeInformationW(
            root: *const u16,
            volume_name: *mut u16,
            volume_name_size: u32,
            serial: *mut u32,
            max_component: *mut u32,
            flags: *mut u32,
            file_system_name: *mut u16,
            file_system_name_size: u32,
        ) -> i32;
        fn FindFirstFileW(pattern: *const u16, data: *mut FindDataW) -> Handle;
        fn FindNextFileW(find: Handle, data: *mut FindDataW) -> i32;
        fn FindClose(find: Handle) -> i32;
        fn CreateDirectoryW(path: *const u16, security: *mut c_void) -> i32;
        fn LocalFree(memory: Handle) -> Handle;
        fn GetProcessHeap() -> Handle;
        fn HeapAlloc(heap: Handle, flags: u32, bytes: usize) -> *mut c_void;
        fn HeapFree(heap: Handle, flags: u32, memory: *mut c_void) -> i32;

        // user32
        fn MessageBoxW(hwnd: Handle, text: *const u16, caption: *const u16, ty: u32) -> i32;
        fn RegisterClassW(class: *const WndClassW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Handle,
            menu: Handle,
            instance: Handle,
            param: *mut c_void,
        ) -> Handle;
        fn DefWindowProcW(hwnd: Handle, msg: u32, w_param: usize, l_param: isize) -> isize;
        fn GetMessageW(msg: *mut Msg, hwnd: Handle, min: u32, max: u32) -> i32;
        fn IsDialogMessageW(hwnd: Handle, msg: *mut Msg) -> i32;
        fn SetFocus(hwnd: Handle) -> Handle;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn PostQuitMessage(code: i32);
        fn DestroyWindow(hwnd: Handle) -> i32;
        fn ShowWindow(hwnd: Handle, cmd_show: i32) -> i32;
        fn SetForegroundWindow(hwnd: Handle) -> i32;
        fn GetSystemMetrics(index: i32) -> i32;
        fn LoadCursorW(instance: Handle, name: *const u16) -> Handle;
        fn SendMessageW(hwnd: Handle, msg: u32, w_param: usize, l_param: isize) -> isize;
        fn ExitWindowsEx(flags: u32, reason: u32) -> i32;

        // gdi32
        fn GetStockObject(index: i32) -> Handle;

        // advapi32
        fn RegCreateKeyExW(
            key: Handle,
            sub_key: *const u16,
            reserved: u32,
            class: *mut u16,
            options: u32,
            sam: u32,
            security: *mut c_void,
            result: *mut Handle,
            disposition: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            key: Handle,
            value_name: *const u16,
            reserved: u32,
            ty: u32,
            data: *const u8,
            data_len: u32,
        ) -> i32;
        fn RegCloseKey(key: Handle) -> i32;
        // Service Control Manager: sc.exe does NOT exist in the
        // Windows 7 install PE (proven on hardware v0.6.1:
        // "Could not run sc.exe ... error 2", ImDisk never
        // started, imdisk.exe exit 4 = driver not installed).
        // The service is created/started through these APIs.
        fn OpenSCManagerW(
            machine: *const u16,
            database: *const u16,
            access: u32,
        ) -> Handle;
        fn CreateServiceW(
            sc_manager: Handle,
            service_name: *const u16,
            display_name: *const u16,
            access: u32,
            service_type: u32,
            start_type: u32,
            error_control: u32,
            binary_path: *const u16,
            load_order_group: *const u16,
            tag_id: *mut u32,
            dependencies: *const u16,
            service_start_name: *const u16,
            password: *const u16,
        ) -> Handle;
        fn OpenServiceW(sc_manager: Handle, service_name: *const u16, access: u32) -> Handle;
        fn StartServiceW(service: Handle, argc: u32, argv: *const *const u16) -> i32;
        fn QueryServiceStatus(service: Handle, status: *mut ServiceStatus) -> i32;
        fn CloseServiceHandle(handle: Handle) -> i32;
        // Power fallback without shutdown.exe (not guaranteed in
        // install PE either): ExitWindowsEx + shutdown privilege.
        fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
        fn LookupPrivilegeValueW(
            system: *const u16,
            name: *const u16,
            luid: *mut Luid,
        ) -> i32;
        fn AdjustTokenPrivileges(
            token: Handle,
            disable_all: i32,
            new_state: *const TokenPrivileges,
            buffer_len: u32,
            previous: *mut TokenPrivileges,
            return_len: *mut u32,
        ) -> i32;

        // shell32
        fn CommandLineToArgvW(command_line: *const u16, num_args: *mut i32) -> *mut *mut u16;
    }

    pub unsafe fn exit_process(code: u32) -> ! {
        ExitProcess(code)
    }

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    struct ServiceStatus {
        service_type: u32,
        current_state: u32,
        controls_accepted: u32,
        win32_exit_code: u32,
        service_specific_exit_code: u32,
        check_point: u32,
        wait_hint: u32,
    }

    #[repr(C)]
    struct Luid {
        low: u32,
        high: i32,
    }

    #[repr(C)]
    struct TokenPrivileges {
        privilege_count: u32,
        luid: Luid,
        attributes: u32,
    }

    #[repr(C)]
    struct FindDataW {
        file_attributes: u32,
        creation_time: [u32; 2],
        last_access_time: [u32; 2],
        last_write_time: [u32; 2],
        file_size_high: u32,
        file_size_low: u32,
        reserved0: u32,
        reserved1: u32,
        file_name: [u16; 260],
        alternate_file_name: [u16; 14],
    }

    #[repr(C)]
    struct VirtualStorageType {
        device_id: u32,
        vendor_id: Guid,
    }

    #[repr(C)]
    // Full-size OPEN_VIRTUAL_DISK_PARAMETERS (version + union), zeroed.
    // A short struct / nonzero RWDepth for an ISO makes OpenVirtualDisk
    // fail with ERROR_INVALID_PARAMETER (87) on real WinPE.
    struct OpenParams {
        version: u32,
        rw_depth: u32,
        reserved: [u32; 6],
    }

    #[repr(C)]
    struct AttachParams {
        version: u32,
        reserved: [u32; 7],
    }

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[repr(C)]
    struct WndClassW {
        style: u32,
        lpfn_wnd_proc: Option<extern "system" fn(Handle, u32, usize, isize) -> isize>,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: Handle,
        h_icon: Handle,
        h_cursor: Handle,
        hbr_background: Handle,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
    }

    #[repr(C)]
    struct Msg {
        hwnd: Handle,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        pt_x: i32,
        pt_y: i32,
    }

    #[repr(C)]
    struct StartupInfoW {
        cb: u32,
        lp_reserved: *mut u16,
        lp_desktop: *mut u16,
        lp_title: *mut u16,
        dw_x: u32,
        dw_y: u32,
        dw_x_size: u32,
        dw_y_size: u32,
        dw_x_count_chars: u32,
        dw_y_count_chars: u32,
        dw_fill_attribute: u32,
        dw_flags: u32,
        w_show_window: u16,
        cb_reserved2: u16,
        lp_reserved2: *mut u8,
        h_std_input: Handle,
        h_std_output: Handle,
        h_std_error: Handle,
    }

    #[repr(C)]
    struct ProcessInfo {
        h_process: Handle,
        h_thread: Handle,
        dw_process_id: u32,
        dw_thread_id: u32,
    }

    // ------------------------------------------------------------------
    // Heap buffers (no allocator crate; process heap only)
    // ------------------------------------------------------------------

    /// Fixed-capacity heap buffer. For u16 it always keeps a NUL
    /// terminator at buf[len] so as_ptr() is a valid wide string.
    pub struct Buf<T: Copy> {
        ptr: *mut T,
        cap: usize,
        len: usize,
        truncated: bool,
    }

    impl<T: Copy> Buf<T> {
        fn new(cap: usize) -> Self {
            let bytes = cap * core::mem::size_of::<T>();
            let ptr = unsafe { HeapAlloc(GetProcessHeap(), 0, bytes) } as *mut T;
            if ptr.is_null() {
                unsafe { ExitProcess(5) }
            }
            Buf { ptr, cap, len: 0, truncated: false }
        }

        fn as_slice(&self) -> &[T] {
            unsafe { core::slice::from_raw_parts(self.ptr, self.len) }
        }

        fn push(&mut self, value: T) {
            // Keep one slot spare (the NUL terminator for u16).
            if self.len + 1 < self.cap {
                unsafe { *self.ptr.add(self.len) = value };
                self.len += 1;
            } else {
                self.truncated = true;
            }
        }

        fn clear(&mut self) {
            self.len = 0;
            self.truncated = false;
        }

        fn is_truncated(&self) -> bool {
            self.truncated
        }
    }

    impl<T: Copy> Drop for Buf<T> {
        fn drop(&mut self) {
            unsafe { HeapFree(GetProcessHeap(), 0, self.ptr as *mut c_void) };
        }
    }

    pub type WBuf = Buf<u16>;
    pub type BBuf = Buf<u8>;

    impl WBuf {
        fn with_cap(cap: usize) -> Self {
            let mut buf = Buf::new(cap);
            buf.terminate();
            buf
        }

        fn terminate(&mut self) {
            if self.len < self.cap {
                unsafe { *self.ptr.add(self.len) = 0 };
            }
        }

        fn push_u16(&mut self, value: u16) {
            self.push(value);
            self.terminate();
        }

        fn push_str(&mut self, text: &str) {
            for unit in text.encode_utf16() {
                self.push(unit);
            }
            self.terminate();
        }

        fn push_wide(&mut self, units: &[u16]) {
            for &unit in units {
                self.push(unit);
            }
            self.terminate();
        }

        fn push_buf(&mut self, other: &WBuf) {
            self.push_wide(other.as_slice());
        }

        fn push_char(&mut self, ch: char) {
            let mut tmp = [0u16; 2];
            self.push_wide(ch.encode_utf16(&mut tmp));
        }

        fn push_u32(&mut self, mut value: u32) {
            let mut digits = [0u16; 10];
            let mut count = 0;
            loop {
                digits[count] = b'0' as u16 + (value % 10) as u16;
                count += 1;
                value /= 10;
                if value == 0 {
                    break;
                }
            }
            while count > 0 {
                count -= 1;
                self.push(digits[count]);
            }
            self.terminate();
        }

        /// Decodes UTF-8 bytes (e.g. an ISO path from grubenv)
        /// into wide units, optionally turning '/' into '\\'.
        fn push_utf8(&mut self, bytes: &[u8], slash_to_backslash: bool) {
            let mut i = 0;
            while i < bytes.len() {
                let byte = bytes[i];
                let (mut code, width) = if byte < 0x80 {
                    (byte as u32, 1)
                } else if byte & 0xE0 == 0xC0 {
                    ((byte & 0x1F) as u32, 2)
                } else if byte & 0xF0 == 0xE0 {
                    ((byte & 0x0F) as u32, 3)
                } else if byte & 0xF8 == 0xF0 {
                    ((byte & 0x07) as u32, 4)
                } else {
                    (0xFFFD, 1)
                };
                let mut valid = width == 1 || i + width <= bytes.len();
                if valid && width > 1 {
                    for k in 1..width {
                        let cont = bytes[i + k];
                        if cont & 0xC0 != 0x80 {
                            valid = false;
                            break;
                        }
                        code = (code << 6) | (cont & 0x3F) as u32;
                    }
                }
                if !valid {
                    code = 0xFFFD;
                    i += 1;
                } else {
                    i += width;
                }
                if slash_to_backslash && code == '/' as u32 {
                    code = '\\' as u32;
                }
                if code < 0x10000 {
                    self.push(code as u16);
                } else {
                    let v = code - 0x10000;
                    self.push(0xD800 + (v >> 10) as u16);
                    self.push(0xDC00 + (v & 0x3FF) as u16);
                }
            }
            self.terminate();
        }

        fn as_ptr(&self) -> *const u16 {
            self.ptr
        }

        fn is_empty(&self) -> bool {
            self.len == 0
        }

        fn dup(&self) -> WBuf {
            let mut copy = WBuf::with_cap(self.cap);
            copy.push_wide(self.as_slice());
            copy
        }

        fn eq_ascii_ignore_case(&self, text: &str) -> bool {
            wide_eq_ascii_ignore_case(self.as_slice(), text)
        }

        fn truncate(&mut self, len: usize) {
            if len < self.len {
                self.len = len;
                self.terminate();
            }
        }
    }

    impl BBuf {
        fn with_cap(cap: usize) -> Self {
            Buf::new(cap)
        }

        fn push_bytes(&mut self, bytes: &[u8]) {
            for &byte in bytes {
                self.push(byte);
            }
        }

        fn push_utf8_wide(&mut self, units: &[u16]) {
            let mut i = 0;
            while i < units.len() {
                let unit = units[i] as u32;
                let code = if (0xD800..0xDC00).contains(&unit)
                    && i + 1 < units.len()
                    && (0xDC00..0xE000).contains(&(units[i + 1] as u32))
                {
                    i += 2;
                    0x10000 + ((unit - 0xD800) << 10) + (units[i - 1] as u32 - 0xDC00)
                } else {
                    i += 1;
                    unit
                };
                let mut tmp = [0u8; 4];
                let encoded = char::from_u32(code)
                    .unwrap_or('\u{FFFD}')
                    .encode_utf8(&mut tmp);
                self.push_bytes(encoded.as_bytes());
            }
        }
    }

    fn wide_eq_ascii_ignore_case(units: &[u16], text: &str) -> bool {
        if units.len() != text.len() {
            return false;
        }
        units
            .iter()
            .zip(text.bytes())
            .all(|(&unit, byte)| unit < 128 && (unit as u8).eq_ignore_ascii_case(&byte))
    }

    fn w(text: &str) -> WBuf {
        let mut buf = WBuf::with_cap(32768);
        buf.push_str(text);
        buf
    }

    fn msg_buf() -> WBuf {
        WBuf::with_cap(2048)
    }

    /// Joins a base path ("E:\\" or "E:\\dir") with a relative
    /// component that may itself contain backslashes.
    fn path_join(base: &WBuf, rel: &str) -> WBuf {
        let mut out = WBuf::with_cap(32768);
        out.push_buf(base);
        let needs_sep =
            !out.is_empty() && out.as_slice()[out.len - 1] != '\\' as u16 && !rel.starts_with('\\');
        if needs_sep {
            out.push_str("\\");
        }
        out.push_str(rel.trim_start_matches('\\'));
        out
    }

    fn root_path(letter: u8) -> WBuf {
        let mut out = WBuf::with_cap(32768);
        out.push_u16(letter as u16);
        out.push_str(":\\");
        out
    }

    fn file_exists(path: &WBuf) -> bool {
        let attrs = unsafe { GetFileAttributesW(path.as_ptr()) };
        attrs != u32::MAX && attrs & 0x10 == 0 // not a directory
    }

    fn read_file(path: &WBuf) -> Option<BBuf> {
        const GENERIC_READ: u32 = 0x8000_0000;
        const FILE_SHARE_READ: u32 = 0x0000_0001;
        const OPEN_EXISTING: u32 = 3;
        let file = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ,
                core::ptr::null_mut(),
                OPEN_EXISTING,
                0x80,
                core::ptr::null_mut(),
            )
        };
        if file as isize == INVALID_HANDLE {
            return None;
        }
        let mut out = BBuf::with_cap(16384);
        let mut chunk = [0u8; 2048];
        loop {
            let mut read: u32 = 0;
            let ok = unsafe {
                ReadFile(
                    file,
                    chunk.as_mut_ptr() as *mut c_void,
                    chunk.len() as u32,
                    &mut read,
                    core::ptr::null_mut(),
                )
            };
            if ok == 0 || read == 0 {
                break;
            }
            out.push_bytes(&chunk[..read as usize]);
            if out.len + 1 >= out.cap {
                break;
            }
        }
        unsafe { CloseHandle(file) };
        Some(out)
    }

    /// Writes bytes to a file, replacing it. Used for the embedded
    /// ImDisk files so the Windows 7 fallback does not depend on
    /// reading them from the boot partition.
    fn write_file_bytes(path: &WBuf, bytes: &[u8]) -> Result<(), u32> {
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const CREATE_ALWAYS: u32 = 2;
        let file = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_WRITE,
                0,
                core::ptr::null_mut(),
                CREATE_ALWAYS,
                0x80,
                core::ptr::null_mut(),
            )
        };
        if file as isize == INVALID_HANDLE {
            return Err(unsafe { GetLastError() });
        }
        let mut offset = 0usize;
        let mut result = Ok(());
        while offset < bytes.len() {
            let mut written: u32 = 0;
            let chunk = core::cmp::min(bytes.len() - offset, 65536);
            let ok = unsafe {
                WriteFile(
                    file,
                    bytes[offset..].as_ptr() as *const c_void,
                    chunk as u32,
                    &mut written,
                    core::ptr::null_mut(),
                )
            };
            if ok == 0 || written == 0 {
                result = Err(unsafe { GetLastError() });
                break;
            }
            offset += written as usize;
        }
        unsafe { CloseHandle(file) };
        result
    }

    /// Iterates lines of a byte buffer without the line ending.
    fn for_each_line(bytes: &[u8], mut f: impl FnMut(&[u8]) -> bool) {
        let mut start = 0;
        let mut i = 0;
        while i <= bytes.len() {
            if i == bytes.len() || bytes[i] == b'\n' {
                let mut line = &bytes[start..i];
                if line.last() == Some(&b'\r') {
                    line = &line[..line.len() - 1];
                }
                if !f(line) {
                    return;
                }
                start = i + 1;
            }
            i += 1;
        }
    }

    fn trim_ascii(mut bytes: &[u8]) -> &[u8] {
        while let Some((&first, rest)) = bytes.split_first() {
            if first == b' ' || first == b'\t' || first == b'\r' {
                bytes = rest;
            } else {
                break;
            }
        }
        while let Some((&last, rest)) = bytes.split_last() {
            if last == b' ' || last == b'\t' || last == b'\r' {
                bytes = rest;
            } else {
                break;
            }
        }
        bytes
    }

    // ------------------------------------------------------------------
    // Child processes (always hidden: no console ever appears)
    // ------------------------------------------------------------------

    fn append_quoted(out: &mut WBuf, arg: &WBuf) {
        out.push_str("\"");
        let units = arg.as_slice();
        let mut backslashes = 0usize;
        for &unit in units {
            if unit == '\\' as u16 {
                backslashes += 1;
            } else if unit == '"' as u16 {
                for _ in 0..backslashes * 2 + 1 {
                    out.push_str("\\");
                }
                out.push_str("\"");
                backslashes = 0;
            } else {
                for _ in 0..backslashes {
                    out.push_str("\\");
                }
                backslashes = 0;
                out.push_u16(unit);
            }
        }
        for _ in 0..backslashes * 2 {
            out.push_str("\\");
        }
        out.push_str("\"");
    }

    /// Runs a program hidden and waits for it. Ok(exit code), or
    /// Err(GetLastError) if it could not be started.
    fn run_hidden(program: &WBuf, args: &[&WBuf]) -> Result<u32, u32> {
        let mut command_line = WBuf::with_cap(8192);
        append_quoted(&mut command_line, program);
        for arg in args {
            command_line.push_str(" ");
            append_quoted(&mut command_line, arg);
        }
        let mut startup: StartupInfoW = unsafe { core::mem::zeroed() };
        startup.cb = core::mem::size_of::<StartupInfoW>() as u32;
        let mut info: ProcessInfo = unsafe { core::mem::zeroed() };
        let ok = unsafe {
            CreateProcessW(
                core::ptr::null(),
                command_line.ptr,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                0,
                CREATE_NO_WINDOW,
                core::ptr::null_mut(),
                core::ptr::null(),
                &mut startup,
                &mut info,
            )
        };
        if ok == 0 {
            return Err(unsafe { GetLastError() });
        }
        unsafe {
            WaitForSingleObject(info.h_process, u32::MAX);
            let mut code: u32 = 0;
            GetExitCodeProcess(info.h_process, &mut code);
            CloseHandle(info.h_thread);
            CloseHandle(info.h_process);
            Ok(code)
        }
    }

    fn system32() -> WBuf {
        let name = w("SYSTEMROOT");
        let mut root = WBuf::with_cap(32768);
        let len = unsafe { GetEnvironmentVariableW(name.as_ptr(), root.ptr, root.cap as u32) };
        if len == 0 || len as usize >= root.cap {
            root.clear();
            root.push_str("X:\\Windows");
        } else {
            root.len = len as usize;
            root.terminate();
        }
        path_join(&root, "System32")
    }

    fn exe_dir() -> Option<WBuf> {
        let mut path = WBuf::with_cap(32768);
        let len = unsafe { GetModuleFileNameW(core::ptr::null_mut(), path.ptr, path.cap as u32) };
        if len == 0 || len as usize >= path.cap {
            return None;
        }
        path.len = len as usize;
        path.terminate();
        let mut cut = None;
        for (i, &unit) in path.as_slice().iter().enumerate() {
            if unit == '\\' as u16 {
                cut = Some(i);
            }
        }
        path.truncate(cut?);
        Some(path)
    }

    // ------------------------------------------------------------------
    // Dialogs (the only user interface; there is no console)
    // ------------------------------------------------------------------

    fn error_dialog(message: &WBuf) {
        let caption = w("Bootra");
        // MB_OK | MB_ICONERROR | MB_SETFOREGROUND | MB_TOPMOST
        unsafe {
            MessageBoxW(
                core::ptr::null_mut(),
                message.as_ptr(),
                caption.as_ptr(),
                0x0000_0000 | 0x0000_0010 | 0x0001_0000 | 0x0004_0000,
            );
        }
    }

    fn error_dialog_str(message: &str) {
        error_dialog(&w(message));
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Choice {
        Restart,
        Shutdown,
        Third,
    }

    static DIALOG_RESULT: AtomicI32 = AtomicI32::new(0);

    // Button IDs deliberately avoid IDOK (1) and IDCANCEL (2):
    // IsDialogMessageW turns Enter into IDOK and Esc into IDCANCEL,
    // and Esc must never mean "Shut down".
    const ID_RESTART: i32 = 101;
    const ID_SHUTDOWN: i32 = 102;
    const ID_THIRD: i32 = 103;

    extern "system" fn dialog_proc(
        hwnd: Handle,
        msg: u32,
        w_param: usize,
        l_param: isize,
    ) -> isize {
        const WM_DESTROY: u32 = 0x0002;
        const WM_CLOSE: u32 = 0x0010;
        const WM_COMMAND: u32 = 0x0111;
        const IDOK: i32 = 1;
        const IDCANCEL: i32 = 2;
        match msg {
            WM_COMMAND => {
                let id = (w_param & 0xffff) as i32;
                // Enter (IDOK) activates the default Restart button;
                // Esc (IDCANCEL) behaves like the X button: the
                // prompt is shown again, so the user is never
                // stranded and never shut down by accident.
                let result = match id {
                    IDOK | ID_RESTART => 1,
                    ID_SHUTDOWN => 2,
                    ID_THIRD => 3,
                    IDCANCEL => 0,
                    _ => -1,
                };
                if result >= 0 {
                    DIALOG_RESULT.store(result, Ordering::SeqCst);
                    unsafe { DestroyWindow(hwnd) };
                    return 0;
                }
            }
            WM_CLOSE => {
                // Closing the prompt just shows it again: the user
                // must pick restart, shut down, or the third action.
                // There is no console to fall back to.
                DIALOG_RESULT.store(0, Ordering::SeqCst);
                unsafe { DestroyWindow(hwnd) };
                return 0;
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                return 0;
            }
            _ => {}
        }
        unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
    }

    /// Clean prompt with labelled buttons: Restart / Shut down /
    /// `third_label`. Loops if the window is closed with the X.
    fn prompt_dialog(text: &WBuf, third_label: &str) -> Choice {
        loop {
            match prompt_dialog_once(text, third_label) {
                Some(choice) => return choice,
                None => continue,
            }
        }
    }

    fn prompt_dialog_once(text: &WBuf, third_label: &str) -> Option<Choice> {
        const WS_OVERLAPPED: u32 = 0x0000_0000;
        const WS_CAPTION: u32 = 0x00c0_0000;
        const WS_SYSMENU: u32 = 0x0008_0000;
        const WS_VISIBLE: u32 = 0x1000_0000;
        const WS_CHILD: u32 = 0x4000_0000;
        const WS_TABSTOP: u32 = 0x0001_0000;
        const BS_DEFPUSHBUTTON: u32 = 0x0000_0001;
        const SS_LEFT: u32 = 0x0000_0000;
        const WS_EX_TOPMOST: u32 = 0x0000_0008;
        const COLOR_BTNFACE: usize = 15;
        const IDC_ARROW: usize = 32512;
        const DEFAULT_GUI_FONT: i32 = 17;
        const WM_SETFONT: u32 = 0x0030;

        let instance = unsafe { GetModuleHandleW(core::ptr::null()) };
        let class_name = w("BootraPrompt");
        let class = WndClassW {
            style: 0,
            lpfn_wnd_proc: Some(dialog_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: instance,
            h_icon: core::ptr::null_mut(),
            h_cursor: unsafe { LoadCursorW(core::ptr::null_mut(), IDC_ARROW as *const u16) },
            hbr_background: (COLOR_BTNFACE + 1) as Handle,
            lpsz_menu_name: core::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
        };
        unsafe { RegisterClassW(&class) };

        let width = 480;
        let height = 200;
        let screen_w = unsafe { GetSystemMetrics(0) };
        let screen_h = unsafe { GetSystemMetrics(1) };
        let x = if screen_w > width {
            (screen_w - width) / 2
        } else {
            0
        };
        let y = if screen_h > height {
            (screen_h - height) / 2
        } else {
            0
        };
        let title = w("Bootra");
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
                x,
                y,
                width,
                height,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                instance,
                core::ptr::null_mut(),
            )
        };
        if hwnd.is_null() {
            // Window creation failed: fall back to a message box
            // whose text spells out what Yes/No mean.
            let mut fallback = msg_buf();
            fallback.push_buf(text);
            fallback.push_str("\r\n\r\nYes = Restart\r\nNo = Shut down\r\nCancel = ");
            fallback.push_str(third_label);
            // MB_YESNOCANCEL | MB_ICONQUESTION | MB_SETFOREGROUND | MB_TOPMOST
            let rc = unsafe {
                MessageBoxW(
                    core::ptr::null_mut(),
                    fallback.as_ptr(),
                    title.as_ptr(),
                    0x0000_0003 | 0x0000_0020 | 0x0001_0000 | 0x0004_0000,
                )
            };
            return match rc {
                6 => Some(Choice::Restart),  // IDYES
                7 => Some(Choice::Shutdown), // IDNO
                2 => Some(Choice::Third),    // IDCANCEL
                _ => None,
            };
        }

        let font = unsafe { GetStockObject(DEFAULT_GUI_FONT) };
        let make_control = |class: &str,
                            label: &WBuf,
                            style: u32,
                            cx: i32,
                            cy: i32,
                            cw: i32,
                            ch: i32,
                            id: usize| {
            let class_w = w(class);
            let control = unsafe {
                CreateWindowExW(
                    0,
                    class_w.as_ptr(),
                    label.as_ptr(),
                    WS_CHILD | WS_VISIBLE | style,
                    cx,
                    cy,
                    cw,
                    ch,
                    hwnd,
                    id as Handle,
                    instance,
                    core::ptr::null_mut(),
                )
            };
            if !control.is_null() {
                unsafe { SendMessageW(control, WM_SETFONT, font as usize, 1) };
            }
            control
        };

        make_control("STATIC", text, SS_LEFT, 20, 18, width - 56, 72, 0);
        let button_w = 132;
        let button_y = height - 78;
        // & mnemonics (Alt+R / Alt+D / Alt+first letter of the
        // third label, e.g. Alt+S or Alt+T) plus Tab navigation
        // via IsDialogMessageW below: the prompt is fully usable
        // with the keyboard, not only the mouse.
        let restart_button = make_control(
            "BUTTON",
            &w("&Restart"),
            WS_TABSTOP | BS_DEFPUSHBUTTON,
            20,
            button_y,
            button_w,
            34,
            ID_RESTART as usize,
        );
        make_control(
            "BUTTON",
            &w("Shut &down"),
            WS_TABSTOP,
            164,
            button_y,
            button_w,
            34,
            ID_SHUTDOWN as usize,
        );
        let mut third = w("&");
        third.push_str(third_label);
        make_control(
            "BUTTON",
            &third,
            WS_TABSTOP,
            308,
            button_y,
            button_w,
            34,
            ID_THIRD as usize,
        );

        DIALOG_RESULT.store(0, Ordering::SeqCst);
        unsafe {
            ShowWindow(hwnd, 5); // SW_SHOW
            SetForegroundWindow(hwnd);
            // Default keyboard focus on Restart, matching the
            // default push button (Enter restarts).
            if !restart_button.is_null() {
                SetFocus(restart_button);
            }
            let mut msg = Msg {
                hwnd: core::ptr::null_mut(),
                message: 0,
                w_param: 0,
                l_param: 0,
                time: 0,
                pt_x: 0,
                pt_y: 0,
            };
            while GetMessageW(&mut msg, core::ptr::null_mut(), 0, 0) > 0 {
                // Dialog keyboard handling: Tab/arrow navigation,
                // mnemonics, Enter = default button, Esc = IDCANCEL
                // (handled above as "show the prompt again").
                // Alt+F4 still arrives as WM_CLOSE and likewise
                // re-shows the prompt.
                if IsDialogMessageW(hwnd, &mut msg) == 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        match DIALOG_RESULT.load(Ordering::SeqCst) {
            1 => Some(Choice::Restart),
            2 => Some(Choice::Shutdown),
            3 => Some(Choice::Third),
            _ => None,
        }
    }

    // ------------------------------------------------------------------
    // Power
    // ------------------------------------------------------------------

    /// Restarts or shuts down via wpeutil (present in every
    /// WinPE, including Windows 7 install PE), falling back to
    /// the ExitWindowsEx API. shutdown.exe is not assumed: it is
    /// not guaranteed in install PE (same class of bug as the
    /// missing sc.exe). On success this never returns to a
    /// prompt: it waits for the machine to go down. Returns an
    /// error message only if both methods failed.
    fn power(restart: bool) -> Result<(), WBuf> {
        let sys32 = system32();
        let wpeutil = path_join(&sys32, "wpeutil.exe");
        let action = w(if restart { "reboot" } else { "shutdown" });
        let mut last_error = msg_buf();
        match run_hidden(&wpeutil, &[&action]) {
            Ok(0) => {
                // Reboot/shutdown is under way; wait for it instead
                // of exiting (exiting would let winpeshl move on).
                for _ in 0..120 {
                    unsafe { Sleep(1000) };
                }
                last_error.push_str("wpeutil did not ");
                last_error.push_str(if restart { "restart" } else { "shut down" });
                last_error.push_str(" the computer.");
            }
            Ok(code) => {
                last_error.push_str("wpeutil ");
                last_error.push_str(if restart { "reboot" } else { "shutdown" });
                last_error.push_str(" failed (exit code: ");
                last_error.push_u32(code);
                last_error.push_str(").");
            }
            Err(code) => {
                last_error.push_str("Could not run wpeutil: error ");
                last_error.push_u32(code);
            }
        }
        // API fallback: enable SeShutdownPrivilege, then
        // ExitWindowsEx. No external program involved.
        const TOKEN_ADJUST_PRIVILEGES: u32 = 0x0020;
        const TOKEN_QUERY: u32 = 0x0008;
        const SE_PRIVILEGE_ENABLED: u32 = 0x0000_0002;
        const EWX_REBOOT: u32 = 0x0000_0002;
        const EWX_POWEROFF: u32 = 0x0000_0008;
        const EWX_FORCE: u32 = 0x0000_0004;
        let mut token: Handle = core::ptr::null_mut();
        let mut privilege_ok = false;
        if unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                &mut token,
            )
        } != 0
        {
            let mut luid = Luid { low: 0, high: 0 };
            let priv_name = w("SeShutdownPrivilege");
            if unsafe {
                LookupPrivilegeValueW(core::ptr::null(), priv_name.as_ptr(), &mut luid)
            } != 0
            {
                let privileges = TokenPrivileges {
                    privilege_count: 1,
                    luid,
                    attributes: SE_PRIVILEGE_ENABLED,
                };
                privilege_ok = unsafe {
                    AdjustTokenPrivileges(
                        token,
                        0,
                        &privileges,
                        core::mem::size_of::<TokenPrivileges>() as u32,
                        core::ptr::null_mut(),
                        core::ptr::null_mut(),
                    )
                } != 0;
            }
            unsafe { CloseHandle(token) };
        }
        let flags = EWX_FORCE | if restart { EWX_REBOOT } else { EWX_POWEROFF };
        if privilege_ok && unsafe { ExitWindowsEx(flags, 0) } != 0 {
            for _ in 0..120 {
                unsafe { Sleep(1000) };
            }
            last_error.push_str("\r\nExitWindowsEx also did not ");
            last_error.push_str(if restart { "restart" } else { "shut down" });
            last_error.push_str(" the computer.");
            return Err(last_error);
        }
        last_error.push_str("\r\nExitWindowsEx fallback failed: error ");
        last_error.push_u32(unsafe { GetLastError() });
        Err(last_error)
    }

    /// Shows the restart prompt until the user picks the third
    /// action; restart/shut-down failures are reported in a dialog
    /// and the prompt is shown again. Never returns to a console.
    fn prompt_until_third(text: &WBuf, third_label: &str) {
        loop {
            match prompt_dialog(text, third_label) {
                Choice::Third => return,
                Choice::Restart => {
                    if let Err(e) = power(true) {
                        error_dialog(&e);
                    }
                }
                Choice::Shutdown => {
                    if let Err(e) = power(false) {
                        error_dialog(&e);
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // ISO mounting
    // ------------------------------------------------------------------

    const DEVICE_ISO: u32 = 1;
    const ACCESS_READ: u32 = 0x000d_0000; // VIRTUAL_DISK_ACCESS_READ
    const ATTACH_READ_ONLY: u32 = 0x0000_0001;
    const ATTACH_PERMANENT_LIFETIME: u32 = 0x0000_0004;

    type OpenVirtualDiskFn = unsafe extern "system" fn(
        *const VirtualStorageType,
        *const u16,
        u32,
        u32,
        *const OpenParams,
        *mut Handle,
    ) -> u32;
    type DetachVirtualDiskFn = unsafe extern "system" fn(Handle, u32, u32) -> u32;
    type AttachVirtualDiskFn = unsafe extern "system" fn(
        Handle,
        *const c_void,
        u32,
        u32,
        *const AttachParams,
        *mut c_void,
    ) -> u32;

    struct VirtDisk {
        open: OpenVirtualDiskFn,
        detach: DetachVirtualDiskFn,
        attach: AttachVirtualDiskFn,
    }

    /// Loads virtdisk.dll dynamically: a static import would stop
    /// the helper from launching at all in a PE that lacks the DLL,
    /// and on Windows 7 the ISO attach itself is unsupported, so
    /// any failure here must simply lead to the ImDisk fallback.
    fn load_virtdisk() -> Option<VirtDisk> {
        let dll_name = w("virtdisk.dll");
        let module = unsafe { LoadLibraryW(dll_name.as_ptr()) };
        if module.is_null() {
            return None;
        }
        // The module is deliberately never freed: the function
        // pointers stay valid for the life of the process.
        unsafe {
            let open = GetProcAddress(module, b"OpenVirtualDisk\0".as_ptr());
            let detach = GetProcAddress(module, b"DetachVirtualDisk\0".as_ptr());
            let attach = GetProcAddress(module, b"AttachVirtualDisk\0".as_ptr());
            if open.is_null() || detach.is_null() || attach.is_null() {
                return None;
            }
            Some(VirtDisk {
                open: core::mem::transmute(open),
                detach: core::mem::transmute(detach),
                attach: core::mem::transmute(attach),
            })
        }
    }

    fn drive_has_setup(letter: u8) -> bool {
        let root = root_path(letter);
        file_exists(&path_join(&root, "setup.exe"))
            || file_exists(&path_join(&root, "sources\\setup.exe"))
            || file_exists(&path_join(&root, "x64\\setup.exe"))
            || file_exists(&path_join(&root, "x86\\setup.exe"))
    }

    /// A native ISO mount whose virtual-disk handle is still open,
    /// so the caller can either keep the mount (close the handle;
    /// ATTACH_PERMANENT_LIFETIME keeps the drive letter) or detach
    /// it before falling back to ImDisk.
    struct NativeMount {
        letter: char,
        handle: Handle,
        detach: DetachVirtualDiskFn,
    }

    impl NativeMount {
        fn keep(self) -> char {
            unsafe { CloseHandle(self.handle) };
            self.letter
        }

        /// Detaches the mount; returns the DetachVirtualDisk code
        /// (0 on success) so a failure can be reported instead of
        /// silently leaving a duplicate mount behind.
        fn detach(self) -> u32 {
            let rc = unsafe { (self.detach)(self.handle, 0, 0) };
            unsafe { CloseHandle(self.handle) };
            rc
        }
    }

    fn mount_iso_native(iso: &WBuf) -> Result<NativeMount, WBuf> {
        if !file_exists(iso) {
            let mut message = msg_buf();
            message.push_str("ISO not found: ");
            message.push_buf(iso);
            return Err(message);
        }
        let virtdisk = match load_virtdisk() {
            Some(v) => v,
            None => {
                let mut message = msg_buf();
                message.push_str("Virtual Disk API unavailable: error ");
                message.push_u32(unsafe { GetLastError() });
                return Err(message);
            }
        };
        let before = unsafe { GetLogicalDrives() };
        // Drives that already had Setup before mounting (e.g. an
        // extracted ISO on an internal disk) must never be reported
        // as the mounted ISO.
        let mut setup_before = 0u32;
        for i in 0..26u32 {
            if before & (1 << i) != 0 && drive_has_setup(b'A' + i as u8) {
                setup_before |= 1 << i;
            }
        }
        let storage = VirtualStorageType {
            device_id: DEVICE_ISO,
            vendor_id: Guid {
                data1: 0xEC98_4AEC,
                data2: 0xA0F9,
                data3: 0x47e9,
                data4: [0x90, 0x1F, 0x71, 0x41, 0x5A, 0x66, 0x34, 0x5B],
            },
        };
        let open_params = OpenParams {
            version: 1,
            rw_depth: 0,
            reserved: [0; 6],
        };
        let mut handle: Handle = core::ptr::null_mut();
        let rc = unsafe {
            (virtdisk.open)(
                &storage,
                iso.as_ptr(),
                ACCESS_READ,
                0,
                &open_params,
                &mut handle,
            )
        };
        if rc != 0 {
            let mut message = msg_buf();
            message.push_str("OpenVirtualDisk failed: ");
            message.push_u32(rc);
            return Err(message);
        }
        let attach_params = AttachParams {
            version: 1,
            reserved: [0; 7],
        };
        let rc = unsafe {
            (virtdisk.attach)(
                handle,
                core::ptr::null(),
                ATTACH_READ_ONLY | ATTACH_PERMANENT_LIFETIME,
                0,
                &attach_params,
                core::ptr::null_mut(),
            )
        };
        if rc != 0 {
            unsafe { CloseHandle(handle) };
            let mut message = msg_buf();
            message.push_str("AttachVirtualDisk failed: ");
            message.push_u32(rc);
            return Err(message);
        }

        // Find the newly appeared drive letter that contains Setup.
        for _ in 0..50 {
            let now = unsafe { GetLogicalDrives() };
            let added = now & !before;
            for i in 0..26u32 {
                if added & (1 << i) != 0 {
                    let letter = b'A' + i as u8;
                    if drive_has_setup(letter) {
                        return Ok(NativeMount {
                            letter: letter as char,
                            handle,
                            detach: virtdisk.detach,
                        });
                    }
                }
            }
            unsafe { Sleep(200) };
        }
        // Fallback: a drive with Setup that did not have it before
        // mounting and is not X: (WinPE itself).
        let now = unsafe { GetLogicalDrives() };
        for i in 0..26u32 {
            if now & (1 << i) != 0 && setup_before & (1 << i) == 0 {
                let letter = b'A' + i as u8;
                if letter != b'X' && drive_has_setup(letter) {
                    return Ok(NativeMount {
                        letter: letter as char,
                        handle,
                        detach: virtdisk.detach,
                    });
                }
            }
        }
        // Do not leave an orphaned mount behind for the ImDisk fallback.
        unsafe {
            (virtdisk.detach)(handle, 0, 0);
            CloseHandle(handle);
        }
        Err(w("ISO mounted but no Setup drive letter appeared"))
    }

    fn letter_has_install(letter: u8) -> bool {
        let root = root_path(letter);
        for rel in [
            "sources\\install.wim",
            "sources\\install.esd",
            "sources\\install.swm",
            "x64\\sources\\install.wim",
            "x64\\sources\\install.esd",
            "x64\\sources\\install.swm",
            "x86\\sources\\install.wim",
            "x86\\sources\\install.esd",
            "x86\\sources\\install.swm",
        ] {
            if file_exists(&path_join(&root, rel)) {
                return true;
            }
        }
        false
    }

    fn with_setup_notes(mut message: WBuf, notes: &WBuf) -> WBuf {
        if !notes.is_empty() {
            message.push_str("\r\n\r\nImDisk setup problems:\r\n");
            message.push_buf(notes);
        }
        message
    }

    fn add_note(notes: &mut WBuf, note: &WBuf) {
        if !notes.is_empty() {
            notes.push_str("\r\n");
        }
        notes.push_buf(note);
    }

    // ImDisk files for this architecture, embedded so the Windows
    // 7 mount fallback works even when the boot partition cannot
    // be read from WinPE at all (no letter, GUID path unusable).
    // Same files the app also writes to the boot partition.
    #[cfg(target_arch = "x86_64")]
    const IMDISK_SYS: &[u8] = include_bytes!("../assets/imdisk64.sys");
    #[cfg(target_arch = "x86_64")]
    const IMDISK_CPL: &[u8] = include_bytes!("../assets/imdisk64.cpl");
    #[cfg(target_arch = "x86_64")]
    const IMDISK_EXE: &[u8] = include_bytes!("../assets/imdisk64.exe");
    #[cfg(not(target_arch = "x86_64"))]
    const IMDISK_SYS: &[u8] = include_bytes!("../assets/imdisk32.sys");
    #[cfg(not(target_arch = "x86_64"))]
    const IMDISK_CPL: &[u8] = include_bytes!("../assets/imdisk32.cpl");
    #[cfg(not(target_arch = "x86_64"))]
    const IMDISK_EXE: &[u8] = include_bytes!("../assets/imdisk32.exe");

    /// Creates (if needed) and starts the ImDisk kernel-driver
    /// service through the Service Control Manager API.
    /// sc.exe is not present in Windows 7 install PE, so shelling
    /// out to it left the driver unregistered and imdisk.exe
    /// failed with exit code 4 (driver not installed) on real
    /// hardware. Already-exists / already-running (retry) are
    /// success. Problems are appended to `notes` with the exact
    /// Win32 error so one photo identifies the stage.
    fn ensure_imdisk_service(driver: &WBuf, notes: &mut WBuf) {
        const SC_MANAGER_CONNECT: u32 = 0x0001;
        const SC_MANAGER_CREATE_SERVICE: u32 = 0x0002;
        const SERVICE_QUERY_STATUS: u32 = 0x0004;
        const SERVICE_START: u32 = 0x0010;
        const SERVICE_KERNEL_DRIVER: u32 = 0x0000_0001;
        const SERVICE_AUTO_START: u32 = 0x0000_0002;
        const SERVICE_ERROR_IGNORE: u32 = 0x0000_0000;
        const ERROR_SERVICE_EXISTS: u32 = 1073;
        const ERROR_SERVICE_ALREADY_RUNNING: u32 = 1056;
        const SERVICE_STOPPED: u32 = 1;
        const SERVICE_START_PENDING: u32 = 2;
        const SERVICE_RUNNING: u32 = 4;

        let name = w("ImDisk");
        let display = w("ImDisk Virtual Disk Driver");
        let scm = unsafe {
            OpenSCManagerW(
                core::ptr::null(),
                core::ptr::null(),
                SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE,
            )
        };
        if scm.is_null() {
            let mut note = msg_buf();
            note.push_str("Could not open the Service Control Manager: error ");
            note.push_u32(unsafe { GetLastError() });
            add_note(notes, &note);
            return;
        }
        let access = SERVICE_QUERY_STATUS | SERVICE_START;
        let mut service = unsafe {
            CreateServiceW(
                scm,
                name.as_ptr(),
                display.as_ptr(),
                access,
                SERVICE_KERNEL_DRIVER,
                SERVICE_AUTO_START,
                SERVICE_ERROR_IGNORE,
                driver.as_ptr(),
                core::ptr::null(),
                core::ptr::null_mut(),
                core::ptr::null(),
                core::ptr::null(),
                core::ptr::null(),
            )
        };
        if service.is_null() {
            let code = unsafe { GetLastError() };
            if code == ERROR_SERVICE_EXISTS {
                service = unsafe { OpenServiceW(scm, name.as_ptr(), access) };
                if service.is_null() {
                    let mut note = msg_buf();
                    note.push_str("Could not open the existing ImDisk service: error ");
                    note.push_u32(unsafe { GetLastError() });
                    add_note(notes, &note);
                    unsafe { CloseServiceHandle(scm) };
                    return;
                }
            } else {
                let mut note = msg_buf();
                note.push_str("Could not create the ImDisk service: error ");
                note.push_u32(code);
                add_note(notes, &note);
                unsafe { CloseServiceHandle(scm) };
                return;
            }
        }
        if unsafe { StartServiceW(service, 0, core::ptr::null()) } == 0 {
            let code = unsafe { GetLastError() };
            if code != ERROR_SERVICE_ALREADY_RUNNING {
                let mut note = msg_buf();
                note.push_str("Could not start the ImDisk service: error ");
                note.push_u32(code);
                if code == 577 {
                    // ERROR_INVALID_IMAGE_HASH: driver signature
                    // rejected (x64). The testsigning BCD injected
                    // for Windows 7-era media normally prevents
                    // this; it is missing if BCD-win7 generation
                    // failed at Prepare/Update time.
                    note.push_str(
                        " (driver signature rejected; the testsigning BCD was not applied)",
                    );
                }
                add_note(notes, &note);
            }
        }
        // Wait briefly for the driver to reach RUNNING so the
        // mount below does not race service start.
        for _ in 0..50 {
            let mut status = ServiceStatus {
                service_type: 0,
                current_state: 0,
                controls_accepted: 0,
                win32_exit_code: 0,
                service_specific_exit_code: 0,
                check_point: 0,
                wait_hint: 0,
            };
            if unsafe { QueryServiceStatus(service, &mut status) } == 0 {
                break;
            }
            if status.current_state == SERVICE_RUNNING {
                break;
            }
            if status.current_state == SERVICE_STOPPED {
                if status.win32_exit_code != 0 {
                    let mut note = msg_buf();
                    note.push_str("ImDisk service stopped with error ");
                    note.push_u32(status.win32_exit_code);
                    add_note(notes, &note);
                }
                break;
            }
            if status.current_state != SERVICE_START_PENDING {
                break;
            }
            unsafe { Sleep(100) };
        }
        unsafe { CloseServiceHandle(service) };
        unsafe { CloseServiceHandle(scm) };
    }

    /// ImDisk fallback for Windows 7 PE (no native ISO mount).
    /// Everything runs hidden; failures become a dialog message.
    /// Each ImDisk file is written ONLY from the copy embedded in
    /// this helper (v0.7.6): the kernel driver must never be
    /// copied from the writable USB partitions, where a planted
    /// imdisk.sys would load into the WinPE kernel. Extract
    /// errors are reported, not swallowed: a file that can
    /// neither be extracted nor found already in place is fatal
    /// at once, while a step that fails because ImDisk is
    /// already installed (e.g. on a retry) is recorded and
    /// included in the error dialog if mounting then fails.
    fn mount_iso_imdisk(iso: &WBuf) -> Result<char, WBuf> {
        let sys32 = system32();
        let mut notes = msg_buf();
        for (label, dest_rel, embedded) in [
            ("driver (imdisk.sys)", "drivers\\imdisk.sys", IMDISK_SYS),
            ("control panel file (imdisk.cpl)", "imdisk.cpl", IMDISK_CPL),
            ("program (imdisk.exe)", "imdisk.exe", IMDISK_EXE),
        ] {
            let dest = path_join(&sys32, dest_rel);
            if let Err(code) = write_file_bytes(&dest, embedded) {
                if file_exists(&dest) {
                    let mut note = msg_buf();
                    note.push_str("Could not install the ImDisk ");
                    note.push_str(label);
                    note.push_str(" (error ");
                    note.push_u32(code);
                    note.push_str("); using the copy already in System32.");
                    add_note(&mut notes, &note);
                } else {
                    let mut message = msg_buf();
                    message.push_str("Stage: install ImDisk.\r\n");
                    message.push_str("Could not install the ImDisk ");
                    message.push_str(label);
                    message.push_str(": error ");
                    message.push_u32(code);
                    return Err(with_setup_notes(message, &notes));
                }
            }
        }
        let driver = path_join(&sys32, "drivers\\imdisk.sys");
        ensure_imdisk_service(&driver, &mut notes);

        let mut before = [false; 26];
        for (i, slot) in before.iter_mut().enumerate() {
            *slot = letter_has_install(b'A' + i as u8);
        }
        let imdisk = path_join(&sys32, "imdisk.exe");
        let status = run_hidden(
            &imdisk,
            &[
                &w("-a"),
                &w("-t"),
                &w("file"),
                &w("-f"),
                iso,
                &w("-m"),
                &w("#:"),
                &w("-o"),
                &w("ro"),
            ],
        );
        match status {
            Ok(0) => {}
            Ok(code) => {
                let mut message = msg_buf();
                message.push_str("ImDisk could not mount the ISO (exit code: ");
                message.push_u32(code);
                message.push_str(").");
                return Err(with_setup_notes(message, &notes));
            }
            Err(code) => {
                let mut message = msg_buf();
                message.push_str("Could not run ImDisk: error ");
                message.push_u32(code);
                return Err(with_setup_notes(message, &notes));
            }
        }
        // The new letter can take a moment to appear and become
        // readable; poll briefly (about 5 seconds) instead of
        // checking only once.
        for attempt in 0..25 {
            for i in 0..26u8 {
                if !before[i as usize] && letter_has_install(b'A' + i) {
                    return Ok((b'A' + i) as char);
                }
            }
            if attempt < 24 {
                unsafe { Sleep(200) };
            }
        }
        Err(with_setup_notes(
            w("ImDisk mounted the ISO but no drive letter appeared."),
            &notes,
        ))
    }

    // ------------------------------------------------------------------
    // WinPE startup flow (replaces the old BootraStart.cmd)
    // ------------------------------------------------------------------

    fn arch() -> (&'static str, &'static str) {
        if cfg!(target_arch = "x86_64") {
            ("64", "x64")
        } else {
            ("32", "x86")
        }
    }

    /// Calls `f` for every candidate volume root: drive letters
    /// first (A:-Z: except X:, the WinPE ramdisk), then volume
    /// GUID paths (\\?\Volume{...}\) for volumes that have no
    /// letter. The hidden FAT32 boot partition is letterless on
    /// the host; Windows 10 PE assigns it a letter, Windows 7 PE
    /// may not (real-hardware "Bootra boot partition not found"
    /// on the G580 while Windows 10 EFI worked), so letter-only
    /// search is not enough. Stops when `f` returns false.
    fn for_each_volume_root(mut f: impl FnMut(&WBuf) -> bool) {
        for letter in b'A'..=b'Z' {
            if letter == b'X' {
                continue; // WinPE ramdisk
            }
            if !f(&root_path(letter)) {
                return;
            }
        }
        let mut name = WBuf::with_cap(32768);
        let find = unsafe { FindFirstVolumeW(name.ptr, name.cap as u32) };
        if find.is_null() || find as isize == INVALID_HANDLE {
            return;
        }
        loop {
            // The returned name is NUL-terminated and already ends
            // with a backslash: \\?\Volume{guid}\
            let mut len = 0usize;
            while len < name.cap && unsafe { *name.ptr.add(len) } != 0 {
                len += 1;
            }
            name.len = len;
            name.terminate();
            if !name.is_empty() && !f(&name) {
                break;
            }
            if unsafe { FindNextVolumeW(find, name.ptr, name.cap as u32) } == 0 {
                break;
            }
        }
        unsafe { FindVolumeClose(find) };
    }

    fn find_partitions_once() -> (Option<WBuf>, Option<WBuf>) {
        // First match wins for each partition, consistently: with
        // several Bootra drives attached, later drives must not
        // overwrite (and so mix with) the first drive's partitions.
        // Letter roots are scanned before GUID roots, so a volume
        // that has a letter is reported by its letter.
        let mut boot = None;
        let mut data = None;
        for_each_volume_root(|root| {
            if boot.is_none() && file_exists(&path_join(root, "bootra\\grub.cfg")) {
                boot = Some(root.dup());
            }
            if data.is_none()
                && (file_exists(&path_join(root, "BootraCopyMode.txt"))
                    || file_exists(&path_join(root, "BootraSingle.txt")))
            {
                data = Some(root.dup());
            }
            boot.is_none() || data.is_none()
        });
        (boot, data)
    }

    /// Bounded wait for USB volumes to enumerate in WinPE.
    /// wpeinit has already run, but on Windows 7 PE the USB drive
    /// can appear seconds later; without this the first scan can
    /// miss both partitions. About 15 seconds at most, then the
    /// caller reports the stage that failed.
    fn find_partitions() -> (Option<WBuf>, Option<WBuf>) {
        let mut found = find_partitions_once();
        for _ in 0..15 {
            // Only data is required; boot is normally invisible
            // to Windows 7 (second partition), so waiting for it
            // would just add 15 seconds to every Windows 7 boot.
            if found.1.is_some() {
                break;
            }
            unsafe { Sleep(1000) };
            let again = find_partitions_once();
            if found.0.is_none() {
                found.0 = again.0;
            }
            if found.1.is_none() {
                found.1 = again.1;
            }
        }
        found
    }

    /// If `root` is a volume GUID path, try to give the volume a
    /// free drive letter (some mount/setup paths handle letters
    /// more reliably than GUID paths) and return the letter root.
    /// Any failure keeps the GUID root, which file access handles
    /// directly. Letter roots pass through unchanged.
    fn assign_letter_if_needed(root: WBuf) -> WBuf {
        let units = root.as_slice();
        let is_guid_path = units.len() > 4
            && units[0] == '\\' as u16
            && units[1] == '\\' as u16
            && units[2] == '?' as u16
            && units[3] == '\\' as u16;
        if !is_guid_path {
            return root;
        }
        let used = unsafe { GetLogicalDrives() };
        for letter in b'D'..=b'Z' {
            if letter == b'X' || used & (1u32 << (letter - b'A')) != 0 {
                continue;
            }
            let mount_point = root_path(letter);
            if unsafe { SetVolumeMountPointW(mount_point.as_ptr(), root.as_ptr()) } != 0 {
                return mount_point;
            }
        }
        root
    }

    fn win11_bypass_enabled() -> bool {
        // Bootra.ini is injected next to this helper in System32.
        let Some(dir) = exe_dir() else {
            return false;
        };
        let Some(text) = read_file(&path_join(&dir, "Bootra.ini")) else {
            return false;
        };
        let mut enabled = false;
        for_each_line(text.as_slice(), |line| {
            if trim_ascii(line).eq_ignore_ascii_case(b"win11_bypass=1") {
                enabled = true;
                false
            } else {
                true
            }
        });
        enabled
    }

    fn apply_win11_bypass() {
        const HKEY_LOCAL_MACHINE: usize = 0x8000_0002;
        const KEY_WRITE: u32 = 0x0002_0006;
        const REG_DWORD: u32 = 4;
        let sub_key = w("SYSTEM\\Setup\\LabConfig");
        let mut key: Handle = core::ptr::null_mut();
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_LOCAL_MACHINE as Handle,
                sub_key.as_ptr(),
                0,
                core::ptr::null_mut(),
                0,
                KEY_WRITE,
                core::ptr::null_mut(),
                &mut key,
                core::ptr::null_mut(),
            )
        };
        if rc != 0 {
            return;
        }
        for name in [
            "BypassTPMCheck",
            "BypassSecureBootCheck",
            "BypassRAMCheck",
            "BypassCPUCheck",
            "BypassStorageCheck",
        ] {
            let name_w = w(name);
            let value: u32 = 1;
            unsafe {
                RegSetValueExW(
                    key,
                    name_w.as_ptr(),
                    0,
                    REG_DWORD,
                    &value as *const u32 as *const u8,
                    4,
                );
            }
        }
        unsafe { RegCloseKey(key) };
    }

    fn setup_path(letter: char, arch_dir: &str) -> Option<WBuf> {
        let root = root_path(letter as u8);
        let mut arch_setup = WBuf::with_cap(256);
        arch_setup.push_str(arch_dir);
        arch_setup.push_str("\\setup.exe");
        let mut arch_rel = WBuf::with_cap(256);
        arch_rel.push_buf(&arch_setup);
        for candidate in [
            join_wide(&root, &arch_rel),
            path_join(&root, "setup.exe"),
            path_join(&root, "sources\\setup.exe"),
        ] {
            if file_exists(&candidate) {
                return Some(candidate);
            }
        }
        None
    }

    fn join_wide(base: &WBuf, rel: &WBuf) -> WBuf {
        let mut out = WBuf::with_cap(32768);
        out.push_buf(base);
        if !out.is_empty() && out.as_slice()[out.len - 1] != '\\' as u16 {
            out.push_str("\\");
        }
        out.push_buf(rel);
        out
    }


    // xHCI98 3.6.0.0 generic USB 3.0 host controller driver
    // (GPL-2.0-or-later, https://github.com/yeokm1/xhci98),
    // embedded for this architecture. Windows 7 PE has no inbox
    // USB 3.0 (xHCI) driver at all, so on a USB 3.0 port it cannot
    // see the flash drive, keyboard or mouse. This driver matches
    // any xHCI controller (PCI class 0C0330). The x64 package is
    // test-signed; GRUB injects a testsigning BCD for
    // Windows 7-era media so it can load (see grub.cfg).
    #[cfg(target_arch = "x86_64")]
    const XHCI_INF: &[u8] = include_bytes!("../assets/xhci98-64.inf");
    #[cfg(target_arch = "x86_64")]
    const XHCI_SYS: &[u8] = include_bytes!("../assets/xhci98-64.sys");
    #[cfg(target_arch = "x86_64")]
    const XHCI_CAT: &[u8] = include_bytes!("../assets/xhci98-64.cat");
    #[cfg(not(target_arch = "x86_64"))]
    const XHCI_INF: &[u8] = include_bytes!("../assets/xhci98-32.inf");
    #[cfg(not(target_arch = "x86_64"))]
    const XHCI_SYS: &[u8] = include_bytes!("../assets/xhci98-32.sys");
    #[cfg(not(target_arch = "x86_64"))]
    const XHCI_CAT: &[u8] = b"";

    fn driver_dir() -> WBuf {
        // X:\BootraDrv - kept for the whole Setup run so the
        // unattend DriverPaths staging can find it.
        let sys = system32();
        let mut root = WBuf::with_cap(64);
        root.push_wide(&sys.as_slice()[..3.min(sys.len)]); // X:\
        path_join(&root, "BootraDrv")
    }

    /// True when this WinPE has no inbox USB 3.0 driver
    /// (Windows 7/Vista PE; Windows 8+ PE ships usbxhci.sys).
    fn old_pe_without_xhci() -> bool {
        !file_exists(&path_join(&system32(), "drivers\\usbxhci.sys"))
    }

    /// Writes the embedded xHCI driver to X:\BootraDrv and loads it
    /// with drvload, then waits briefly for USB volumes to appear.
    /// Returns true when drvload succeeded.
    fn load_xhci_driver() -> bool {
        let dir = driver_dir();
        unsafe { CreateDirectoryW(dir.as_ptr(), core::ptr::null_mut()) };
        if write_file_bytes(&path_join(&dir, "xhci98.inf"), XHCI_INF).is_err()
            || write_file_bytes(&path_join(&dir, "xhci98.sys"), XHCI_SYS).is_err()
        {
            return false;
        }
        if !XHCI_CAT.is_empty() {
            let _ = write_file_bytes(&path_join(&dir, "xhci98.cat"), XHCI_CAT);
        }
        let drvload = path_join(&system32(), "drvload.exe");
        let inf = path_join(&dir, "xhci98.inf");
        match run_hidden(&drvload, &[&inf]) {
            Ok(0) => {
                // Give PnP a moment to enumerate the controller,
                // hub and flash drive before partition search.
                unsafe { Sleep(2000) };
                true
            }
            _ => false,
        }
    }

    /// Unattend file staging the xHCI driver into the installed
    /// Windows (DriverPaths in the windowsPE pass) so USB 3.0
    /// ports keep working after Setup's reboots. On x64 the
    /// driver is test-signed, so a specialize command enables
    /// test-signing mode in the installed system; without it the
    /// driver would not load there. This is documented in the
    /// README. Returns the unattend path, or None on failure
    /// (Setup then runs without it).
    fn write_driver_unattend() -> Option<WBuf> {
        let (arch_name, _) = if cfg!(target_arch = "x86_64") {
            ("amd64", ())
        } else {
            ("x86", ())
        };
        let dir = driver_dir();
        let mut xml = BBuf::with_cap(8192);
        xml.push_bytes(b"<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<unattend xmlns=\"urn:schemas-microsoft-com:unattend\">\r\n<settings pass=\"windowsPE\">\r\n<component name=\"Microsoft-Windows-PnpCustomizationsWinPE\" processorArchitecture=\"");
        xml.push_bytes(arch_name.as_bytes());
        xml.push_bytes(b"\" publicKeyToken=\"31bf3856ad364e35\" language=\"neutral\" versionScope=\"nonSxS\" xmlns:wcm=\"http://schemas.microsoft.com/WMIConfig/2002/State\">\r\n<DriverPaths><PathAndCredentials wcm:action=\"add\" wcm:keyValue=\"1\"><Path>");
        xml.push_utf8_wide(dir.as_slice());
        xml.push_bytes(b"</Path></PathAndCredentials></DriverPaths>\r\n</component>\r\n</settings>\r\n");
        // windowsPE DriverPaths only loads the driver into PE.
        // Staging it into the offline (installed) image needs the
        // NonWinPE component in the offlineServicing pass, or USB
        // 3.0 dies again at Setup's first reboot.
        xml.push_bytes(b"<settings pass=\"offlineServicing\">\r\n<component name=\"Microsoft-Windows-PnpCustomizationsNonWinPE\" processorArchitecture=\"");
        xml.push_bytes(arch_name.as_bytes());
        xml.push_bytes(b"\" publicKeyToken=\"31bf3856ad364e35\" language=\"neutral\" versionScope=\"nonSxS\" xmlns:wcm=\"http://schemas.microsoft.com/WMIConfig/2002/State\">\r\n<DriverPaths><PathAndCredentials wcm:action=\"add\" wcm:keyValue=\"1\"><Path>");
        xml.push_utf8_wide(dir.as_slice());
        xml.push_bytes(b"</Path></PathAndCredentials></DriverPaths>\r\n</component>\r\n</settings>\r\n");
        if cfg!(target_arch = "x86_64") {
            xml.push_bytes(b"<settings pass=\"specialize\">\r\n<component name=\"Microsoft-Windows-Deployment\" processorArchitecture=\"amd64\" publicKeyToken=\"31bf3856ad364e35\" language=\"neutral\" versionScope=\"nonSxS\" xmlns:wcm=\"http://schemas.microsoft.com/WMIConfig/2002/State\">\r\n<RunSynchronous><RunSynchronousCommand wcm:action=\"add\"><Order>1</Order><Path>cmd /c bcdedit /set testsigning on</Path></RunSynchronousCommand></RunSynchronous>\r\n</component>\r\n</settings>\r\n");
        }
        xml.push_bytes(b"</unattend>\r\n");
        let path = path_join(&dir, "BootraUnattend.xml");
        write_file_bytes(&path, xml.as_slice()).ok()?;
        Some(path)
    }

    /// Lists the volumes Windows PE actually sees (letter or GUID,
    /// label, filesystem) for error dialogs, so one photo shows
    /// the enumeration state instead of guessing.
    fn volumes_diagnostic() -> WBuf {
        let mut out = msg_buf();
        out.push_str("\r\n\r\nVolumes Windows PE sees:");
        let mut any = false;
        for_each_volume_root(|root| {
            let mut label = WBuf::with_cap(128);
            let mut fs = WBuf::with_cap(64);
            let ok = unsafe {
                GetVolumeInformationW(
                    root.as_ptr(),
                    label.ptr,
                    label.cap as u32,
                    core::ptr::null_mut(),
                    core::ptr::null_mut(),
                    core::ptr::null_mut(),
                    fs.ptr,
                    fs.cap as u32,
                )
            };
            if ok != 0 {
                any = true;
                let mut llen = 0usize;
                while llen < label.cap && unsafe { *label.ptr.add(llen) } != 0 {
                    llen += 1;
                }
                label.len = llen;
                label.terminate();
                let mut flen = 0usize;
                while flen < fs.cap && unsafe { *fs.ptr.add(flen) } != 0 {
                    flen += 1;
                }
                fs.len = flen;
                fs.terminate();
                out.push_str("\r\n");
                out.push_buf(root);
                out.push_str(" label=");
                if label.is_empty() {
                    out.push_str("(none)");
                } else {
                    out.push_buf(&label);
                }
                out.push_str(" fs=");
                out.push_buf(&fs);
            }
            true
        });
        if !any {
            out.push_str("\r\n(none)");
        }
        out
    }

    /// Scans the whole data partition for .iso files: root first,
    /// then every folder, nested up to five folders deep (same
    /// reach as the GRUB menu scan). Windows file search is
    /// case-insensitive, so *.iso also matches .ISO/.Iso. The two
    /// Windows system folders are skipped so a deleted ISO in the
    /// recycle bin is never offered. Returns (count, first
    /// relative path, listing for diagnostics).
    fn scan_isos(data: &WBuf) -> (usize, Option<WBuf>, WBuf) {
        let mut count = 0usize;
        let mut first: Option<WBuf> = None;
        let mut listing = msg_buf();
        let rel_dir = WBuf::with_cap(32768);
        scan_isos_dir(data, &rel_dir, 0, &mut count, &mut first, &mut listing);
        (count, first, listing)
    }

    fn scan_isos_dir(
        data: &WBuf,
        rel_dir: &WBuf,
        depth: usize,
        count: &mut usize,
        first: &mut Option<WBuf>,
        listing: &mut WBuf,
    ) {
        // ISO files in this folder.
        let mut pattern = WBuf::with_cap(32768);
        pattern.push_buf(data);
        pattern.push_buf(rel_dir);
        pattern.push_str("*.iso");
        let mut data_w: FindDataW = unsafe { core::mem::zeroed() };
        let find = unsafe { FindFirstFileW(pattern.as_ptr(), &mut data_w) };
        if !find.is_null() && find as isize != INVALID_HANDLE {
            loop {
                if data_w.file_attributes & 0x10 == 0 {
                    let mut nlen = 0usize;
                    while nlen < 260 && data_w.file_name[nlen] != 0 {
                        nlen += 1;
                    }
                    *count += 1;
                    let mut rel = WBuf::with_cap(32768);
                    rel.push_buf(rel_dir);
                    rel.push_wide(&data_w.file_name[..nlen]);
                    if first.is_none() {
                        *first = Some(rel.dup());
                    }
                    if *count <= 8 {
                        listing.push_str("\r\n");
                        listing.push_buf(&rel);
                    }
                }
                if unsafe { FindNextFileW(find, &mut data_w) } == 0 {
                    break;
                }
            }
            unsafe { FindClose(find) };
        }
        if depth >= 5 {
            return;
        }
        // Subfolders, recursively. Reparse points (junctions) are
        // not followed, so the walk cannot loop.
        let mut pattern = WBuf::with_cap(32768);
        pattern.push_buf(data);
        pattern.push_buf(rel_dir);
        pattern.push_str("*");
        let mut data_w: FindDataW = unsafe { core::mem::zeroed() };
        let find = unsafe { FindFirstFileW(pattern.as_ptr(), &mut data_w) };
        if find.is_null() || find as isize == INVALID_HANDLE {
            return;
        }
        loop {
            // directory, not a reparse point
            if data_w.file_attributes & 0x10 != 0 && data_w.file_attributes & 0x400 == 0 {
                let mut nlen = 0usize;
                while nlen < 260 && data_w.file_name[nlen] != 0 {
                    nlen += 1;
                }
                let name = &data_w.file_name[..nlen];
                let skip = wide_eq_ascii_ignore_case(name, ".")
                    || wide_eq_ascii_ignore_case(name, "..")
                    || wide_eq_ascii_ignore_case(name, "$RECYCLE.BIN")
                    || wide_eq_ascii_ignore_case(name, "System Volume Information");
                if !skip {
                    let mut sub = WBuf::with_cap(32768);
                    sub.push_buf(rel_dir);
                    sub.push_wide(name);
                    sub.push_str("\\");
                    scan_isos_dir(data, &sub, depth + 1, count, first, listing);
                }
            }
            if unsafe { FindNextFileW(find, &mut data_w) } == 0 {
                break;
            }
        }
        unsafe { FindClose(find) };
    }

    /// Prepares everything and returns the Setup program to run.
    /// `mounted_letter` remembers a successful ISO mount across
    /// "Try again" retries so the same ISO is not mounted again
    /// on another letter each time; `xhci_loaded` likewise
    /// remembers a successful xHCI drvload.
    fn prepare_setup(
        first_run: bool,
        mounted_letter: &mut Option<char>,
        xhci_loaded: &mut bool,
    ) -> Result<(WBuf, Option<WBuf>), WBuf> {
        if first_run {
            let wpeinit = path_join(&system32(), "wpeinit.exe");
            let _ = run_hidden(&wpeinit, &[]);
        }
        // Windows 7/Vista PE has no inbox USB 3.0 (xHCI) driver:
        // on a USB 3.0 port it sees no flash drive at all. Load
        // the embedded generic xHCI driver first (any port then
        // works), and stage it into the installed Windows via an
        // unattend file. Newer PE already has usbxhci.sys and
        // skips all of this.
        let mut unattend: Option<WBuf> = None;
        if old_pe_without_xhci() {
            // Only stage the driver into the installed Windows
            // when drvload actually loaded it here (v0.7.7).
            // Before, the result was discarded and the unattend
            // was written unconditionally, so a failed load -
            // e.g. the 32-bit package, whose INF also references
            // xhcihlpr.sys, which is not bundled - staged a
            // broken driver package into the installed system.
            // `xhci_loaded` remembers a success across "Try
            // again" retries (drvload may then report
            // already-loaded), so staging is not lost on retry.
            if !*xhci_loaded {
                *xhci_loaded = load_xhci_driver();
            }
            if *xhci_loaded {
                unattend = write_driver_unattend();
            }
        }
        // Only the DATA partition is required. The boot partition
        // is second on disk (v0.6.1 layout) and Windows 7 mounts
        // only the first partition of removable USB media, so it
        // is normally invisible here; the selected ISO identity
        // arrives injected as Bootra.env instead. Letter +
        // volume-GUID search with a bounded enumeration wait.
        let (boot, data) = find_partitions();
        let boot = boot.map(assign_letter_if_needed);
        let mut data = match data {
            Some(data) => assign_letter_if_needed(data),
            None => {
                let mut message = msg_buf();
                message.push_str("Stage: find Bootra data partition.\r\n");
                message.push_str(
                    "The BOOTRA data partition (with the ISO files) was not found.\r\nSearched drive letters and volume GUID paths for about 15 seconds.",
                );
                if let Some(boot) = &boot {
                    message.push_str("\r\nOnly the boot partition was seen (");
                    message.push_buf(boot);
                    message.push_str("): this drive uses the old layout. Run Prepare again (it erases the drive) to move the data partition first for Windows 7.");
                }
                message.push_buf(&volumes_diagnostic());
                return Err(message);
            }
        };

        // Selected ISO: Bootra.env injected by GRUB/wimboot next to
        // this helper; fallback to grubenv on a visible boot
        // partition; fallback to scanning the data partition
        // (auto-pick only when exactly one ISO exists).
        let env_bytes = exe_dir()
            .and_then(|dir| read_file(&path_join(&dir, "Bootra.env")))
            .or_else(|| {
                boot.as_ref()
                    .and_then(|b| read_file(&path_join(b, "boot\\grub\\grubenv")))
            });
        // Single mode (v0.8.0): ISO files were extracted onto the
        // data partition; Bootra.env carries single=1. Launch
        // setup.exe from the extracted files - no ISO to mount.
        let single = env_bytes.as_ref().map(|b| {
            let mut yes = false;
            for_each_line(b.as_slice(), |line| {
                if trim_ascii(line) == b"single=1" {
                    yes = true;
                    return false;
                }
                true
            });
            yes
        }).unwrap_or(false);
        if single {
            let (_arch, arch_dir) = arch();
            if win11_bypass_enabled() {
                apply_win11_bypass();
            }
            let check_single = |root: &WBuf| -> Option<WBuf> {
                let mut arch_setup = WBuf::with_cap(256);
                arch_setup.push_str(arch_dir);
                arch_setup.push_str("\\setup.exe");
                let candidates = [
                    join_wide(root, &arch_setup),
                    path_join(root, "setup.exe"),
                    path_join(root, "sources\\setup.exe"),
                ];
                let setup = candidates.into_iter().find(|c| file_exists(c))?;
                let mut install_ok = false;
                for rel in [
                    "sources\\install.wim", "sources\\install.esd", "sources\\install.swm",
                    "x64\\sources\\install.wim", "x64\\sources\\install.esd", "x64\\sources\\install.swm",
                    "x86\\sources\\install.wim", "x86\\sources\\install.esd", "x86\\sources\\install.swm",
                ] {
                    if file_exists(&path_join(root, rel)) {
                        install_ok = true;
                        break;
                    }
                }
                if install_ok { Some(setup) } else { None }
            };
            if file_exists(&path_join(&data, "BootraSingle.txt")) {
                if let Some(setup) = check_single(&data) {
                    return Ok((setup, unattend));
                }
            }
            // Rescan specifically for BootraSingle.txt so a Multi drive
            // at an earlier drive letter cannot shadow a Single Win7 drive.
            let mut single_match: Option<WBuf> = None;
            for_each_volume_root(|root| {
                if file_exists(&path_join(root, "BootraSingle.txt"))
                    && check_single(root).is_some()
                {
                    single_match = Some(root.dup());
                    return false;
                }
                true
            });
            if let Some(root) = single_match {
                let root = assign_letter_if_needed(root);
                if let Some(setup) = check_single(&root) {
                    return Ok((setup, unattend));
                }
            }
            let mut message = msg_buf();
            message.push_str("Stage: verify extracted Windows files.\r\n");
            message.push_str("setup.exe or the install image (sources\\install.wim/esd/swm) was not found on the BOOTRA drive. Write the drive again with Bootra Single mode.");
            message.push_buf(&volumes_diagnostic());
            return Err(message);
        }
        let mut iso_rel = WBuf::with_cap(32768);
        let mut found = false;
        if let Some(grubenv) = &env_bytes {
            for_each_line(grubenv.as_slice(), |line| {
                if let Some(value) = line.strip_prefix(b"iso_path=") {
                    let value = trim_ascii(value);
                    if !value.is_empty() {
                        iso_rel.clear();
                        iso_rel.push_str("\\");
                        let value = if value[0] == b'/' || value[0] == b'\\' {
                            &value[1..]
                        } else {
                            value
                        };
                        iso_rel.push_utf8(value, true);
                        found = true;
                        return false;
                    }
                }
                true
            });
        }
        if !found {
            let (count, first, listing) = scan_isos(&data);
            if count == 1 {
                if let Some(rel) = first {
                    iso_rel.clear();
                    iso_rel.push_str("\\");
                    iso_rel.push_buf(&rel);
                    found = true;
                }
            }
            if !found {
                let mut message = msg_buf();
                message.push_str("Stage: read selected ISO.\r\n");
                if count == 0 {
                    message.push_str("No ISO file was found on the BOOTRA drive.");
                } else {
                    message.push_str("The selected ISO could not be identified and several ISO files exist; Bootra will not guess:");
                    message.push_buf(&listing);
                }
                message.push_buf(&volumes_diagnostic());
                return Err(message);
            }
        }
        let iso_rel_trimmed = {
            let mut rel = WBuf::with_cap(32768);
            let units = iso_rel.as_slice();
            let start = if units.first() == Some(&('\\' as u16)) {
                1
            } else {
                0
            };
            rel.push_wide(&units[start..]);
            rel
        };
        let mut iso_full = join_wide(&data, &iso_rel_trimmed);
        if iso_rel.is_truncated() || iso_rel_trimmed.is_truncated() || iso_full.is_truncated() {
            let mut message = msg_buf();
            message.push_str("Stage: read selected ISO.\r\nSelected ISO path is too long.");
            return Err(message);
        }
        if !file_exists(&iso_full) {
            // The first data-partition match does not hold the
            // selected ISO (e.g. several Bootra drives attached);
            // rescan for the first marked partition that does, and
            // stop there instead of letting later drives win.
            let mut rescanned: Option<WBuf> = None;
            for_each_volume_root(|root| {
                if file_exists(&path_join(root, "BootraCopyMode.txt"))
                    && file_exists(&join_wide(root, &iso_rel_trimmed))
                {
                    rescanned = Some(root.dup());
                    return false;
                }
                true
            });
            if let Some(root) = rescanned {
                data = assign_letter_if_needed(root);
            }
            iso_full = join_wide(&data, &iso_rel_trimmed);
        }
        if !file_exists(&iso_full) {
            let mut message = msg_buf();
            message.push_str("Stage: find ISO file.\r\nISO file not found: ");
            message.push_buf(&iso_full);
            return Err(message);
        }

        let (_arch, arch_dir) = arch();
        if win11_bypass_enabled() {
            apply_win11_bypass();
        }

        // Reuse an ISO mounted by an earlier attempt ("Try
        // again") instead of mounting it again on a new letter.
        if let Some(letter) = *mounted_letter {
            if let Some(setup) = setup_path(letter, arch_dir) {
                if letter_has_install(letter as u8) {
                    return Ok((setup, unattend));
                }
                let mut message = msg_buf();
                message.push_str("Stage: verify mounted ISO.\r\n");
                message.push_str("The ISO is mounted as ");
                message.push_char(letter);
                message.push_str(
                    ": but its install image (sources\\install.wim/esd/swm) is not readable there.",
                );
                return Err(message);
            }
            if letter_has_install(letter as u8) {
                // Still mounted, but no usable setup.exe for this
                // architecture; remounting would not change that.
                let mut message = msg_buf();
                message.push_str("Stage: verify mounted ISO.\r\nsetup.exe not found on the mounted ISO (");
                message.push_char(letter);
                message.push_str(":).");
                return Err(message);
            }
            // The remembered mount is gone; forget it and mount
            // afresh below.
            *mounted_letter = None;
        }

        let mut detach_note = msg_buf();
        let letter = match mount_iso_native(&iso_full) {
            Ok(mount) if setup_path(mount.letter, arch_dir).is_some() => mount.keep(),
            Ok(mount) => {
                // Native mount worked but has no usable setup.exe:
                // detach it before the ImDisk fallback so the same
                // ISO is not left mounted twice.
                let rc = mount.detach();
                if rc != 0 {
                    detach_note
                        .push_str("\r\n\r\nDetachVirtualDisk of the native mount also failed: ");
                    detach_note.push_u32(rc);
                }
                match mount_iso_imdisk(&iso_full) {
                    Ok(letter) => letter,
                    Err(e) => {
                        let mut message = msg_buf();
                        message.push_str(
                            "Stage: mount ISO.\r\nCould not mount the ISO file.\r\n\
                             The ISO may be damaged, or this Windows PE is too old.\r\n\r\n",
                        );
                        message.push_buf(&e);
                        message.push_buf(&detach_note);
                        return Err(message);
                    }
                }
            }
            Err(native_err) => match mount_iso_imdisk(&iso_full) {
                Ok(letter) => letter,
                Err(e) => {
                    let mut message = msg_buf();
                    message.push_str(
                        "Stage: mount ISO.\r\nCould not mount the ISO file.\r\n\
                         The ISO may be damaged, or this Windows PE is too old.\r\n\r\n\
                         Native mount error: ",
                    );
                    message.push_buf(&native_err);
                    message.push_str("\r\n\r\n");
                    message.push_buf(&e);
                    return Err(message);
                }
            },
        };
        // Remember the mount even if setup.exe turns out to be
        // missing, so a retry reuses this letter.
        *mounted_letter = Some(letter);
        if !letter_has_install(letter as u8) {
            let mut message = msg_buf();
            message.push_str("Stage: verify mounted ISO.\r\n");
            message.push_str("The ISO is mounted as ");
            message.push_char(letter);
            message.push_str(
                ": but its install image (sources\\install.wim/esd/swm) is not readable there. Windows Setup would fail after its first screen. The ISO may be damaged, or Windows PE lost the USB drive.",
            );
            return Err(message);
        }
        match setup_path(letter, arch_dir) {
            Some(setup) => Ok((setup, unattend)),
            None => {
                let mut message = msg_buf();
                message.push_str("Stage: verify mounted ISO.\r\nsetup.exe not found on the mounted ISO (");
                message.push_char(letter);
                message.push_str(":).");
                Err(message)
            }
        }
    }

    fn setup_process_running() -> bool {
        const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot.is_null() || snapshot as isize == INVALID_HANDLE {
            return false;
        }
        let own_pid = unsafe { GetCurrentProcessId() };
        let mut entry = ProcessEntry32W {
            dw_size: core::mem::size_of::<ProcessEntry32W>() as u32,
            cnt_usage: 0,
            th32_process_id: 0,
            th32_default_heap_id: 0,
            th32_module_id: 0,
            cnt_threads: 0,
            th32_parent_process_id: 0,
            pc_pri_class_base: 0,
            dw_flags: 0,
            sz_exe_file: [0; 260],
        };
        let mut found = false;
        let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) };
        while ok != 0 {
            if entry.th32_process_id != own_pid {
                let len = entry
                    .sz_exe_file
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.sz_exe_file.len());
                let name = &entry.sz_exe_file[..len];
                // Root setup.exe can hand off to sources\setup.exe
                // (or SetupHost) and exit first; only prompt once
                // every Setup process is really gone.
                if wide_eq_ascii_ignore_case(name, "setup.exe")
                    || wide_eq_ascii_ignore_case(name, "setuphost.exe")
                    || wide_eq_ascii_ignore_case(name, "setupprep.exe")
                {
                    found = true;
                    break;
                }
            }
            ok = unsafe { Process32NextW(snapshot, &mut entry) };
        }
        unsafe { CloseHandle(snapshot) };
        found
    }

    /// After the launched Setup exits, wait out any child Setup
    /// process and a short grace period (Setup rebooting itself
    /// mid-install must not trigger our prompt first).
    fn wait_for_setup_to_finish() {
        loop {
            // Grace period: a child process may appear just after
            // the launcher exits, and a self-reboot needs a moment.
            let mut child_seen = false;
            for _ in 0..12 {
                if setup_process_running() {
                    child_seen = true;
                    break;
                }
                unsafe { Sleep(250) };
            }
            if !child_seen {
                return;
            }
            while setup_process_running() {
                unsafe { Sleep(1000) };
            }
        }
    }

    fn run_start() -> i32 {
        let mut first_run = true;
        // Survives "Try again" so a mounted ISO is reused, not
        // remounted on a new letter each retry.
        let mut mounted_letter: Option<char> = None;
        // Survives "Try again" so a loaded xHCI driver is still
        // staged into the installed Windows on a retry.
        let mut xhci_loaded = false;
        loop {
            match prepare_setup(first_run, &mut mounted_letter, &mut xhci_loaded) {
                Ok((setup, unattend)) => loop {
                    let unattend_arg = unattend.as_ref().map(|path| {
                        let mut arg = WBuf::with_cap(32768);
                        arg.push_str("/unattend:");
                        arg.push_buf(path);
                        arg
                    });
                    let args: &[&WBuf] = match &unattend_arg {
                        Some(arg) => &[arg],
                        None => &[],
                    };
                    match run_hidden(&setup, args) {
                        Ok(_) => {
                            wait_for_setup_to_finish();
                            prompt_until_third(
                                &w("Windows Setup has closed.\r\n\r\nRestart the computer?"),
                                "Start Setup again",
                            );
                        }
                        Err(code) => {
                            let mut message = msg_buf();
                            message.push_str("Stage: start Windows Setup.\r\nCould not start Windows Setup.\r\n\r\nerror ");
                            message.push_u32(code);
                            error_dialog(&message);
                            prompt_until_third(&w("Restart the computer?"), "Start Setup again");
                        }
                    }
                },
                Err(message) => {
                    first_run = false;
                    error_dialog(&message);
                    prompt_until_third(&w("Restart the computer?"), "Try again");
                }
            }
        }
    }

    fn write_std(which: i32, bytes: &[u8]) {
        let handle = unsafe { GetStdHandle(which) };
        if handle.is_null() || handle as isize == INVALID_HANDLE {
            return;
        }
        let mut written: u32 = 0;
        unsafe {
            WriteFile(
                handle,
                bytes.as_ptr() as *const c_void,
                bytes.len() as u32,
                &mut written,
                core::ptr::null_mut(),
            );
        }
    }

    pub fn run() -> i32 {
        // Probing empty removable/optical letters must never pop a
        // critical-error dialog in WinPE.
        unsafe { SetErrorMode(0x0001 | 0x8000) }; // SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX
        let mut argc: i32 = 0;
        let argv = unsafe { CommandLineToArgvW(GetCommandLineW(), &mut argc) };
        if argv.is_null() || argc < 2 {
            if !argv.is_null() {
                unsafe { LocalFree(argv as Handle) };
            }
            error_dialog_str("BootraMount: no ISO path given.");
            return 2;
        }
        let arg1_ptr = unsafe { *argv.add(1) };
        let mut arg1_len = 0usize;
        while unsafe { *arg1_ptr.add(arg1_len) } != 0 {
            arg1_len += 1;
        }
        let arg1_units = unsafe { core::slice::from_raw_parts(arg1_ptr, arg1_len) };
        let mut arg1 = WBuf::with_cap(32768);
        arg1.push_wide(arg1_units);
        unsafe { LocalFree(argv as Handle) };

        if arg1.eq_ascii_ignore_case("--start") {
            return run_start();
        }
        match mount_iso_native(&arg1) {
            Ok(mount) => {
                let letter = mount.keep();
                let mut out = BBuf::with_cap(16);
                out.push(letter as u8);
                out.push_bytes(b":\n");
                write_std(-11, out.as_slice()); // STD_OUTPUT_HANDLE
                0
            }
            Err(message) => {
                let mut out = BBuf::with_cap(4096);
                out.push_utf8_wide(message.as_slice());
                out.push_bytes(b"\n");
                write_std(-12, out.as_slice()); // STD_ERROR_HANDLE
                4
            }
        }
    }
}

// Memory functions the compiler may emit calls to; there is no
// CRT to provide them. Volatile accesses stop the compiler from
// turning these loops back into calls to themselves.
#[cfg(windows)]
#[no_mangle]
pub unsafe extern "C" fn memset(
    dst: *mut core::ffi::c_void,
    val: i32,
    n: usize,
) -> *mut core::ffi::c_void {
    let d = dst as *mut u8;
    let mut i = 0;
    while i < n {
        core::ptr::write_volatile(d.add(i), val as u8);
        i += 1;
    }
    dst
}

#[cfg(windows)]
#[no_mangle]
pub unsafe extern "C" fn memcpy(
    dst: *mut core::ffi::c_void,
    src: *const core::ffi::c_void,
    n: usize,
) -> *mut core::ffi::c_void {
    let (d, s) = (dst as *mut u8, src as *const u8);
    let mut i = 0;
    while i < n {
        core::ptr::write_volatile(d.add(i), core::ptr::read_volatile(s.add(i)));
        i += 1;
    }
    dst
}

#[cfg(windows)]
#[no_mangle]
pub unsafe extern "C" fn memmove(
    dst: *mut core::ffi::c_void,
    src: *const core::ffi::c_void,
    n: usize,
) -> *mut core::ffi::c_void {
    let (d, s) = (dst as *mut u8, src as *const u8);
    if (d as usize) < (s as usize) {
        memcpy(dst, src, n)
    } else {
        let mut i = n;
        while i > 0 {
            i -= 1;
            core::ptr::write_volatile(d.add(i), core::ptr::read_volatile(s.add(i)));
        }
        dst
    }
}

#[cfg(windows)]
#[no_mangle]
pub unsafe extern "C" fn memcmp(
    a: *const core::ffi::c_void,
    b: *const core::ffi::c_void,
    n: usize,
) -> i32 {
    let (a, b) = (a as *const u8, b as *const u8);
    let mut i = 0;
    while i < n {
        let (x, y) = (
            core::ptr::read_volatile(a.add(i)),
            core::ptr::read_volatile(b.add(i)),
        );
        if x != y {
            return x as i32 - y as i32;
        }
        i += 1;
    }
    0
}

#[cfg(windows)]
#[no_mangle]
pub extern "system" fn WinMainCRTStartup() -> i32 {
    let code = imp::run();
    unsafe { imp::exit_process(code as u32) }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("BootraMount only runs on Windows");
    std::process::exit(2);
}

#[cfg(windows)]
#[no_mangle]
pub unsafe extern "C" fn wcslen(s: *const u16) -> usize {
    let mut n = 0;
    while core::ptr::read_volatile(s.add(n)) != 0 {
        n += 1;
    }
    n
}

/// Referenced by libcore's .xdata; panics abort, so this is
/// never actually called to unwind.
#[cfg(windows)]
#[no_mangle]
pub extern "C" fn rust_eh_personality() {}
