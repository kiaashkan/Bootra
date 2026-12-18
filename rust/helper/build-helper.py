#!/usr/bin/env python3
"""Build BootraMount64.exe / BootraMount32.exe (WinPE helper).

The helper is core-only Rust (see BootraMount.rs): no std, no CRT,
so nothing imports Windows 8+/10+ APIs and it launches in
Windows 7 PE. This script compiles it for x86_64 and i686,
generates COFF import libraries for exactly the Win32 functions
below (all present in Windows 7), links with rust-lld, and then
verifies each binary's import table against the whitelist,
the GUI subsystem, and the machine type. Any import outside
the whitelist fails the build.

Usage: python3 build-helper.py [--check-only]
Outputs: ../assets/BootraMount64.exe, ../assets/BootraMount32.exe
"""

import os
import struct
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ASSETS = os.path.join(HERE, "..", "assets")
SOURCE = os.path.join(HERE, "BootraMount.rs")

# dll -> {function: stdcall argument bytes on i686}
# Every function here exists in Windows 7 (most since XP/2000).
IMPORTS = {
    "kernel32.dll": {
        "ExitProcess": 4,
        "GetLogicalDrives": 0,
        "CloseHandle": 4,
        "Sleep": 4,
        "GetCurrentProcessId": 0,
        "GetCurrentProcess": 0,
        "CreateToolhelp32Snapshot": 8,
        "Process32FirstW": 8,
        "Process32NextW": 8,
        "GetModuleHandleW": 4,
        "CreateFileW": 28,
        "ReadFile": 20,
        "GetFileAttributesW": 4,
        "CopyFileW": 12,
        "CreateProcessW": 40,
        "WaitForSingleObject": 8,
        "GetExitCodeProcess": 8,
        "GetCommandLineW": 0,
        "GetEnvironmentVariableW": 12,
        "GetModuleFileNameW": 12,
        "GetStdHandle": 4,
        "WriteFile": 20,
        "LoadLibraryW": 4,
        "GetProcAddress": 8,
        "GetLastError": 0,
        "SetErrorMode": 4,
        "FindFirstVolumeW": 8,
        "FindNextVolumeW": 12,
        "FindVolumeClose": 4,
        "SetVolumeMountPointW": 8,
        "GetVolumeInformationW": 32,
        "FindFirstFileW": 8,
        "FindNextFileW": 8,
        "FindClose": 4,
        "CreateDirectoryW": 8,
        "LocalFree": 4,
        "GetProcessHeap": 0,
        "HeapAlloc": 12,
        "HeapFree": 12,
    },
    "user32.dll": {
        "MessageBoxW": 16,
        "RegisterClassW": 4,
        "CreateWindowExW": 48,
        "DefWindowProcW": 16,
        "GetMessageW": 16,
        "IsDialogMessageW": 8,
        "SetFocus": 4,
        "TranslateMessage": 4,
        "DispatchMessageW": 4,
        "PostQuitMessage": 4,
        "DestroyWindow": 4,
        "ShowWindow": 8,
        "SetForegroundWindow": 4,
        "GetSystemMetrics": 4,
        "LoadCursorW": 8,
        "SendMessageW": 16,
        "ExitWindowsEx": 8,
    },
    "gdi32.dll": {
        "GetStockObject": 4,
    },
    "advapi32.dll": {
        "RegCreateKeyExW": 36,
        "RegSetValueExW": 24,
        "RegCloseKey": 4,
        "OpenSCManagerW": 12,
        "CreateServiceW": 52,
        "OpenServiceW": 12,
        "StartServiceW": 12,
        "QueryServiceStatus": 8,
        "CloseServiceHandle": 4,
        "OpenProcessToken": 12,
        "LookupPrivilegeValueW": 12,
        "AdjustTokenPrivileges": 24,
    },
    "shell32.dll": {
        "CommandLineToArgvW": 8,
    },
}

MACHINES = {
    "64": (0x8664, "x86_64-pc-windows-gnu", "WinMainCRTStartup"),
    "32": (0x014C, "i686-pc-windows-gnu", "WinMainCRTStartup@0"),
}


def find_rustc():
    for candidate in (
        os.path.expanduser("~/.cargo/bin/rustc"),
        "rustc",
    ):
        try:
            subprocess.run([candidate, "--version"], check=True,
                           capture_output=True)
            return candidate
        except (OSError, subprocess.CalledProcessError):
            continue
    raise SystemExit("rustc not found")


def find_lld(rustc):
    sysroot = subprocess.run(
        [rustc, "--print", "sysroot"], check=True,
        capture_output=True, text=True).stdout.strip()
    verbose = subprocess.run(
        [rustc, "-vV"], check=True, capture_output=True, text=True).stdout
    host = next(line.split(": ", 1)[1] for line in verbose.splitlines()
                if line.startswith("host: "))
    lld = os.path.join(sysroot, "lib", "rustlib", host, "bin", "rust-lld")
    if not os.path.exists(lld):
        raise SystemExit(f"rust-lld not found at {lld}")
    return lld


def import_object(symbol, dll, machine, undecorate):
    """COFF short import object. Name type 3 (undecorate) turns
    the i686 symbol _MessageBoxW@16 into the import name
    MessageBoxW; name type 1 (name) keeps x86_64 names as-is."""
    name_type = 3 if undecorate else 1
    typeinfo = name_type << 2  # import type 0 = code
    data = symbol.encode() + b"\0" + dll.encode() + b"\0"
    header = struct.pack("<HHHHIIHH", 0, 0xFFFF, 0, machine, 0,
                         len(data), 0, typeinfo)
    return header + data


def archive(members):
    """ar archive with a first linker member mapping every
    symbol (and its __imp_ form) to its import object."""
    syms = sorted(
        (symbol, i)
        for i, (_, _, symbols) in enumerate(members)
        for symbol in symbols
    )
    strings = b"".join(s.encode() + b"\0" for s, _ in syms)
    linker_size = 4 + 4 * len(syms) + len(strings)
    if linker_size % 2:
        linker_size += 1
    pos = 8 + 60 + linker_size
    offsets = []
    for _, data, _ in members:
        offsets.append(pos)
        pos += 60 + len(data) + (len(data) % 2)
    linker = (
        struct.pack(">I", len(syms))
        + b"".join(struct.pack(">I", offsets[i]) for _, i in syms)
        + strings
    ).ljust(linker_size, b"\0")

    def header(name, size):
        return (
            name.encode().ljust(16)[:16]
            + b"0".ljust(12) + b"0".ljust(6) + b"0".ljust(6)
            + b"0".ljust(8) + str(size).encode().ljust(10) + b"`\n"
        )

    out = b"!<arch>\n" + header("/", linker_size) + linker
    for name, data, _ in members:
        out += header(name, len(data)) + data
        if len(data) % 2:
            out += b"\n"
    return out


def make_implib(path, dll, functions, machine, arch):
    members = []
    for func, arg_bytes in sorted(functions.items()):
        if arch == "32":
            symbol = f"_{func}@{arg_bytes}"
        else:
            symbol = func
        members.append((
            dll,
            import_object(symbol, dll, machine, undecorate=(arch == "32")),
            [symbol, "__imp_" + symbol],
        ))
    with open(path, "wb") as f:
        f.write(archive(members))


def parse_pe(path):
    """Returns (machine, subsystem, subsystem_version, imports)
    where imports is {dll_lower: [function, ...]}."""
    data = open(path, "rb").read()
    if data[:2] != b"MZ":
        raise SystemExit(f"{path}: not a PE file")
    pe_off = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe_off:pe_off + 4] != b"PE\0\0":
        raise SystemExit(f"{path}: missing PE signature")
    machine, num_sections = struct.unpack_from("<HH", data, pe_off + 4)
    opt_size = struct.unpack_from("<H", data, pe_off + 20)[0]
    opt = pe_off + 24
    magic = struct.unpack_from("<H", data, opt)[0]
    if magic == 0x20B:  # PE32+
        dir_base = opt + 112
    elif magic == 0x10B:  # PE32
        dir_base = opt + 96
    else:
        raise SystemExit(f"{path}: unknown optional header magic {magic:#x}")
    subsystem = struct.unpack_from("<H", data, opt + 68)[0]
    sub_major, sub_minor = struct.unpack_from("<HH", data, opt + 48)
    import_rva = struct.unpack_from("<I", data, dir_base + 8)[0]

    sections = []
    sec_base = opt + opt_size
    for i in range(num_sections):
        off = sec_base + i * 40
        vsize, vaddr, raw_size, raw_ptr = struct.unpack_from(
            "<IIII", data, off + 8)
        sections.append((vaddr, max(vsize, raw_size), raw_ptr))

    def rva_to_off(rva):
        for vaddr, size, raw_ptr in sections:
            if vaddr <= rva < vaddr + size:
                return raw_ptr + (rva - vaddr)
        raise SystemExit(f"{path}: RVA {rva:#x} not in any section")

    def cstr(off):
        end = data.index(b"\0", off)
        return data[off:end].decode("ascii")

    imports = {}
    if import_rva:
        desc = rva_to_off(import_rva)
        thunk_size = 8 if magic == 0x20B else 4
        ordinal_flag = 1 << (63 if magic == 0x20B else 31)
        while True:
            ilt_rva, _, _, name_rva, iat_rva = struct.unpack_from(
                "<IIIII", data, desc)
            if ilt_rva == 0 and name_rva == 0 and iat_rva == 0:
                break
            dll = cstr(rva_to_off(name_rva)).lower()
            funcs = []
            thunk = rva_to_off(ilt_rva or iat_rva)
            while True:
                if thunk_size == 8:
                    value = struct.unpack_from("<Q", data, thunk)[0]
                else:
                    value = struct.unpack_from("<I", data, thunk)[0]
                if value == 0:
                    break
                if value & ordinal_flag:
                    funcs.append(f"ordinal#{value & 0xFFFF}")
                else:
                    funcs.append(cstr(rva_to_off(value & 0x7FFFFFFF) + 2))
                thunk += thunk_size
            imports[dll] = funcs
            desc += 20
    return machine, subsystem, (sub_major, sub_minor), imports


def verify(path, arch):
    machine, subsystem, sub_version, imports = parse_pe(path)
    expected_machine = MACHINES[arch][0]
    problems = []
    if machine != expected_machine:
        problems.append(f"machine {machine:#x} != {expected_machine:#x}")
    if subsystem != 2:  # WINDOWS_GUI: no console ever
        problems.append(f"subsystem {subsystem} != 2 (Windows GUI)")
    if sub_version > (6, 1):  # must load on Windows 7 (6.1)
        problems.append(f"subsystem version {sub_version} > (6, 1)")
    for dll, funcs in sorted(imports.items()):
        allowed = IMPORTS.get(dll)
        if allowed is None:
            problems.append(f"imports unexpected DLL {dll}: {funcs}")
            continue
        for func in funcs:
            if func not in allowed:
                problems.append(f"imports non-whitelisted {dll}!{func}")
    if problems:
        raise SystemExit(f"{path} FAILED verification:\n  " +
                         "\n  ".join(problems))
    print(f"{os.path.basename(path)}: machine={machine:#06x} "
          f"subsystem=GUI {sub_version[0]}.{sub_version[1]} imports:")
    for dll, funcs in sorted(imports.items()):
        print(f"  {dll}: {', '.join(sorted(funcs))}")
    return imports


def core_rlibs(rustc, target):
    """libcore + compiler_builtins for the target: --emit=obj only
    produces our crate's object, core references must link too."""
    import glob
    sysroot = subprocess.run(
        [rustc, "--print", "sysroot"], check=True,
        capture_output=True, text=True).stdout.strip()
    libdir = os.path.join(sysroot, "lib", "rustlib", target, "lib")
    rlibs = []
    for name in ("libcore-*.rlib", "libcompiler_builtins-*.rlib"):
        matches = sorted(glob.glob(os.path.join(libdir, name)))
        if not matches:
            raise SystemExit(f"{name} not found in {libdir}")
        rlibs.append(matches[-1])
    return rlibs


def build(arch, rustc, lld, tmp):
    machine, target, entry = MACHINES[arch]
    obj = os.path.join(tmp, f"BootraMount{arch}.o")
    subprocess.run(
        [rustc, "--edition", "2021", "-O",
         "-C", "panic=abort", "-C", "opt-level=2",
         "-C", "codegen-units=1", "-C", "debuginfo=0",
         "--remap-path-prefix", os.path.expanduser("~") + "=/build",
         "--target", target, "--crate-type", "bin",
         f"--emit=obj={obj}", SOURCE],
        check=True)
    implibs = []
    for dll, functions in IMPORTS.items():
        lib = os.path.join(tmp, f"lib{dll}.{arch}.lib")
        make_implib(lib, dll, functions, machine, arch)
        implibs.append(lib)
    out = os.path.join(ASSETS, f"BootraMount{arch}.exe")
    args = [lld, "-flavor", "link",
            f"/MACHINE:{'X64' if arch == '64' else 'X86'}",
            "/SUBSYSTEM:WINDOWS", f"/ENTRY:{entry}",
            "/OPT:REF", "/OPT:ICF", "/DYNAMICBASE", "/NXCOMPAT",
            f"/OUT:{out}", obj] + core_rlibs(rustc, target) + implibs
    if arch == "64":
        args.insert(6, "/HIGHENTROPYVA")
    else:
        # compiler_builtins objects carry no SEH table.
        args.insert(6, "/SAFESEH:NO")
    subprocess.run(args, check=True)
    print(f"built {out} ({os.path.getsize(out)} bytes)")
    verify(out, arch)


def main():
    check_only = "--check-only" in sys.argv[1:]
    if check_only:
        for arch in ("64", "32"):
            verify(os.path.join(ASSETS, f"BootraMount{arch}.exe"), arch)
        return
    rustc = find_rustc()
    lld = find_lld(rustc)
    with tempfile.TemporaryDirectory() as tmp:
        for arch in ("64", "32"):
            build(arch, rustc, lld, tmp)


if __name__ == "__main__":
    main()
