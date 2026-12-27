//! Bootra core logic: Multi (copy-ISO) and Single (one ISO) modes.
//!
//! Bootra prepares a USB drive once (small FAT32 boot partition with
//! GRUB + wimboot, large NTFS data partition). The user then copies
//! Windows ISO files onto the data partition in Explorer; at boot GRUB
//! finds them and boots the chosen one. There is no ISO selection in
//! the app. Disk-touching operations live in `engine` (Windows only);
//! everything here is pure and testable anywhere. Zero external crates.

pub mod engine;
pub mod json;
pub mod sha256;

pub const APP_NAME: &str = "Bootra";
pub const APP_VERSION: &str = "0.8.0";
/// Internal label of the hidden FAT32 boot partition (SECOND on disk
/// since v0.6.1, no drive letter after prepare, so Explorer shows one
/// drive only). Data is first: Windows 7 mounts only the first
/// partition of removable USB media (proven on real hardware
/// 2026-12-10: Win7 PE saw the old first boot partition as H: and
/// never saw the data partition), so the ISO partition must be first
/// for Windows 7 to see it at all. UEFI firmware and GRUB find the
/// second (boot/ESP) partition fine, as Ventoy's layout proves.
pub const BOOT_VOLUME_LABEL: &str = "BOOTRABOOT";
/// Label of the visible NTFS data partition; ISOs are copied to its root.
pub const DATA_VOLUME_LABEL: &str = "BOOTRA";
/// Labels used by v0.4.2 and earlier (boot BOOTRA + data BOOTDATA, both
/// with drive letters); still recognized for status and update, and
/// migrated to the current labels by an update.
pub const LEGACY_BOOT_VOLUME_LABEL: &str = "BOOTRA";
pub const LEGACY_DATA_VOLUME_LABEL: &str = "BOOTDATA";
/// Marker file at the root of the data partition; GRUB and WinPE find
/// the data partition by searching for it.
pub const DATA_MARKER: &str = "BootraCopyMode.txt";
/// Drive-icon files at the root of the data partition: Explorer shows
/// the Bootra logo as the drive icon. Both are hidden+system so the
/// drive stays clean. autorun.inf carries icon/label only - never
/// open/action, so nothing auto-runs.
pub const DRIVE_ICON_FILE: &str = "bootra.ico";
pub const AUTORUN_FILE: &str = "autorun.inf";
/// The one fixed Bootra code . Prepare writes this exact string into the marker
/// file on every drive, and Update is enabled only when the
/// connected drive's marker contains this exact code (plus the
/// strict layout check). It is the same for every drive and every
/// version - never random, never per-drive - and must never
/// change, or every previously prepared drive would be locked out
/// of Update. It is an identification code, not a secret.
/// The public source copy deliberately carries a placeholder
/// here instead of the real code, so a build from public source
/// writes/checks the placeholder and its Update stays disabled
/// for drives prepared by the official build (and vice versa);
/// only the official build carries the real fixed code.
pub const BOOTRA_FIXED_CODE: &str = "BOOTRA-CODE-REPLACE-WITH-YOUR-OWN";
/// Marker line prefix carrying the fixed code.
pub const BOOTRA_CODE_LINE_PREFIX: &str = "Bootra code: ";
/// Boot partition size for a new Prepare . 50 MiB is a valid FAT32
/// volume on 512-byte-sector media (FAT32 needs >= 65525 clusters;
/// ~33 MiB minimum at 512-byte clusters), and the format step pins
/// a 512-byte allocation unit so Windows cannot pick a larger
/// cluster size that would drop the cluster count below the FAT32
/// minimum. Drives prepared by older versions have a 256 MB boot
/// partition; classify_prepared still recognizes them (<= 512 MB)
/// and Update keeps their size - only Start/Prepare (erase)
/// creates the 50 MB layout.
pub const BOOT_PARTITION_MB: i64 = 50;
const GIB: i64 = 1024 * 1024 * 1024;

/// Environment for every child process Bootra starts (powershell.exe,
/// bcdedit.exe, icacls.exe). Bootra runs elevated
/// (requireAdministrator), so a child must never inherit the
/// parent's environment: a crafted PSModulePath/PATH/TEMP in the
/// launching environment could otherwise make PowerShell
/// auto-load a planted module or use a planted temp folder with
/// administrator rights (v0.7.6 security fix). The engine clears
/// the environment and applies exactly this allowlist, derived
/// only from the real system directory (GetSystemDirectoryW),
/// never from environment variables. `system_dir` is e.g.
/// `C:\\Windows\\System32`.
pub fn child_env(system_dir: &str) -> Vec<(String, String)> {
    let sys = system_dir.trim_end_matches(['\\', '/']);
    // Windows root = parent of System32 (C:\\Windows).
    let win_root = match sys.rfind('\\') {
        Some(i) if i > 0 => &sys[..i],
        _ => sys,
    };
    // Drive root ("C:") for the standard folders PowerShell and
    // the Storage/CIM stack expect in the environment. The
    // v0.7.6 allowlist omitted them (and USERPROFILE, added by
    // the engine from the process token), and on a real machine
    // the helper then failed before listing any disk (exit 1,
    // field report 2026-12-26). Everything here is still derived
    // only from the real system directory, never inherited.
    let drive = if win_root.len() >= 2 && win_root.as_bytes()[1] == b':' {
        &win_root[..2]
    } else {
        "C:"
    };
    let processors = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .to_string();
    let mut env: Vec<(String, String)> = vec![
        ("SystemRoot".into(), win_root.into()),
        ("windir".into(), win_root.into()),
        (
            "PATH".into(),
            format!("{sys};{sys}\\Wbem;{sys}\\WindowsPowerShell\\v1.0"),
        ),
        // System modules only: Storage and
        // Microsoft.PowerShell.Utility both live under
        // $PSHOME\Modules. The default Program Files entry is
        // dropped - nothing Bootra uses lives there, and a
        // shorter path is a smaller hijack surface. The helper
        // script also re-pins this and imports both modules by
        // absolute path (field report 2026-12-26: qualified
        // Utility cmdlets were not recognized mid-Write).
        (
            "PSModulePath".into(),
            format!("{sys}\\WindowsPowerShell\\v1.0\\Modules"),
        ),
        (
            "PATHEXT".into(),
            ".COM;.EXE;.BAT;.CMD;.VBS;.JS;.WSF;.MSC".into(),
        ),
        ("COMSPEC".into(), format!("{sys}\\cmd.exe")),
        ("TEMP".into(), format!("{win_root}\\Temp")),
        ("TMP".into(), format!("{win_root}\\Temp")),
        ("OS".into(), "Windows_NT".into()),
        ("ProgramFiles".into(), format!("{drive}\\Program Files")),
        (
            "ProgramFiles(x86)".into(),
            format!("{drive}\\Program Files (x86)"),
        ),
        (
            "CommonProgramFiles".into(),
            format!("{drive}\\Program Files\\Common Files"),
        ),
        (
            "CommonProgramFiles(x86)".into(),
            format!("{drive}\\Program Files (x86)\\Common Files"),
        ),
        ("ProgramW6432".into(), format!("{drive}\\Program Files")),
        (
            "CommonProgramW6432".into(),
            format!("{drive}\\Program Files\\Common Files"),
        ),
        ("DriverData".into(), format!("{win_root}\\System32\\Drivers\\DriverData")),
        ("ProgramData".into(), format!("{drive}\\ProgramData")),
        ("ALLUSERSPROFILE".into(), format!("{drive}\\ProgramData")),
        ("PUBLIC".into(), format!("{drive}\\Users\\Public")),
        ("PROCESSOR_ARCHITECTURE".into(), "AMD64".into()),
        ("NUMBER_OF_PROCESSORS".into(), processors),
    ];
    // SystemDrive (e.g. "C:") only when the path really has one.
    let bytes = win_root.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        env.push(("SystemDrive".into(), win_root[..2].into()));
    }
    env
}

/// icacls arguments that lock a Bootra folder on the writable NTFS
/// data partition (the hidden `bootra`/`boot` mirror GRUB and
/// WinPE load executables from) to Administrators/SYSTEM full
/// control and read+execute for standard users, with inheritance
/// from the user-writable partition root removed (v0.7.6 security
/// fix). SIDs, not account names, so it works on any Windows
/// language. Prepare/Update run elevated, so they keep full
/// access; a non-admin process can no longer swap wimboot, the
/// WinPE helper or grub.cfg on the data partition.
pub fn icacls_lock_args(path: &str) -> Vec<String> {
    vec![
        path.into(),
        "/inheritance:r".into(),
        "/grant:r".into(),
        // Administrators, SYSTEM: full; Users: read+execute.
        "*S-1-5-32-544:(OI)(CI)F".into(),
        "*S-1-5-18:(OI)(CI)F".into(),
        "*S-1-5-32-545:(OI)(CI)RX".into(),
        "/T".into(),
        "/C".into(),
        "/Q".into(),
    ]
}

/// GRUB snippet that sets $bootdev to the Bootra partition,
/// probing the disk GRUB itself was booted from FIRST (v0.7.6
/// security fix). Before, hd0 was always probed before hd1, so
/// when the USB drive enumerated as hd1 a planted
/// BootraCopyMode.txt + bootra/grub.cfg on the internal disk
/// (hd0) hijacked the boot. The boot disk is derived from
/// $cmdpath (EFI: the ESP GRUB was loaded from), $root/$prefix
/// (BIOS: the boot drive / the partition embed.cfg found), then
/// $cmddevice; only if none of those names a disk, or that disk
/// has no Bootra partition, are the other disks probed, with
/// `search` as the last fallback. Within a disk the data
/// (marker) partition is still preferred over the boot
/// partition (v0.7.3 HP Legacy fix). The same text is embedded
/// in grub/embed.cfg; keep the two in sync (a test checks).
pub fn grub_bootdev_probe() -> String {
    format!(
        r#"set bootdisk=""
for src in "$cmdpath" "$root" "$prefix" "$cmddevice"; do
  if [ -z "$bootdisk" ]; then
    regexp --set=1:bootdisk '^\(?(hd[0-9]+)[,)]' "$src"
  fi
  if [ -z "$bootdisk" ]; then
    regexp --set=1:bootdisk '^(hd[0-9]+)$' "$src"
  fi
done
set bootdev=""
for pass in 1 2; do
  for dev in $bootdisk,msdos1 $bootdisk,gpt1 $bootdisk,msdos2 $bootdisk,gpt2 hd0,msdos1 hd0,gpt1 hd0,msdos2 hd0,gpt2 hd1,msdos1 hd1,gpt1 hd1,msdos2 hd1,gpt2 hd2,msdos1 hd2,gpt1 hd2,msdos2 hd2,gpt2 hd3,msdos1 hd3,gpt1 hd3,msdos2 hd3,gpt2; do
    if [ -z "$bootdev" ]; then
      set try=1
      set devdisk=""
      regexp --set=1:devdisk '^(hd[0-9]+),' "$dev"
      if [ -z "$devdisk" ]; then set try=0; fi
      if [ "$pass" = "1" ]; then
        if [ "$devdisk" != "$bootdisk" ]; then set try=0; fi
      fi
      if [ "$try" = "1" ]; then
        if [ -f ($dev)/{marker} ]; then
          if [ -f ($dev)/bootra/grub.cfg ]; then
            set bootdev="$dev"
          fi
        fi
      fi
    fi
  done
done
if [ -z "$bootdev" ]; then
  search --no-floppy --file /bootra/grub.cfg --set=bootdev
fi"#,
        marker = DATA_MARKER
    )
}

/// Display-only cleanup for drive serial / unique-id strings, which often
/// carry non-printable or non-ASCII garbage that renders as tofu boxes.
/// Identity comparison must keep using the raw value, never this.
pub fn sanitize_display_id(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        "unknown".to_string()
    } else {
        cleaned
    }
}

/// Extracts the first meaningful line(s) from a failed tool's stderr.
/// PowerShell's formatted error puts the exception message first, then
/// decoration (`+ ~~~~`, `CategoryInfo`, ...) that must not fill dialogs.
pub fn meaningful_error_text(text: &str) -> String {
    fn is_decoration(line: &str) -> bool {
        line.is_empty()
            || line
                .chars()
                .all(|c| matches!(c, '~' | '+' | '-' | '=' | ' '))
            || line.starts_with("+ ")
            || line.starts_with("CategoryInfo")
            || line.contains("FullyQualifiedErrorId")
            || line.starts_with("At line:")
            || (line.starts_with("At ") && line.contains(".ps1"))
    }
    let mut picked: Vec<&str> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if is_decoration(line) {
            continue;
        }
        picked.push(line);
        if picked.len() >= 6 {
            break;
        }
    }
    if picked.is_empty() {
        picked = text
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .take(6)
            .collect();
    }
    let joined = picked.join("\n");
    if joined.chars().count() > 1200 {
        let truncated: String = joined.chars().take(1197).collect();
        format!("{truncated}...")
    } else {
        joined
    }
}

// ============================================================================
// Settings (only what applies to preparing a copy-ISO drive)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootMode {
    Both,
    Uefi,
    Legacy,
}

impl BootMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            BootMode::Both => "Both",
            BootMode::Uefi => "UEFI",
            BootMode::Legacy => "Legacy",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartitionStyle {
    Mbr,
    Gpt,
}

impl PartitionStyle {
    pub fn as_str(&self) -> &'static str {
        match self {
            PartitionStyle::Mbr => "MBR",
            PartitionStyle::Gpt => "GPT",
        }
    }
    /// First sector available for the GRUB legacy core image: right after
    /// the MBR, or after the GPT header + entries (sectors 0..33).
    /// Parses the PartitionStyle string Windows reports for a disk
    /// ("MBR"/"GPT"). Anything else (RAW, unknown) is None: an update
    /// must never guess the style, because the legacy core image goes
    /// to a different sector for MBR (LBA 1) than for GPT (LBA 34) -
    /// writing it at the MBR offset on a GPT disk would overwrite the
    /// GPT partition entries.
    pub fn parse(s: &str) -> Option<PartitionStyle> {
        if s.eq_ignore_ascii_case("MBR") {
            Some(PartitionStyle::Mbr)
        } else if s.eq_ignore_ascii_case("GPT") {
            Some(PartitionStyle::Gpt)
        } else {
            None
        }
    }
    pub fn core_lba(&self) -> u64 {
        match self {
            PartitionStyle::Mbr => 1,
            PartitionStyle::Gpt => 34,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub boot_mode: BootMode,
    pub partition_style: PartitionStyle,
    pub timeout_sec: i64,
    pub win11_bypass: bool,
    pub verify_after_write: bool,
    /// Multi only: install the shim Secure Boot chain (signed
    /// GRUB + MokManager + enrollment cert). Off = GRUB direct,
    /// Secure Boot must be off in BIOS. Single ignores this:
    /// Windows' own boot files are Microsoft-signed.
    pub secure_boot: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            boot_mode: BootMode::Both,
            partition_style: PartitionStyle::Mbr,
            timeout_sec: 10,
            win11_bypass: false,
            verify_after_write: true,
            secure_boot: true,
        }
    }
}

// ============================================================================
// Two independent modes (v0.8.0): Multi and Single are separate tabs with
// separate state. Switching tabs never carries selections or settings
// across; each state lives untouched while the other mode is shown.
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppMode { Multi, Single }

#[derive(Debug, Clone, PartialEq)]
pub struct MultiState { pub settings: Settings }
impl Default for MultiState { fn default() -> Self { MultiState { settings: Settings::default() } } }

#[derive(Debug, Clone, PartialEq)]
pub struct SingleState {
    pub settings: Settings,
    pub iso_path: Option<String>,
}
impl Default for SingleState {
    fn default() -> Self {
        // Single boots its one ISO directly: no menu, no timeout.
        let mut settings = Settings::default();
        settings.timeout_sec = 0;
        SingleState { settings, iso_path: None }
    }
}
impl SingleState {
    /// Settings actually written for Single: timeout forced to 0 so
    /// GRUB boots the one ISO immediately without showing a menu.
    pub fn effective_settings(&self) -> Settings {
        let mut s = self.settings.clone();
        s.timeout_sec = 0;
        s
    }
    pub fn validate(&self, disk_size_bytes: i64, iso_size_bytes: Option<i64>) -> Result<(), String> {
        let path = self.iso_path.as_deref().ok_or("Select an ISO file first.")?;
        if !is_iso_filename(path) {
            return Err("The selected file is not an .iso file.".into());
        }
        let iso = iso_size_bytes.ok_or("The selected ISO file could not be read.")?;
        if iso <= 0 { return Err("The selected ISO file is empty.".into()); }
        if !iso_fits(iso, disk_size_bytes) {
            return Err("The ISO file is larger than the USB drive.".into());
        }
        let check = settings_valid(&self.effective_settings(), disk_size_bytes);
        if !check.ok { return Err(check.errors.join("\n")); }
        Ok(())
    }
}

// ===========================================================================
// Single mode layout (v0.8.0 redesign, 2026-12-26): ONE visible FAT32
// partition, formatted once, ISO files extracted onto it, booted
// directly with the ISO's own boot files (bootmgr + BCD for Legacy,
// efi/boot/boot*.efi + EFI BCD for UEFI). No second boot partition,
// no mirror, no GRUB menu - like Rufus. Multi is unchanged.
// ===========================================================================

/// Marker at the root of a Single drive. Distinct from the Multi
/// marker (which carries the fixed Update code): a Single drive has
/// no Multi Update, and the WinPE helper finds the extracted Setup
/// files by this marker.
pub const SINGLE_MARKER: &str = "BootraSingle.txt";

pub fn single_marker_content(iso_file_name: &str) -> String {
    format!(
        "Bootra Single drive\r\nWritten from: {iso_file_name}\r\nThis drive boots that Windows directly. To change it, write it again in the Bootra Single tab.\r\n"
    )
}

/// Largest file FAT32 can hold.
pub const FAT32_MAX_FILE_BYTES: u64 = 0xFFFF_FFFF;
/// Split part size for install.wim (DISM /Split-Image FileSize is
/// in MB); comfortably below the FAT32 limit.
pub const SINGLE_SPLIT_MB: u64 = 3800;

/// What Single extraction must do with one ISO file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SingleFileAction {
    /// Copy as-is (fits FAT32).
    Copy,
    /// install.wim over 4 GB: DISM split into install.swm parts,
    /// which Windows Setup reads natively.
    SplitWim,
    /// install.esd over 4 GB: DISM export to install.wim first,
    /// then split (ESD cannot be split directly).
    ConvertEsdThenSplit,
    /// Any other file over 4 GB cannot live on FAT32.
    Reject,
}

pub fn single_file_action(relative_path: &str, size_bytes: u64) -> SingleFileAction {
    if size_bytes <= FAT32_MAX_FILE_BYTES {
        return SingleFileAction::Copy;
    }
    let lower = relative_path.replace('/', "\\").to_ascii_lowercase();
    let name = lower.rsplit('\\').next().unwrap_or("");
    let in_sources = lower.contains("\\sources\\") || lower.starts_with("sources\\");
    if in_sources && name == "install.wim" {
        SingleFileAction::SplitWim
    } else if in_sources && name == "install.esd" {
        SingleFileAction::ConvertEsdThenSplit
    } else {
        SingleFileAction::Reject
    }
}

/// Boot files found inside the selected ISO (checked before erase).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SingleIsoBoot {
    pub efi_x64: bool,
    pub efi_ia32: bool,
    pub efi_bcd: bool,
    pub bootmgr: bool,
    pub legacy_bcd: bool,
    pub bootsect: bool,
    pub is_setup: bool,
    /// Setup media with no EFI boot files (Windows 7/Vista era):
    /// its WinPE needs the xHCI helper injection.
    pub legacy_windows: bool,
}

/// The boot paths a Single write will actually install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SinglePlan {
    pub uefi: bool,
    pub legacy: bool,
    pub notes: Vec<String>,
}

/// Decide UEFI/Legacy for Single from the selected boot mode and
/// the ISO's own boot files. Fails BEFORE any erase when the
/// chosen mode cannot boot this ISO; "Both" degrades to the one
/// path the ISO supports, with a clear note (e.g. Windows 7 x86
/// has no EFI boot files, so it is Legacy-only).
pub fn single_plan(mode: BootMode, iso: &SingleIsoBoot) -> Result<SinglePlan, String> {
    let uefi_possible = (iso.efi_x64 || iso.efi_ia32) && iso.efi_bcd;
    let legacy_possible = iso.bootmgr && iso.legacy_bcd;
    let mut notes = Vec::new();
    match mode {
        BootMode::Uefi => {
            if !uefi_possible {
                return Err(
                    "This ISO has no UEFI boot files (efi\\boot\\bootx64.efi / bootia32.efi with an EFI BCD), so it cannot boot in UEFI mode. Choose Legacy or Both, or pick another ISO. Nothing was changed on the drive."
                        .into(),
                );
            }
            Ok(SinglePlan { uefi: true, legacy: false, notes })
        }
        BootMode::Legacy => {
            if !legacy_possible {
                return Err(
                    "This ISO has no Legacy boot files (bootmgr, boot\\BCD), so it cannot boot in Legacy mode. Choose UEFI or Both, or pick another ISO. Nothing was changed on the drive."
                        .into(),
                );
            }
            Ok(SinglePlan { uefi: false, legacy: true, notes })
        }
        BootMode::Both => {
            if !uefi_possible && !legacy_possible {
                return Err(
                    "This ISO has neither UEFI nor Legacy boot files, so a Single drive from it could not boot. Nothing was changed on the drive."
                        .into(),
                );
            }
            if !uefi_possible {
                notes.push(
                    "This ISO has no UEFI boot files, so the drive will boot in Legacy mode only."
                        .into(),
                );
            }
            if !legacy_possible {
                notes.push(
                    "This ISO has no Legacy boot files, so the drive will boot in UEFI mode only."
                        .into(),
                );
            }
            Ok(SinglePlan {
                uefi: uefi_possible,
                legacy: legacy_possible,
                notes,
            })
        }
    }
}

/// Files Single verification requires on the finished drive.
/// ONLY Single boot files and the extracted sources - never
/// grub.cfg or a bootra folder (that was the fix3 bug: a Single
/// drive failed verification against Multi expectations).
/// `prefix` is "", "x64\\" or "x86\\" for dual-arch media;
/// `wim_rel` is the extracted boot.wim relative path.
pub fn single_verify_paths(
    plan: &SinglePlan,
    iso: &SingleIsoBoot,
    prefix: &str,
    wim_rel: &str,
) -> Vec<String> {
    let mut paths = vec![SINGLE_MARKER.to_string(), wim_rel.to_string()];
    if plan.legacy {
        paths.push("bootmgr".into());
        paths.push("boot\\BCD".into());
    }
    if plan.uefi {
        if iso.efi_x64 {
            paths.push("efi\\boot\\bootx64.efi".into());
        }
        if iso.efi_ia32 {
            paths.push("efi\\boot\\bootia32.efi".into());
        }
        paths.push("efi\\microsoft\\boot\\BCD".into());
    }
    if iso.is_setup {
        paths.push(format!("{prefix}setup.exe"));
    }
    paths
}

/// autounattend.xml carrying only the Windows 11 LabConfig bypass
/// (the Rufus method), written at the Single drive root when the
/// bypass toggle is on. Setup reads it automatically; no boot.wim
/// modification is needed for modern media.
pub fn single_bypass_unattend(arch: &str) -> String {
    let mut cmds = String::new();
    for (i, name) in [
        "BypassTPMCheck",
        "BypassSecureBootCheck",
        "BypassRAMCheck",
        "BypassCPUCheck",
        "BypassStorageCheck",
    ]
    .iter()
    .enumerate()
    {
        cmds.push_str(&format!(
            "<RunSynchronousCommand wcm:action=\"add\"><Order>{}</Order><Path>reg add HKLM\\SYSTEM\\Setup\\LabConfig /v {name} /t REG_DWORD /d 1 /f</Path></RunSynchronousCommand>",
            i + 1
        ));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<unattend xmlns=\"urn:schemas-microsoft-com:unattend\" xmlns:wcm=\"http://schemas.microsoft.com/WMIConfig/2002/State\">\r\n<settings pass=\"windowsPE\"><component name=\"Microsoft-Windows-Setup\" processorArchitecture=\"{arch}\" publicKeyToken=\"31bf3856ad364e35\" language=\"neutral\" versionScope=\"nonSxS\"><RunSynchronous>{cmds}</RunSynchronous></component></settings>\r\n</unattend>\r\n"
    )
}

/// MBR boot code for Single Legacy: loads the active partition's
/// boot sector (written by the ISO's own bootsect.exe /nt60, which
/// loads bootmgr) to 0000:7C00 and jumps to it. EDD (int 13h
/// AH=42h) with CHS fallback. Hand-written, position-independent
/// after relocating itself to 0600; the partition table (bytes
/// 446..510) is preserved by the caller, only code + signature
/// are written. Works for MBR style and for GPT style via the
/// hybrid entry below, so GPT + Legacy needs no GRUB.
pub const SINGLE_MBR_CODE: &[u8] = &[
    0xFA, // cli
    0x31, 0xC0, // xor ax,ax
    0x8E, 0xD0, // mov ss,ax
    0xBC, 0x00, 0x7C, // mov sp,7C00
    0x8E, 0xD8, // mov ds,ax
    0x8E, 0xC0, // mov es,ax
    0xFB, // sti
    // relocate 512 bytes 7C00 -> 0600
    0xBE, 0x00, 0x7C, // mov si,7C00
    0xBF, 0x00, 0x06, // mov di,0600
    0xB9, 0x00, 0x02, // mov cx,0200
    0xFC, // cld
    0xF3, 0xA4, // rep movsb
    // jmp 0000:061E (continue relocated; offset of next instr)
    0xEA, 0x1E, 0x06, 0x00, 0x00,
    // --- relocated code runs at 0600+; labels are 0600-based ---
    // scan partition entries at 0600+446=07BE for boot flag 0x80
    0xBE, 0xBE, 0x07, // mov si,07BE
    0xB9, 0x04, 0x00, // mov cx,4
    // scan: cmp byte [si],80h ; je found ; add si,16 ; loop scan
    0x80, 0x3C, 0x80, // cmp byte [si],0x80
    0x74, 0x07, // je found (+8)
    0x83, 0xC6, 0x10, // add si,16
    0xE2, 0xF6, // loop scan (-10, back to cmp)
    0xEB, 0xFE, // hang: jmp hang (no active partition)
    // found: si -> active entry; save it in bp for the PBR
    0x89, 0xF5, // mov bp,si (fix5: was 89 EE = mov si,bp, so bp stayed 0 and the PBR got DS:SI=0)
    // check EDD: mov ah,41h ; mov bx,55AAh ; int 13h ; jc chs
    0xB4, 0x41, // mov ah,41
    0xBB, 0xAA, 0x55, // mov bx,55AA
    0xCD, 0x13, // int 13
    0x72, 0x41, // jc chs (fix5: was 0x42, landing one byte into the CHS code)
    0x81, 0xFB, 0x55, 0xAA, // cmp bx,AA55
    0x75, 0x3B, // jne chs (fix5: was 0x3D, landing two bytes into the CHS code)
    // build disk address packet at 0500: size16,res0,count1,buf 0000:7C00,lba from entry+8
    0xBF, 0x00, 0x05, // mov di,0500
    0xC6, 0x05, 0x10, // mov byte [di],16
    0xC6, 0x45, 0x01, 0x00, // mov byte [di+1],0
    0xC7, 0x45, 0x02, 0x01, 0x00, // mov word [di+2],1
    0xC7, 0x45, 0x04, 0x00, 0x7C, // mov word [di+4],7C00
    0xC7, 0x45, 0x06, 0x00, 0x00, // mov word [di+6],0
    0x8B, 0x44, 0x08, // mov ax,[si+8]
    0x89, 0x45, 0x08, // mov [di+8],ax
    0x8B, 0x44, 0x0A, // mov ax,[si+10]
    0x89, 0x45, 0x0A, // mov [di+10],ax
    0xC7, 0x45, 0x0C, 0x00, 0x00, // mov word [di+12],0
    0xC7, 0x45, 0x0E, 0x00, 0x00, // mov word [di+14],0
    0xB4, 0x42, // mov ah,42
    0x89, 0xFE, // mov si,di
    0xCD, 0x13, // int 13
    0x72, 0x02, // jc hang2 (+2) -- cannot fall back: si changed
    0xEB, 0x12, // jmp boot (+12)
    0xEB, 0xFE, // hang2: jmp hang2
    // chs: dh=head [si+1], cx=sector/cyl [si+2], ax=7C00 buffer es:bx
    0x8A, 0x74, 0x01, // mov dh,[si+1]
    0x8B, 0x4C, 0x02, // mov cx,[si+2]
    0xBB, 0x00, 0x7C, // mov bx,7C00
    0xB8, 0x01, 0x02, // mov ax,0201
    0xCD, 0x13, // int 13
    0x72, 0xFE, // jc hang (self)
    // boot: ds:si -> partition entry (PBR convention), dl = drive
    0x89, 0xEE, // mov si,bp
    0xEA, 0x00, 0x7C, 0x00, 0x00, // jmp 0000:7C00
];

/// Build the Single sector 0 from the existing sector: our MBR
/// code + preserved disk signature/partition table. For GPT
/// style a hybrid entry is added: entry 0 stays the protective
/// GPT entry (type 0xEE, not active), entry 1 describes the real
/// single partition as active FAT32 so BIOS/MBR code can boot it
/// while UEFI/Windows keep using the GPT. (Hybrid MBRs are the
/// standard gdisk technique; Windows ignores the hybrid entries
/// when a valid GPT exists.)
fn chs_from_lba(lba: u32) -> [u8; 3] {
    const HEADS: u32 = 255;
    const SPT: u32 = 63;
    let cyl = lba / (HEADS * SPT);
    if cyl > 1023 {
        return [0xFE, 0xFF, 0xFF];
    }
    let temp = lba % (HEADS * SPT);
    let head = temp / SPT;
    let sec = (temp % SPT) + 1;
    [
        head as u8,
        ((sec & 0x3F) | ((cyl >> 2) & 0xC0)) as u8,
        (cyl & 0xFF) as u8,
    ]
}

pub fn single_sector0(
    existing: &[u8],
    style: PartitionStyle,
    partition_offset_bytes: u64,
    partition_size_bytes: u64,
) -> Vec<u8> {
    let mut out = vec![0u8; 512];
    if existing.len() >= 512 {
        out.copy_from_slice(&existing[..512]);
    }
    out[..SINGLE_MBR_CODE.len()].copy_from_slice(SINGLE_MBR_CODE);
    if style == PartitionStyle::Mbr {
        // fix5: do not trust that the active flag survived
        // partitioning/formatting (a missing 0x80 makes the MBR
        // code hang on a black screen with a blinking cursor -
        // exactly KiA's fix4 photo). Force exactly one active
        // entry: the one whose LBA start matches this partition.
        let want_lba = (partition_offset_bytes / 512) as u32;
        let mut matched = false;
        for i in 0..4 {
            let e = 446 + i * 16;
            let lba = u32::from_le_bytes(out[e + 8..e + 12].try_into().unwrap());
            if lba == want_lba && out[e + 4] != 0 {
                out[e] = 0x80;
                if out[e + 4] == 0x0B {
                    out[e + 4] = 0x0C; // FAT32 LBA, not CHS
                }
                matched = true;
            } else if out[e] == 0x80 {
                out[e] = 0x00;
            }
        }
        if !matched {
            // No table entry describes the partition (Windows
            // cache had not flushed it): write entry 0 ourselves.
            let e = 446;
            let sectors = (partition_size_bytes / 512).min(0xFFFF_FFFF) as u32;
            let end_lba = want_lba.saturating_add(sectors.saturating_sub(1));
            out[e] = 0x80;
            out[e + 1..e + 4].copy_from_slice(&chs_from_lba(want_lba));
            out[e + 4] = 0x0C;
            out[e + 5..e + 8].copy_from_slice(&chs_from_lba(end_lba));
            out[e + 8..e + 12].copy_from_slice(&want_lba.to_le_bytes());
            out[e + 12..e + 16].copy_from_slice(&sectors.to_le_bytes());
        }
    }
    if style == PartitionStyle::Gpt {
        // Entry 1 (offset 462): active, FAT32 LBA type, real CHS
        // start/end (saturated past 1023 cyl), LBA start/size capped to 32 bits.
        let e = 462;
        let lba = (partition_offset_bytes / 512).min(0xFFFF_FFFF) as u32;
        let sectors = (partition_size_bytes / 512).min(0xFFFF_FFFF) as u32;
        let end_lba = lba.saturating_add(sectors.saturating_sub(1));
        out[e] = 0x80;
        out[e + 1..e + 4].copy_from_slice(&chs_from_lba(lba));
        out[e + 4] = 0x0C;
        out[e + 5..e + 8].copy_from_slice(&chs_from_lba(end_lba));
        out[e + 8..e + 12].copy_from_slice(&lba.to_le_bytes());
        out[e + 12..e + 16].copy_from_slice(&sectors.to_le_bytes());
        // Entries 2 and 3 unused.
        out[478..510].fill(0);
    }
    out[510] = 0x55;
    out[511] = 0xAA;
    out
}

/// Native FAT32 partition boot code (fix8): stage 1 lives in
/// the PBR at offset 90, loads stage 2 from partition sectors
/// 2..5 (reserved area), stage 2 walks the FAT32 root directory
/// chain, loads BOOTMGR via its FAT chain to 2000:0000 and
/// jumps to it. Replaces bootsect.exe entirely: launching the
/// ISO's bootsect from the letterless volume-GUID mount failed
/// with os error 87 on KiA's machine after a full extraction.
pub const SINGLE_PBR_STAGE1: &[u8] = &[
    0xFA, 0x31, 0xC0, 0x8E, 0xD0, 0xBC, 0x00, 0x7C, 0x8E, 0xD8, 0x8E, 0xC0,
    0xFB, 0x88, 0x16, 0x02, 0xF9, 0xB0, 0x31, 0xE8, 0x47, 0x00, 0xBE, 0x00,
    0x05, 0xC6, 0x04, 0x10, 0xC6, 0x44, 0x01, 0x00, 0xC7, 0x44, 0x02, 0x04,
    0x00, 0xC7, 0x44, 0x04, 0x00, 0x7E, 0xC7, 0x44, 0x06, 0x00, 0x00, 0x66,
    0xA1, 0x1C, 0x7C, 0x66, 0x83, 0xC0, 0x02, 0x66, 0x89, 0x44, 0x08, 0x66,
    0xC7, 0x44, 0x0C, 0x00, 0x00, 0x00, 0x00, 0x8A, 0x16, 0x02, 0xF9, 0xB4,
    0x42, 0xCD, 0x13, 0x72, 0x03, 0xE9, 0x56, 0x01, 0xB0, 0x45, 0xE8, 0x08,
    0x00, 0xB0, 0x31, 0xE8, 0x03, 0x00, 0xF4, 0xEB, 0xFD, 0x53, 0xB4, 0x0E,
    0x31, 0xDB, 0xCD, 0x10, 0x5B, 0xC3,
];

pub const SINGLE_PBR_STAGE2: &[u8] = &[
    0xFC, 0xB0, 0x32, 0xE8, 0x8A, 0x01, 0xBD, 0x00, 0x7C, 0x66, 0xA1, 0x1C,
    0x7C, 0x66, 0x0F, 0xB7, 0x4E, 0x0E, 0x66, 0x01, 0xC8, 0x66, 0xA3, 0x50,
    0x80, 0x66, 0x0F, 0xB6, 0x4E, 0x10, 0x66, 0x8B, 0x56, 0x24, 0x66, 0x0F,
    0xAF, 0xD1, 0x66, 0x01, 0xC2, 0x66, 0x89, 0x16, 0x54, 0x80, 0x66, 0x8B,
    0x46, 0x2C, 0x66, 0x25, 0xFF, 0xFF, 0xFF, 0x0F, 0x66, 0xA3, 0x58, 0x80,
    0x66, 0xA1, 0x58, 0x80, 0xE8, 0x56, 0x01, 0x66, 0x0F, 0xB6, 0x4E, 0x0D,
    0x66, 0x51, 0x66, 0x50, 0xBB, 0x00, 0x10, 0x8E, 0xC3, 0x31, 0xDB, 0xE8,
    0x89, 0x01, 0x66, 0x58, 0x66, 0x40, 0x31, 0xFF, 0x26, 0x80, 0x3D, 0x00,
    0x0F, 0x84, 0x1C, 0x01, 0x26, 0x80, 0x3D, 0xE5, 0x74, 0x1E, 0x26, 0x8A,
    0x45, 0x0B, 0x88, 0xC4, 0x80, 0xE4, 0x0F, 0x80, 0xFC, 0x0F, 0x74, 0x10,
    0xA8, 0x18, 0x75, 0x0C, 0x57, 0xBE, 0x1E, 0x80, 0xB9, 0x0B, 0x00, 0xF3,
    0xA6, 0x5F, 0x74, 0x24, 0x83, 0xC7, 0x20, 0x81, 0xFF, 0x00, 0x02, 0x72,
    0xCB, 0x66, 0x59, 0xE2, 0xB3, 0x66, 0xA1, 0x58, 0x80, 0xE8, 0x10, 0x01,
    0x66, 0x3D, 0xF8, 0xFF, 0xFF, 0x0F, 0x0F, 0x83, 0xDA, 0x00, 0x66, 0xA3,
    0x58, 0x80, 0xEB, 0x90, 0x66, 0x58, 0x66, 0x59, 0x26, 0x66, 0x8B, 0x45,
    0x1C, 0x66, 0x85, 0xC0, 0x0F, 0x84, 0xC4, 0x00, 0x66, 0x05, 0xFF, 0x01,
    0x00, 0x00, 0x73, 0x03, 0xE9, 0xB4, 0x00, 0x66, 0xC1, 0xE8, 0x09, 0x66,
    0xA3, 0x5C, 0x80, 0x26, 0x66, 0x0F, 0xB7, 0x45, 0x14, 0x66, 0xC1, 0xE0,
    0x10, 0x26, 0x66, 0x0F, 0xB7, 0x4D, 0x1A, 0x66, 0x09, 0xC8, 0x66, 0x25,
    0xFF, 0xFF, 0xFF, 0x0F, 0x66, 0x83, 0xF8, 0x02, 0x0F, 0x82, 0x90, 0x00,
    0x66, 0xA3, 0x58, 0x80, 0xCD, 0x12, 0x66, 0x0F, 0xB7, 0xC0, 0x66, 0xC1,
    0xE0, 0x06, 0x66, 0x3D, 0x00, 0x20, 0x00, 0x00, 0x76, 0x75, 0x66, 0x2D,
    0x00, 0x20, 0x00, 0x00, 0x66, 0xC1, 0xE8, 0x05, 0x66, 0x39, 0x06, 0x5C,
    0x80, 0x77, 0x64, 0xC7, 0x06, 0x60, 0x80, 0x00, 0x20, 0x66, 0xA1, 0x58,
    0x80, 0xE8, 0x75, 0x00, 0x66, 0x0F, 0xB6, 0x4E, 0x0D, 0x66, 0x83, 0x3E,
    0x5C, 0x80, 0x00, 0x74, 0x3C, 0x66, 0x51, 0x66, 0x50, 0x8E, 0x06, 0x60,
    0x80, 0x31, 0xDB, 0xE8, 0xA1, 0x00, 0x66, 0x58, 0x66, 0x40, 0x83, 0x06,
    0x60, 0x80, 0x20, 0x66, 0xFF, 0x0E, 0x5C, 0x80, 0x66, 0x59, 0xE2, 0xD9,
    0x66, 0x83, 0x3E, 0x5C, 0x80, 0x00, 0x74, 0x15, 0x66, 0xA1, 0x58, 0x80,
    0xE8, 0x4D, 0x00, 0x66, 0x3D, 0xF8, 0xFF, 0xFF, 0x0F, 0x73, 0x06, 0x66,
    0xA3, 0x58, 0x80, 0xEB, 0xB0, 0xB0, 0x33, 0xE8, 0x1E, 0x00, 0x8A, 0x16,
    0x02, 0xF9, 0xEA, 0x00, 0x00, 0x00, 0x20, 0xBE, 0x3B, 0x80, 0xEB, 0x03,
    0xBE, 0x29, 0x80, 0xAC, 0x84, 0xC0, 0x74, 0x05, 0xE8, 0x05, 0x00, 0xEB,
    0xF6, 0xF4, 0xEB, 0xFD, 0x53, 0xB4, 0x0E, 0x31, 0xDB, 0xCD, 0x10, 0x5B,
    0xC3, 0x66, 0x83, 0xE8, 0x02, 0x66, 0x0F, 0xB6, 0x4E, 0x0D, 0x66, 0x0F,
    0xAF, 0xC1, 0x66, 0x03, 0x06, 0x54, 0x80, 0xC3, 0x66, 0xC1, 0xE0, 0x02,
    0x66, 0x89, 0xC1, 0x66, 0xC1, 0xE8, 0x09, 0x66, 0x03, 0x06, 0x50, 0x80,
    0x66, 0x51, 0x31, 0xDB, 0x8E, 0xC3, 0xBB, 0x00, 0x06, 0xE8, 0x17, 0x00,
    0x66, 0x59, 0x66, 0x81, 0xE1, 0xFF, 0x01, 0x00, 0x00, 0x89, 0xCB, 0x66,
    0x8B, 0x87, 0x00, 0x06, 0x66, 0x25, 0xFF, 0xFF, 0xFF, 0x0F, 0xC3, 0x56,
    0x52, 0xBE, 0x00, 0x05, 0xC6, 0x04, 0x10, 0xC6, 0x44, 0x01, 0x00, 0xC7,
    0x44, 0x02, 0x01, 0x00, 0x89, 0x5C, 0x04, 0x8C, 0xC2, 0x89, 0x54, 0x06,
    0x66, 0x89, 0x44, 0x08, 0x66, 0xC7, 0x44, 0x0C, 0x00, 0x00, 0x00, 0x00,
    0x8A, 0x16, 0x02, 0xF9, 0xB4, 0x42, 0xCD, 0x13, 0x72, 0x03, 0x5A, 0x5E,
    0xC3, 0xB0, 0x45, 0xE8, 0x7A, 0xFF, 0xB0, 0x32, 0xE8, 0x75, 0xFF, 0xE9,
    0x6F, 0xFF, 0x42, 0x4F, 0x4F, 0x54, 0x4D, 0x47, 0x52, 0x20, 0x20, 0x20,
    0x20, 0x42, 0x4F, 0x4F, 0x54, 0x4D, 0x47, 0x52, 0x20, 0x6D, 0x69, 0x73,
    0x73, 0x69, 0x6E, 0x67, 0x0D, 0x0A, 0x00, 0x42, 0x4F, 0x4F, 0x54, 0x4D,
    0x47, 0x52, 0x20, 0x74, 0x6F, 0x6F, 0x20, 0x62, 0x69, 0x67, 0x0D, 0x0A,
    0x00, 0x90, 0x89, 0xF6, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// Build the Single PBR from the formatted sector: preserve the
/// FAT32 BPB (bytes 3..90), set hidden sectors to the real
/// partition LBA, install stage 1 at offset 90.
pub fn single_pbr_sector(existing: &[u8], partition_offset_bytes: u64) -> Vec<u8> {
    let mut out = vec![0u8; 512];
    if existing.len() >= 512 {
        out.copy_from_slice(&existing[..512]);
    }
    out[0] = 0xEB;
    out[1] = 0x58;
    out[2] = 0x90;
    out[28..32].copy_from_slice(&((partition_offset_bytes / 512) as u32).to_le_bytes());
    out[64] = 0x80;
    out[90..90 + SINGLE_PBR_STAGE1.len()].copy_from_slice(SINGLE_PBR_STAGE1);
    out[510] = 0x55;
    out[511] = 0xAA;
    out
}

/// Stage 2 padded to the 4 reserved sectors stage 1 loads.
pub fn single_pbr_stage2_sectors() -> Vec<u8> {
    let mut out = vec![0u8; 4 * 512];
    out[..SINGLE_PBR_STAGE2.len()].copy_from_slice(SINGLE_PBR_STAGE2);
    out
}

/// True when a partition boot sector is the NT60 (bootmgr)
/// loader bootsect.exe /nt60 writes: 0x55AA signature and the
/// BOOTMGR file name embedded in the loader code. A plain
/// Format-Volume PBR has neither the name nor a bootmgr loader,
/// and Legacy boot from it hangs on a blinking cursor, so
/// Single verification must check this, not just file presence.
pub fn pbr_is_bootmgr_loader(sector: &[u8]) -> bool {
    sector.len() >= 512
        && sector[510] == 0x55
        && sector[511] == 0xAA
        && sector[90..90 + SINGLE_PBR_STAGE1.len()] == *SINGLE_PBR_STAGE1
}

/// True when sector 0 carries our Single MBR code, the 0x55AA
/// signature, and exactly one active partition entry whose LBA
/// start matches the Single partition.
pub fn single_sector0_ok(sector: &[u8], partition_offset_bytes: u64) -> bool {
    if sector.len() < 512
        || sector[..SINGLE_MBR_CODE.len()] != *SINGLE_MBR_CODE
        || sector[510] != 0x55
        || sector[511] != 0xAA
    {
        return false;
    }
    let want_lba = (partition_offset_bytes / 512) as u32;
    let mut active = 0;
    let mut active_matches = false;
    for i in 0..4 {
        let e = 446 + i * 16;
        if sector[e] == 0x80 {
            active += 1;
            let lba = u32::from_le_bytes(sector[e + 8..e + 12].try_into().unwrap());
            if lba == want_lba {
                active_matches = true;
            }
        }
    }
    active == 1 && active_matches
}

/// Single Write progress phases, weighted so the percentage is
/// real: extraction (bytes copied / total bytes to copy) is the
/// long part and dominates; DISM preparation counts only when
/// it actually runs. 100 is reported by the caller only after
/// verification passes, never by a phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SinglePhase {
    Prep,
    Dism,
    PartitionFormat,
    Extract,
    Finish,
}

pub fn single_progress_pct(
    needs_dism: bool,
    phase: SinglePhase,
    done: u64,
    total: u64,
) -> u32 {
    // (start, end) of each phase; Extract ends at 95, Finish
    // (boot code + verify) covers 95..99.
    let (start, end): (u64, u64) = match (needs_dism, phase) {
        (_, SinglePhase::Prep) => (0, 5),
        (true, SinglePhase::Dism) => (5, 20),
        (false, SinglePhase::Dism) => (5, 5),
        (true, SinglePhase::PartitionFormat) => (20, 25),
        (false, SinglePhase::PartitionFormat) => (5, 10),
        (true, SinglePhase::Extract) => (25, 95),
        (false, SinglePhase::Extract) => (10, 95),
        (_, SinglePhase::Finish) => (95, 99),
    };
    if total == 0 {
        return end as u32;
    }
    let frac = done.min(total) * (end - start) / total;
    (start + frac).min(99) as u32
}

/// Stage codes carried with Single progress (fix6 UI label).
pub fn single_phase_code(phase: SinglePhase) -> u32 {
    match phase {
        SinglePhase::Prep => 0,
        SinglePhase::Dism => 1,
        SinglePhase::PartitionFormat => 2,
        SinglePhase::Extract => 3,
        SinglePhase::Finish => 4,
    }
}

/// Parse MountIso helper output "<root>|0" / "<root>|1": the
/// extraction root and whether the ISO was already mounted
/// before Bootra touched it. Bootra mounts letterless, so its
/// root is a volume GUID path (never shown in Explorer); a
/// user's pre-mounted ISO keeps its drive-letter root. Bootra
/// dismounts only mounts it created (flag 0).
pub fn parse_iso_mount_output(out: &str) -> Option<(String, bool)> {
    let (root, flag) = out.trim().rsplit_once('|')?;
    let root = root.trim();
    let was_mounted = match flag.trim() {
        "0" => false,
        "1" => true,
        _ => return None,
    };
    let letter_root = root.len() == 3
        && root.as_bytes()[0].is_ascii_alphabetic()
        && &root[1..] == ":\\";
    let volume_root = root.starts_with("\\\\?\\Volume{")
        && root.ends_with("}\\")
        && root[11..root.len() - 2]
            .chars()
            .all(|c| c.is_ascii_hexdigit() || c == '-');
    if !letter_root && !volume_root {
        return None;
    }
    // A Bootra-created mount must be letterless; a letter root
    // with flag 0 means the invisible-mount contract broke.
    if !was_mounted && !volume_root {
        return None;
    }
    Some((root.to_string(), was_mounted))
}

/// Cooperative cancellation (Single Write, KiA 2026-12-26): the
/// GUI sets this flag; the engine checks it at safe points
/// (between steps, between files, every copied chunk) and
/// returns CANCELLED_ERROR. Brief uninterruptible windows
/// (partition/format) finish, then the next check stops.
pub type CancelFlag = std::sync::Arc<std::sync::atomic::AtomicBool>;

pub fn cancel_requested(flag: &CancelFlag) -> bool {
    flag.load(std::sync::atomic::Ordering::Relaxed)
}

/// Exact error the engine returns on user cancellation; the GUI
/// matches on it to show the plain cancelled dialog instead of
/// an operation-failed error.
pub const CANCELLED_ERROR: &str = "Cancelled by user.";

pub fn is_cancelled_error(error: &str) -> bool {
    error == CANCELLED_ERROR
}

pub fn single_stage_label(code: u32) -> &'static str {
    match code {
        0 => "Preparing",
        1 => "Preparing install image",
        2 => "Formatting",
        3 => "Copying files",
        4 => "Verifying",
        5 => "Done",
        _ => "Working",
    }
}

/// Parse DISM /Get-ImageInfo output: the bootable image index
/// (Windows 7 boot.wim boots index 2, modern media index 1).
/// Falls back to 1 when nothing is marked bootable.
pub fn dism_bootable_index(output: &str) -> u32 {
    let mut current: Option<u32> = None;
    for line in output.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Index") {
            if let Some((_, value)) = rest.split_once(':') {
                current = value.trim().parse().ok();
            }
        } else if line.starts_with("Bootable") && line.contains("Yes") {
            if let Some(index) = current {
                return index;
            }
        }
    }
    1
}

/// FAT32 format sectors for a partition over 32 GB, where
/// Windows Format-Volume refuses FAT32. Pure generation: returns
/// (byte offset within partition, bytes) writes for the boot
/// sector, FSInfo, backup boot sector, both FATs' first sectors
/// and the root directory cluster (volume label entry). The rest
/// of the FATs/root must be zero - guaranteed because the
/// partition was just created over a cleared disk... it is NOT
/// guaranteed zero, so the caller also zeroes the full FAT and
/// root-cluster regions (sizes returned by fat32_layout).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fat32Layout {
    pub total_sectors: u64,
    pub sectors_per_cluster: u64,
    pub reserved_sectors: u64,
    pub fat_sectors: u64,
    pub root_cluster: u64,
}

pub fn fat32_layout(partition_size_bytes: u64) -> Option<Fat32Layout> {
    let total_sectors = partition_size_bytes / 512;
    // FAT32 on 512-byte sectors cannot exceed 2 TiB (32-bit TotSec32).
    if total_sectors < 65_536 || total_sectors > u32::MAX as u64 {
        return None;
    }
    // Microsoft FAT32 cluster sizes: 8K up to 8G, 16K to 16G,
    // 32K to 32G, 64K above (sectors of 512 bytes).
    let spc: u64 = if partition_size_bytes <= 8 * 1024 * 1024 * 1024 {
        16
    } else if partition_size_bytes <= 16 * 1024 * 1024 * 1024 {
        32
    } else if partition_size_bytes <= 32 * 1024 * 1024 * 1024 {
        64
    } else {
        128
    };
    let reserved: u64 = 32;
    // Iterate FAT size to a fixed point.
    let mut fat_sectors: u64 = 1;
    for _ in 0..16 {
        let data_sectors = total_sectors.checked_sub(reserved + 2 * fat_sectors)?;
        let clusters = data_sectors / spc;
        if clusters < 65_525 {
            return None;
        }
        let needed = ((clusters + 2) * 4).div_ceil(512);
        if needed == fat_sectors {
            break;
        }
        fat_sectors = needed;
    }
    Some(Fat32Layout {
        total_sectors,
        sectors_per_cluster: spc,
        reserved_sectors: reserved,
        fat_sectors,
        root_cluster: 2,
    })
}

pub fn fat32_format_writes(
    layout: &Fat32Layout,
    label: &str,
    volume_id: u32,
) -> Vec<(u64, Vec<u8>)> {
    let mut bs = vec![0u8; 512];
    bs[0] = 0xEB;
    bs[1] = 0x58;
    bs[2] = 0x90;
    bs[3..11].copy_from_slice(b"BOOTRA  ");
    bs[11..13].copy_from_slice(&512u16.to_le_bytes()); // bytes/sector
    bs[13] = layout.sectors_per_cluster as u8;
    bs[14..16].copy_from_slice(&(layout.reserved_sectors as u16).to_le_bytes());
    bs[16] = 2; // FATs
    // root entries 0, total16 0, media F8, fat16 size 0
    bs[21] = 0xF8;
    bs[24..26].copy_from_slice(&63u16.to_le_bytes()); // sectors/track
    bs[26..28].copy_from_slice(&255u16.to_le_bytes()); // heads
    bs[28..32].copy_from_slice(&2048u32.to_le_bytes()); // hidden (1 MiB offset)
    bs[32..36].copy_from_slice(
        &(layout.total_sectors.min(0xFFFF_FFFF) as u32).to_le_bytes(),
    );
    bs[36..40].copy_from_slice(&(layout.fat_sectors as u32).to_le_bytes());
    // ext flags 0, fs version 0
    bs[44..48].copy_from_slice(&2u32.to_le_bytes()); // root cluster
    bs[48..50].copy_from_slice(&1u16.to_le_bytes()); // FSInfo sector
    bs[50..52].copy_from_slice(&6u16.to_le_bytes()); // backup boot sector
    bs[64] = 0x80; // drive number
    bs[66] = 0x29; // extended boot signature
    bs[67..71].copy_from_slice(&volume_id.to_le_bytes());
    let mut label11 = [b' '; 11];
    for (i, b) in label.bytes().take(11).enumerate() {
        label11[i] = b.to_ascii_uppercase();
    }
    bs[71..82].copy_from_slice(&label11);
    bs[82..90].copy_from_slice(b"FAT32   ");
    bs[510] = 0x55;
    bs[511] = 0xAA;

    let mut fsinfo = vec![0u8; 512];
    fsinfo[0..4].copy_from_slice(&0x4161_5252u32.to_le_bytes());
    fsinfo[484..488].copy_from_slice(&0x6141_7272u32.to_le_bytes());
    // free clusters / next free: unknown (FFFFFFFF), Windows recounts
    fsinfo[488..492].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    fsinfo[492..496].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    fsinfo[508..512].copy_from_slice(&0xAA55_0000u32.to_le_bytes());

    // First FAT sector: media byte + EOC markers, root cluster EOC.
    let mut fat = vec![0u8; 512];
    fat[0..4].copy_from_slice(&0x0FFF_FFF8u32.to_le_bytes());
    fat[4..8].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes());
    fat[8..12].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes());

    // Root directory first sector: volume label entry only.
    let mut root = vec![0u8; 512];
    root[0..11].copy_from_slice(&label11);
    root[11] = 0x08; // volume label attribute

    let fat1 = layout.reserved_sectors * 512;
    let fat2 = fat1 + layout.fat_sectors * 512;
    let data_start = fat2 + layout.fat_sectors * 512;
    vec![
        (0, bs.clone()),
        (512, fsinfo.clone()),
        (6 * 512, bs),
        (7 * 512, fsinfo),
        (fat1, fat.clone()),
        (fat2, fat),
        (data_start, root),
    ]
}

pub fn is_iso_filename(path: &str) -> bool {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    name.len() > 4 && name.to_ascii_lowercase().ends_with(".iso")
}

/// ISO must fit the data partition: disk minus boot partition and
/// filesystem overhead margin.
pub fn iso_fits(iso_size_bytes: i64, disk_size_bytes: i64) -> bool {
    let reserve = (BOOT_PARTITION_MB + 64) * 1024 * 1024;
    iso_size_bytes > 0 && disk_size_bytes > reserve && iso_size_bytes <= disk_size_bytes - reserve
}

/// ISO9660 primary volume descriptor magic ("CD001" at offset
/// 32769). Checked before any erase so a renamed non-ISO file can
/// never wipe a drive and then fail.
pub fn iso9660_magic_ok(header: &[u8]) -> bool {
    header.len() >= 32774 && &header[32769..32774] == b"CD001"
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettingsCheck {
    pub ok: bool,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// Validates settings + drive size before anything destructive happens.
pub fn settings_valid(settings: &Settings, disk_size_bytes: i64) -> SettingsCheck {
    let mut errors = Vec::new();
    let warnings = Vec::new();
    if !(0..=120).contains(&settings.timeout_sec) {
        errors.push("boot menu timeout must be between 0 and 120 seconds".into());
    }
    if settings.partition_style == PartitionStyle::Mbr && disk_size_bytes > 2 * 1024 * GIB {
        errors.push(
            "MBR cannot address drives over 2 TB; choose GPT for this drive".into(),
        );
    }
    if disk_size_bytes < 2 * GIB {
        errors.push(
            "USB drive is too small; use at least a 2 GB drive (4 GB or larger recommended so Windows ISO files fit)".into(),
        );
    }
    SettingsCheck {
        ok: errors.is_empty(),
        errors,
        warnings,
    }
}

// ============================================================================
// Disk safety and identity
// ============================================================================

#[derive(Debug, Clone, PartialEq)]
pub struct DiskInfo {
    pub number: Option<i64>,
    pub unique_id: String,
    pub serial_number: String,
    pub size: i64,
    pub bus_type: String,
    pub friendly_name: String,
    pub is_boot: bool,
    pub is_system: bool,
    /// Partition style Windows reports ("MBR"/"GPT"/"RAW"); empty if the
    /// helper did not provide it. Update reads the real style from here
    /// instead of trusting the GUI selection.
    pub partition_style: String,
}

impl DiskInfo {
    pub fn from_json(v: &json::Value) -> DiskInfo {
        DiskInfo {
            number: v.get("Number").and_then(|n| n.as_i64()),
            unique_id: v.str_field("UniqueId"),
            serial_number: v.str_field("SerialNumber"),
            size: v.i64_field("Size"),
            // PowerShell may serialize these enums as numbers
            // (MSFT_Disk BusType 7 = USB; PartitionStyle 1 = MBR,
            // 2 = GPT, 0 = RAW). Normalize so a numeric report can
            // never make a real USB flash invisible in the list.
            bus_type: match v.str_field("BusType").trim() {
                "7" => "USB".to_string(),
                other => other.to_string(),
            },
            friendly_name: v.str_field("FriendlyName"),
            is_boot: v.bool_field("IsBoot"),
            is_system: v.bool_field("IsSystem"),
            partition_style: match v.str_field("PartitionStyle").trim() {
                "0" => "RAW".to_string(),
                "1" => "MBR".to_string(),
                "2" => "GPT".to_string(),
                other => other.to_string(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub ok: bool,
    pub reasons: Vec<String>,
}

impl Check {
    fn from_reasons(reasons: Vec<String>) -> Self {
        Check {
            ok: reasons.is_empty(),
            reasons,
        }
    }
}

/// Only a non-boot, non-system USB disk is allowed. Everything else is rejected.
pub fn disk_safety(disk: &DiskInfo) -> Check {
    let mut reasons = Vec::new();
    if disk.bus_type != "USB" {
        reasons.push(format!("not a USB disk (BusType={})", disk.bus_type));
    }
    if disk.is_boot {
        reasons.push("is the system boot disk".into());
    }
    if disk.is_system {
        reasons.push("is the system disk".into());
    }
    if disk.number.is_none() {
        reasons.push("disk number is unknown".into());
    }
    if disk.size <= 0 {
        reasons.push("disk size is invalid".into());
    }
    Check::from_reasons(reasons)
}

/// A disk is listable when it is a safe USB disk. Identity
/// (UniqueId/serial) is NOT required to list: some flashes report
/// neither, and hiding them makes the drive "not detected" with no
/// explanation. Identity is still re-verified before any
/// destructive step, which refuses when it cannot be confirmed.
pub fn disk_listable(disk: &DiskInfo) -> Check {
    disk_safety(disk)
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiskSnapshot {
    pub number: i64,
    pub unique_id: String,
    pub serial_number: String,
    pub size: i64,
    pub bus_type: String,
    pub friendly_name: String,
}

pub fn disk_snapshot(disk: &DiskInfo) -> DiskSnapshot {
    DiskSnapshot {
        number: disk.number.unwrap_or(-1),
        // Trimmed once here (empty when only whitespace) so every
        // identity comparison downstream sees the same canonical id;
        // comparison itself stays case-sensitive.
        unique_id: disk.unique_id.trim().to_string(),
        serial_number: disk.serial_number.trim().to_string(),
        size: disk.size,
        bus_type: disk.bus_type.clone(),
        friendly_name: disk.friendly_name.clone(),
    }
}

/// Serials are reported with different spacing/case by the native
/// storage descriptor and by PowerShell; compare the canonical
/// form so the same physical flash always matches itself.
pub fn normalize_serial(serial: &str) -> String {
    serial
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(|c| c.to_uppercase())
        .collect()
}

/// Exact identity match between the current disk and the selection snapshot.
/// Number, size and bus type must be identical, and at least one of
/// UniqueId/SerialNumber must be non-empty and equal; any mismatch = stop.
pub fn disk_identity_match(snapshot: &DiskSnapshot, current: &DiskInfo) -> Check {
    let mut reasons = Vec::new();
    if Some(snapshot.number) != current.number {
        reasons.push("disk number changed".into());
    }
    if snapshot.size != current.size {
        reasons.push("disk size changed".into());
    }
    if snapshot.bus_type != current.bus_type {
        reasons.push("disk bus type changed".into());
    }
    let snap_uid = snapshot.unique_id.trim();
    let cur_uid = current.unique_id.trim();
    let snap_ser = normalize_serial(&snapshot.serial_number);
    let cur_ser = normalize_serial(&current.serial_number);
    let uid_ok = !snap_uid.is_empty() && snap_uid == cur_uid;
    let ser_ok = !snap_ser.is_empty() && snap_ser == cur_ser;
    if !snap_uid.is_empty() && !uid_ok {
        reasons.push("disk UniqueId changed".into());
    }
    if !snap_ser.is_empty() && !ser_ok {
        reasons.push("disk serial number changed".into());
    }
    if !uid_ok && !ser_ok {
        reasons.push("unique disk identity cannot be confirmed".into());
    }
    Check::from_reasons(reasons)
}

// ============================================================================
// Prepared-drive layout detection (boot partition may have no letter)
// ============================================================================

#[derive(Debug, Clone, PartialEq)]
pub struct PartitionInfo {
    pub partition_number: i64,
    /// Empty when the partition has no drive letter (hidden boot partition).
    pub drive_letter: String,
    pub label: String,
    pub file_system: String,
    pub size: i64,
    /// Byte offset of the partition on the disk (0 if unknown).
    pub offset: i64,
    /// Volume GUID access path (\\?\Volume{guid}\) when Windows
    /// reports one; lets the probe read the marker code even when
    /// the data partition has no drive letter, without assigning
    /// one. Empty when unknown/invalid.
    pub access_path: String,
}

/// Accepts only a plain volume GUID path, nothing else: the probe
/// joins the marker name onto it, so it must never be able to
/// point at an arbitrary directory.
pub fn valid_volume_access_path(raw: &str) -> Option<String> {
    let inner = raw
        .strip_prefix(r"\\?\Volume{")?
        .strip_suffix(r"}\")?;
    if inner.len() == 36
        && inner
            .chars()
            .all(|c| c.is_ascii_hexdigit() || c == '-')
    {
        Some(raw.to_string())
    } else {
        None
    }
}

impl PartitionInfo {
    pub fn from_json(v: &json::Value) -> PartitionInfo {
        let letter = v.str_field("DriveLetter");
        PartitionInfo {
            partition_number: v.i64_field("PartitionNumber"),
            drive_letter: {
                let t = letter.trim();
                if t.len() == 1 && t.chars().all(|c| c.is_ascii_alphabetic()) {
                    t.to_ascii_uppercase()
                } else {
                    String::new()
                }
            },
            label: v.str_field("Label"),
            file_system: v.str_field("FileSystem"),
            size: v.i64_field("Size"),
            offset: v.i64_field("Offset"),
            access_path: valid_volume_access_path(&v.str_field("AccessPath"))
                .unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PreparedLayout {
    pub boot_partition: i64,
    /// None when the boot partition is hidden (no drive letter).
    pub boot_letter: Option<String>,
    pub data_partition: i64,
    /// None when the data partition has no drive letter (letter lost,
    /// e.g. removed in Disk Management); Update restores it.
    pub data_letter: Option<String>,
    /// Volume GUID path of the data partition, when known.
    pub data_access_path: Option<String>,
    /// Current volume labels; an update migrates old labels
    /// (BOOTRA/BOOTDATA) to BOOTRABOOT/BOOTRA.
    pub boot_label: String,
    pub data_label: String,
    /// Byte offset of the boot partition.
    pub boot_offset_bytes: u64,
    /// Byte offset of the FIRST partition on disk (data since v0.6.1,
    /// boot in the old layout); the legacy core image must fit
    /// entirely before it.
    pub first_offset_bytes: u64,
    /// True for the v0.6.1+ layout (data first, boot second). False
    /// for the old layout, which Windows 7 cannot use (it mounts
    /// only the first removable partition): Update still maintains
    /// old-layout drives, but only Prepare (erase) migrates them.
    pub data_first: bool,
}

/// Recognizes a prepared Bootra layout from the partition list alone, so
/// status/update work when the boot partition has no drive letter: boot is
/// the first partition, small FAT32 with a Bootra boot label; data is a
/// later NTFS partition with a Bootra data label. Either partition may
/// be letterless: a lost data letter must not make a prepared drive
/// unrecognizable (Update reassigns it to verify the marker).
/// Old (both letters, BOOTRA/BOOTDATA) and new (hidden boot, visible
/// BOOTRA data) layouts are both accepted.
pub fn classify_prepared(partitions: &[PartitionInfo]) -> Option<PreparedLayout> {
    // Ambiguous layouts (two matching boot or data partitions) are
    // refused rather than guessed. Both partition orders are
    // recognized: v0.6.1+ data-first/boot-second and the old
    // boot-first/data-second layout (still updatable, but Windows 7
    // cannot see its data partition; only Prepare migrates it).
    if partitions.len() != 2 {
        return None;
    }
    let is_boot = |p: &PartitionInfo| {
        p.file_system.eq_ignore_ascii_case("FAT32")
            && p.size >= 32 * 1024 * 1024
            && p.size <= 512 * 1024 * 1024
            && (p.label.eq_ignore_ascii_case(BOOT_VOLUME_LABEL)
                || p.label.eq_ignore_ascii_case(LEGACY_BOOT_VOLUME_LABEL))
    };
    let is_data = |p: &PartitionInfo| {
        p.file_system.eq_ignore_ascii_case("NTFS")
            && p.size >= 256 * 1024 * 1024
            && (p.label.eq_ignore_ascii_case(DATA_VOLUME_LABEL)
                || p.label.eq_ignore_ascii_case(LEGACY_DATA_VOLUME_LABEL))
    };
    if partitions.iter().filter(|p| is_boot(p)).count() != 1
        || partitions.iter().filter(|p| is_data(p)).count() != 1
    {
        return None;
    }
    let boot = partitions.iter().find(|p| is_boot(p))?;
    let data = partitions.iter().find(|p| is_data(p))?;
    if boot.partition_number == data.partition_number
        || boot.offset <= 0
        || data.offset <= 0
        || (boot.offset < data.offset && boot.offset + boot.size > data.offset)
        || (data.offset < boot.offset && data.offset + data.size > boot.offset)
    {
        return None;
    }
    let first_offset = [boot.offset, data.offset]
        .into_iter()
        .filter(|o| *o > 0)
        .min()
        .unwrap_or(0);
    Some(PreparedLayout {
        boot_partition: boot.partition_number,
        boot_letter: if boot.drive_letter.is_empty() {
            None
        } else {
            Some(boot.drive_letter.clone())
        },
        data_partition: data.partition_number,
        data_letter: if data.drive_letter.is_empty() {
            None
        } else {
            Some(data.drive_letter.clone())
        },
        data_access_path: if data.access_path.is_empty() {
            None
        } else {
            Some(data.access_path.clone())
        },
        boot_label: boot.label.clone(),
        data_label: data.label.clone(),
        boot_offset_bytes: if boot.offset > 0 {
            boot.offset as u64
        } else {
            0
        },
        first_offset_bytes: first_offset as u64,
        data_first: data.offset < boot.offset,
    })
}

/// What the data-partition marker file says about the fixed code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerCode {
    /// Marker contains the exact fixed code: a current Bootra drive.
    Fixed,
    /// Marker file is absent.
    Missing,
    /// Marker present but the code is wrong, altered, or the
    /// content is not a Bootra marker at all. Fail closed.
    Wrong,
}

/// Classifies marker file content. The fixed code must appear as
/// its own exact line (`Bootra code: <code>`). Anything else -
/// wrong code, altered marker, or a pre-code marker from an old
/// version - is Wrong: no legacy migration .
pub fn classify_marker_content(content: &str) -> MarkerCode {
    for line in content.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(value) = line.strip_prefix(BOOTRA_CODE_LINE_PREFIX) {
            if value == BOOTRA_FIXED_CODE {
                return MarkerCode::Fixed;
            }
        }
    }
    MarkerCode::Wrong
}

/// Read-only classification of the selected drive for the GUI:
/// is this a drive Bootra itself prepared earlier? Update is
/// enabled only when the strict layout matches AND the marker
/// contains the exact fixed code. No legacy migration: a drive
/// prepared before the code existed stays disabled until it is
/// Prepared again. Otherwise the
/// button is always disabled: a plain, Ventoy, Rufus or RAW flash
/// has nothing Bootra could update. The probe never writes and
/// never assigns/removes a drive letter. When the data
/// partition is letterless the marker is read through its volume
/// GUID path instead; if the code cannot be seen at all, the
/// button stays disabled. The engine also verifies the exact
/// code before writing any boot file, regardless of the probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootraProbe {
    /// Strict layout and the exact fixed code in the marker.
    Prepared,
    /// Strict layout, but the data partition has no drive letter
    /// and no readable volume path, so the code was not seen.
    /// Disabled: code not seen means no Update.
    PreparedDataLetterMissing,
    /// Strict layout, but the marker file is missing.
    MarkerMissing,
    /// Strict layout, but the marker code is wrong/not Bootra's.
    WrongCode,
    /// Not a Bootra drive (plain/Ventoy/Rufus/RAW/ambiguous).
    NotBootra,
    /// A Single-mode drive (extracted ISO, boots directly).
    /// Multi Update must never rewrite its boot config with the
    /// Multi menu, so Update stays disabled for it.
    SingleDrive,
    /// The drive could not be checked (unplugged mid-probe,
    /// identity mismatch, helper failure). Fail closed: disabled.
    Unavailable,
}

impl BootraProbe {
    pub fn allows_update(&self) -> bool {
        matches!(
            self,
            BootraProbe::Prepared
        )
    }
}

/// Pure probe classification from a partition list and the marker
/// code check. `marker` is None when the marker could not be
/// checked (letterless data partition, or the check itself
/// failed); with a lettered data partition an unchecked marker
/// fails closed as Unavailable rather than guessing.
pub fn classify_probe(
    partitions: &[PartitionInfo],
    marker: Option<MarkerCode>,
) -> BootraProbe {
    let Some(layout) = classify_prepared(partitions) else {
        return BootraProbe::NotBootra;
    };
    match marker {
        Some(MarkerCode::Fixed) => BootraProbe::Prepared,
        Some(MarkerCode::Missing) => BootraProbe::MarkerMissing,
        Some(MarkerCode::Wrong) => BootraProbe::WrongCode,
        None if layout.data_letter.is_none() => {
            BootraProbe::PreparedDataLetterMissing
        }
        None => BootraProbe::Unavailable,
    }
}

/// Status line shown under the drive selector for a probe result.
pub fn status_text_for_probe(probe: BootraProbe) -> &'static str {
    match probe {
        BootraProbe::Prepared => {
            "Bootra on device: prepared - copy Windows ISO files onto it"
        }
        BootraProbe::PreparedDataLetterMissing => {
            "Bootra on device: data drive letter is missing - assign one in Disk Management, then Refresh"
        }
        BootraProbe::NotBootra | BootraProbe::MarkerMissing | BootraProbe::WrongCode => {
            "Bootra on device: not prepared yet"
        }
        BootraProbe::SingleDrive => {
            "Bootra on device: Single drive - boots its Windows directly (rewrite it in the Single tab to change it)"
        }
        BootraProbe::Unavailable => "Bootra on device: could not check (click Refresh)",
    }
}

/// Prepare needs only a fresh list and a selected disk: it is the
/// way any flash drive becomes a Bootra drive (by erasing it).
pub fn prepare_button_enabled(
    busy: bool,
    refreshing: bool,
    list_stale: bool,
    has_selection: bool,
) -> bool {
    !busy && !refreshing && !list_stale && has_selection
}

/// Update additionally needs a completed probe proving the
/// selected drive is a Bootra drive. `probe` is None while a
/// probe is still running (or none has run for this selection),
/// which keeps the button disabled - a stale or pending result
/// must never enable it.
pub fn update_button_enabled(
    busy: bool,
    refreshing: bool,
    list_stale: bool,
    has_selection: bool,
    probe: Option<BootraProbe>,
) -> bool {
    prepare_button_enabled(busy, refreshing, list_stale, has_selection)
        && probe.map(|p| p.allows_update()).unwrap_or(false)
}

/// A probe result applies only to the exact selection it was
/// started for: same generation (no newer probe/refresh/selection
/// change since) and same disk identity as the current selection.
/// Anything else is stale and must be dropped, so switching drives
/// or unplugging mid-probe can never enable Update for the wrong
/// disk.
pub fn probe_result_applies(
    result_generation: u64,
    current_generation: u64,
    result_disk: &DiskSnapshot,
    selected_disk: Option<&DiskSnapshot>,
) -> bool {
    result_generation == current_generation && selected_disk == Some(result_disk)
}

// ============================================================================
// Generated boot files (written to the boot partition at prepare time)
// ============================================================================

/// GRUB config: scans the whole data partition for ISO files -
/// root first, then every folder, nested up to five folders deep,
/// any folder name, any .iso extension case - builds a menu, and
/// boots the chosen ISO's boot.wim via wimboot. Two ISO kinds:
/// - Windows install media (setup.exe and/or an install image
///   sources/install.wim|esd|swm next to sources/boot.wim): our
///   winpeshl.ini + BootraMount helper are injected, the chosen ISO
///   path is saved to the GRUB environment block, and the helper
///   mounts exactly that ISO and starts Windows Setup.
/// - Other WinPE/recovery media (MiniTool, AOMEI, Macrium, EaseUS,
///   R-Studio, Strelec-style tools: boot.wim present but no Windows
///   Setup): boot.wim is booted WITHOUT any injection, so the
///   tool's own winpeshl/startnet shell launches unmodified. The
///   ISO itself is not mounted in that mode, so a tool that expects
///   extra files elsewhere in its ISO (outside boot.wim) will not
///   see them; self-contained WinPE tools work.
/// ISOs with no boot.wim at all (data/driver-pack ISOs) are still
/// listed, marked "(not bootable)", and selecting one explains why
/// and returns to the menu instead of hanging or vanishing.
/// boot.wim locations checked: /sources/boot.wim (standard),
/// /x64/sources/boot.wim and /x86/sources/boot.wim (dual-arch
/// Windows media), /boot/boot.wim (some recovery media).
/// All GRUB modules used here are embedded in the GRUB images; the config
/// must not insmod anything.
///
/// Boot mechanism per platform:
/// - Legacy BIOS (grub_platform=pc): `linux16`/`initrd16` with `newc:`
///   file names. Stock GRUB 2.12 caps BOTH linux and linux16 initrds
///   below GRUB_LINUX_INITRD_MAX_ADDRESS (0x37FFFFFF, ~896 MiB) and
///   needs one huge contiguous block there for boot.wim; that failed
///   on a real Lenovo G580 (fragmented E820 map) in v0.4.4-v0.4.7.
///   The bundled core.img therefore embeds linux16 with that cap
///   raised to 0x7FFFFFFF (below 2 GiB), so the contiguous block can
///   be found in a much larger window. `drivemap -s hd0 hd1` swaps
///   the USB and internal disk so Windows Setup does not treat the
///   USB drive as the system disk. The initrd command is deliberately
///   the last command in the menu entry with no echo/sleep/return
///   after it: GRUB implicitly boots a loaded kernel only when no
///   error is pending, so a failed initrd load must leave its error
///   as the final state or GRUB boots wimboot with an empty initrd.
///   Loading display: the menu entry prints a clean stage screen
///   (Bootra title, ISO name, what is loading), then the bundled
///   GRUB progress module draws a filling bar with percentage and
///   speed while boot.wim is read. The module is patched (from
///   GRUB 2.12 progress.c): the stock hook also fires for the
///   underlying ISO file, measured against the whole ISO size
///   while only boot.wim is read, so it showed ~3% at 196 MiB and
///   topped out near 10%. The patched module never renders for
///   .iso files or small files, so the only display is boot.wim
///   measured against its own size, reaching 100%.
/// - UEFI: `linux`/`initrd` with `newc:` names. GRUB passes the initrd
///   to wimboot through the EFI LoadFile2 initrd-media protocol; that
///   needs wimboot built with LoadFile2 support and PE
///   MajorImageVersion >= 1 (our bundled wimboot is patched for this;
///   stock wimboot 2.9.0 ignores the GRUB initrd under UEFI).
///   32-bit UEFI uses the i386 wimboot build.
///
/// Every file path in the menu entry carries an explicit device
/// (($bootdev)/... or (loop)/...), never a bare path resolved
/// against $root, and $bootdev is never trusted from $root or
/// $prefix: it is always re-derived with
/// `search --file /bootra/grub.cfg --set=bootdev` at config load
/// and again inside the menu entry, then verified with
/// `test -f ($bootdev)/bootra/grub.cfg`. Under shim/EFI on real
/// firmware GRUB's $root/$prefix can name the whole disk (hd0, no
/// partition), which has no filesystem: on a real Lenovo G580
/// the stage screen printed, then a single
/// "error: unknown filesystem." (v0.5.5 with bare paths also
/// showed initrd's "you need to load the kernel first"; v0.5.8
/// with explicit paths showed only the unknown-filesystem line,
/// i.e. linux loaded and the initrd file open failed, or the
/// photo caught the entry mid-failure). QEMU+OVMF+shim passes
/// with root=hd0,msdos1 and also with root/prefix forced to the
/// whole disk, so the G580 state is not reproduced locally; the
/// entry therefore also verifies every file it is about to load
/// (wimboot, boot.wim, injected helpers) with test -f and names
/// the missing one in a clear error instead of leaving a bare
/// GRUB filesystem error.
pub fn grub_cfg_content(settings: &Settings) -> String {
    // GRUB timeout 0 boots the default entry immediately without
    // showing the menu; a user-entered 0 means "wait for my choice",
    // which is GRUB's -1 (wait indefinitely).
    let grub_timeout = if settings.timeout_sec == 0 {
        -1
    } else {
        settings.timeout_sec
    };
    // ISO scan patterns: root first, then folders nested up to five
    // levels deep, every extension case. Each pattern is a distinct
    // depth/case, so no ISO is listed twice. (Before v0.6.7 only the
    // root and a literal /ISO folder were scanned, so an ISO copied
    // inside any other folder never appeared in the menu.)
    let mut scan = String::new();
    for depth in 0..=5usize {
        for ext in ["iso", "ISO", "Iso", "iSo", "isO", "ISo", "iSO", "IsO"] {
            scan.push_str(&format!(" ($datadev){}/*.{}", "/*".repeat(depth), ext));
        }
    }
    format!(
        r#"# Bootra {version} - copy-ISO boot menu. Generated; do not edit.
set timeout={timeout}
set default=0
set enable_progress_indicator=1
# Text console only, never a graphics mode: some firmware (HP
# mini PCs among them) shows GRUB's graphical terminal as a
# black screen, so the menu must render as plain text on both
# Legacy BIOS and UEFI. gfxpayload=text also hands wimboot/WinPE
# a text mode instead of a graphics mode the firmware may not
# display. (v0.7.3, after an HP mini PC showed only a black
# screen in Legacy mode.)
terminal_output console
set gfxmode=text
set gfxpayload=text
# Boot-device disk first (v0.7.6, see grub_bootdev_probe), and
# within it the DATA partition's mirror first (v0.7.3): it is the
# first partition, at the start of the disk. The boot partition
# is last, and some BIOSes (HP mini PCs) cannot read that far in
# Legacy mode - GRUB search finds the boot partition first and
# hangs there, black screen with a blinking cursor.
{bootdev_probe}
set datadev=""
regexp --set=1:bootdisk '^(hd[0-9]+),' "$bootdev"
regexp --set=1:partstyle ',(msdos|gpt)[0-9]+$' "$bootdev"
if [ -n "$bootdisk" ]; then
  # v0.6.1+ layout: data partition first. Old layout: data second.
  # The marker file decides, never the partition number alone.
  # Only the boot partition's own table style is probed: probing
  # the other style can print "unknown filesystem" noise.
  set p1="$bootdisk,${{partstyle}}1"
  set p2="$bootdisk,${{partstyle}}2"
  if [ -e ($p1)/{marker} ]; then
    set datadev="$p1"
  elif [ -e ($p2)/{marker} ]; then
    set datadev="$p2"
  fi
fi
if [ -z "$datadev" ]; then
  search --no-floppy --file /{marker} --set=datadev
fi
set root=$bootdev
set prefix=($bootdev)/bootra
# Loopback device left over from a failed boot attempt (wimboot
# returning an error to GRUB): tracked so the next attempt deletes
# it first instead of printing "device name already exists".
set bootra_loopdev=""

echo "Bootra - choose an ISO"
echo ""

set found=0
set skipped=0
for isofile in{scan}; do
  if [ -e "$isofile" ]; then
    regexp --set=1:plain '^\([^)]*\)(/.*)$' "$isofile"
    # Never list deleted/system files: Windows keeps them in these
    # two top-level folders, and a deleted ISO there is not a
    # copied ISO the user wants to boot.
    set is_sys=0
    regexp --set=1:top '^/([^/]*)/' "$plain"
    if [ "$top" = '$RECYCLE.BIN' ]; then set is_sys=1; fi
    if [ "$top" = "System Volume Information" ]; then set is_sys=1; fi
    # Reject names GRUB cannot quote safely (quote, $, backslash)
    # instead of interpolating them into menuentry; record skipped
    # user ISOs so they are diagnosed rather than vanishing.
    set unsafe_name=0
    if [ "$is_sys" = "0" ]; then
      set safe=""
      regexp --set=1:safe '^([^"$\\]*)$' "$isofile"
      if [ "$safe" != "$isofile" ]; then
        set unsafe_name=1
        set skipped=1
        echo "  Skipped (unsupported chars in name): $plain"
      fi
    fi
    set skip="$is_sys"
    if [ "$unsafe_name" = "1" ]; then set skip=1; fi
    if [ "$skip" = "0" ]; then
      set found=1
      regexp --set=1:isoname '^.*/(.*)$' "$isofile"
      set where=""
      if [ "$plain" != "/$isoname" ]; then
        set where="  [$plain]"
      fi
      set anywim=0
      if loopback loop "$isofile"; then
        # ARM64/IA64-only media cannot boot on x86/x64 PCs: say so
        # plainly instead of failing inside wimboot.
        set armonly=0
        set has64=0
        set has32=0
        if [ -e (loop)/efi/boot/bootaa64.efi ]; then set armonly=1; fi
        if [ -e (loop)/EFI/BOOT/BOOTAA64.EFI ]; then set armonly=1; fi
        if [ -e (loop)/efi/boot/bootia64.efi ]; then set armonly=1; fi
        if [ -e (loop)/efi/boot/bootx64.efi ]; then set armonly=0; set has64=1; fi
        if [ -e (loop)/EFI/BOOT/BOOTX64.EFI ]; then set armonly=0; set has64=1; fi
        if [ -e (loop)/efi/boot/bootia32.efi ]; then set armonly=0; set has32=1; fi
        if [ -e (loop)/EFI/BOOT/BOOTIA32.EFI ]; then set armonly=0; set has32=1; fi
        if [ "$armonly" = "1" ]; then
          set anywim=1
          menuentry "$isoname (ARM64 - not supported on this PC)$where" {{
            echo ""
            echo "  This ISO is for ARM64 computers."
            echo "  It cannot boot on an x86/x64 PC."
            echo "  Copy an x64 or x86 ISO instead."
            echo ""
            echo "  Press ESC to return to the menu."
            sleep 30
          }}
        fi
        if [ "$armonly" = "0" ]; then
        for wim in /sources/boot.wim /x64/sources/boot.wim /x86/sources/boot.wim /boot/boot.wim; do
          set wim_real=""
          if [ -e (loop)$wim ]; then
            set wim_real="$wim"
          elif [ "$wim" = "/sources/boot.wim" ]; then
            if [ -e (loop)/SOURCES/BOOT.WIM ]; then set wim_real="/SOURCES/BOOT.WIM"; fi
          elif [ "$wim" = "/x64/sources/boot.wim" ]; then
            if [ -e (loop)/X64/SOURCES/BOOT.WIM ]; then set wim_real="/X64/SOURCES/BOOT.WIM"; fi
          elif [ "$wim" = "/x86/sources/boot.wim" ]; then
            if [ -e (loop)/X86/SOURCES/BOOT.WIM ]; then set wim_real="/X86/SOURCES/BOOT.WIM"; fi
          elif [ "$wim" = "/boot/boot.wim" ]; then
            if [ -e (loop)/BOOT/BOOT.WIM ]; then set wim_real="/BOOT/BOOT.WIM"; fi
          fi
          if [ -n "$wim_real" ]; then
            set anywim=1
            # Generic auto-detection by ISO contents, no per-app
            # list: Windows install media carries setup.exe and/or
            # an install image; any other boot.wim ISO is generic
            # WinPE/recovery media and boots with its own shell.
            set kind="winpe"
            if [ -e (loop)/setup.exe ]; then set kind="setup"; fi
            if [ -e (loop)/SETUP.EXE ]; then set kind="setup"; fi
            if [ -e (loop)/sources/setup.exe ]; then set kind="setup"; fi
            if [ -e (loop)/SOURCES/SETUP.EXE ]; then set kind="setup"; fi
            if [ -e (loop)/sources/install.wim ]; then set kind="setup"; fi
            if [ -e (loop)/SOURCES/INSTALL.WIM ]; then set kind="setup"; fi
            if [ -e (loop)/sources/install.esd ]; then set kind="setup"; fi
            if [ -e (loop)/SOURCES/INSTALL.ESD ]; then set kind="setup"; fi
            if [ -e (loop)/sources/install.swm ]; then set kind="setup"; fi
            if [ -e (loop)/SOURCES/INSTALL.SWM ]; then set kind="setup"; fi
            if [ "$wim" = "/x64/sources/boot.wim" ]; then
              if [ -e (loop)/x64/setup.exe ]; then set kind="setup"; fi
              if [ -e (loop)/X64/SETUP.EXE ]; then set kind="setup"; fi
              if [ -e (loop)/x64/sources/setup.exe ]; then set kind="setup"; fi
              if [ -e (loop)/X64/SOURCES/SETUP.EXE ]; then set kind="setup"; fi
              if [ -e (loop)/x64/sources/install.wim ]; then set kind="setup"; fi
              if [ -e (loop)/X64/SOURCES/INSTALL.WIM ]; then set kind="setup"; fi
              if [ -e (loop)/x64/sources/install.esd ]; then set kind="setup"; fi
              if [ -e (loop)/X64/SOURCES/INSTALL.ESD ]; then set kind="setup"; fi
              if [ -e (loop)/x64/sources/install.swm ]; then set kind="setup"; fi
              if [ -e (loop)/X64/SOURCES/INSTALL.SWM ]; then set kind="setup"; fi
              set label="$isoname (64-bit)$where"
            elif [ "$wim" = "/x86/sources/boot.wim" ]; then
              if [ -e (loop)/x86/setup.exe ]; then set kind="setup"; fi
              if [ -e (loop)/X86/SETUP.EXE ]; then set kind="setup"; fi
              if [ -e (loop)/x86/sources/setup.exe ]; then set kind="setup"; fi
              if [ -e (loop)/X86/SOURCES/SETUP.EXE ]; then set kind="setup"; fi
              if [ -e (loop)/x86/sources/install.wim ]; then set kind="setup"; fi
              if [ -e (loop)/X86/SOURCES/INSTALL.WIM ]; then set kind="setup"; fi
              if [ -e (loop)/x86/sources/install.esd ]; then set kind="setup"; fi
              if [ -e (loop)/X86/SOURCES/INSTALL.ESD ]; then set kind="setup"; fi
              if [ -e (loop)/x86/sources/install.swm ]; then set kind="setup"; fi
              if [ -e (loop)/X86/SOURCES/INSTALL.SWM ]; then set kind="setup"; fi
              set label="$isoname (32-bit)$where"
            else
              set label="$isoname$where"
            fi
            # Windows 7/Vista-era install media has no
            # EFI/BOOT/BOOTX64.EFI (added in Windows 8). Such media
            # gets the testsigning BCD (bootra/BCD-win7, generated
            # by the host's bcdedit at prepare/update time) so the
            # helper can load the bundled generic USB 3.0 (xHCI)
            # driver in Windows 7 PE x64, which has no inbox xHCI
            # driver and enforces driver signatures. Newer media
            # keeps its own BCD untouched.
            set legacywin=0
            if [ "$kind" = "setup" ]; then
              set legacywin=1
              if [ -e (loop)/efi/boot/bootx64.efi ]; then set legacywin=0; fi
              if [ -e (loop)/EFI/BOOT/BOOTX64.EFI ]; then set legacywin=0; fi
              if [ -e (loop)/efi/boot/bootia32.efi ]; then set legacywin=0; fi
              if [ -e (loop)/EFI/BOOT/BOOTIA32.EFI ]; then set legacywin=0; fi
            fi
            # UEFI firmware runs only EFI binaries of its own
            # architecture: a 32-bit Windows ISO (IA32 bootmgfw in
            # boot.wim) cannot boot on 64-bit UEFI at all, and a
            # 64-bit ISO cannot boot on 32-bit UEFI. wimboot just
            # returns EFI_LOAD_ERROR (start_image 0x8000...001).
            # Detect the ISO architecture and explain plainly
            # instead of attempting a doomed boot. Legacy BIOS
            # boots both, so this only applies under UEFI.
            set isoarch=""
            if [ "$wim" = "/x86/sources/boot.wim" ]; then set isoarch="i386"; fi
            if [ "$wim" = "/x64/sources/boot.wim" ]; then set isoarch="x86_64"; fi
            if [ -z "$isoarch" ]; then
              if [ "$has32" = "1" ]; then
                if [ "$has64" = "0" ]; then set isoarch="i386"; fi
              fi
              if [ "$has64" = "1" ]; then
                if [ "$has32" = "0" ]; then set isoarch="x86_64"; fi
              fi
            fi
            set archmismatch=0
            if [ "$grub_platform" != "pc" ]; then
              if [ -n "$isoarch" ]; then
                if [ "$isoarch" != "$grub_cpu" ]; then set archmismatch=1; fi
              fi
            fi
            if [ "$archmismatch" = "1" ]; then
              if [ "$isoarch" = "i386" ]; then
                menuentry "$isoname (32-bit ISO - use Legacy mode)$where" {{
                  echo ""
                  echo "  This is a 32-bit Windows ISO."
                  echo "  It cannot boot in 64-bit UEFI mode."
                  echo ""
                  echo "  Reboot and choose the USB drive in"
                  echo "  Legacy (CSM) mode instead, or copy a"
                  echo "  64-bit ISO onto this drive."
                  echo ""
                  echo "  Press ESC to return to the menu."
                  sleep 30
                }}
              else
                menuentry "$isoname (64-bit ISO - not for 32-bit UEFI)$where" {{
                  echo ""
                  echo "  This is a 64-bit Windows ISO."
                  echo "  It cannot boot in 32-bit UEFI mode."
                  echo ""
                  echo "  Copy a 32-bit ISO onto this drive,"
                  echo "  or boot it on a 64-bit UEFI PC."
                  echo ""
                  echo "  Press ESC to return to the menu."
                  sleep 30
                }}
              fi
            else
            menuentry "$label" "$isofile" "$plain" "$wim_real" "$kind" "$legacywin" {{
              set iso_path="$3"
              set wim_path="$4"
              set kind="$5"
              set legacywin="$6"
              # No `return` anywhere in this entry: GRUB's return is
              # for functions, and in a menuentry it does not reliably
              # stop execution (real hardware showed the loading
              # screen printed after a fatal loopback error, then a
              # hang). A flag gates every later stage instead, so a
              # failed stage can never fall through to loading.
              set bootra_ok=1
              # Boot-device disk first (v0.7.6), data mirror first
              # within it (v0.7.3 HP Legacy fix).
{bootdev_probe}
              if [ ! -f ($bootdev)/bootra/grub.cfg ]; then
                echo "ERROR: could not find the Bootra boot partition."
                echo "bootdev=$bootdev root=$root prefix=$prefix"
                sleep 10
                set bootra_ok=0
              fi
              if [ "$bootra_ok" = "1" ]; then
                set root=$bootdev
                set prefix=($bootdev)/bootra
                if [ "$kind" = "setup" ]; then
                  if ! save_env -f ($bootdev)/boot/grub/grubenv iso_path; then
                    echo "ERROR: could not save the selected ISO path."
                    echo "Ensure the BOOTRA drive is not NTFS-compressed or encrypted."
                    echo "Not booting, to avoid starting the wrong ISO."
                    sleep 10
                    set bootra_ok=0
                  fi
                fi
              fi
              if [ "$bootra_ok" = "1" ]; then
                # Re-derive the data device NOW, on the same disk as
                # the boot partition, and rebuild the ISO path from
                # the plain path. The device name captured while the
                # menu was built is never trusted: real hardware
                # (UEFI-only update, G580) failed loopback with
                # "unknown filesystem" on the captured name although
                # the scan had opened the same ISO minutes earlier.
                regexp --set=1:bootdisk '^(hd[0-9]+),' "$bootdev"
                regexp --set=1:partstyle ',(msdos|gpt)[0-9]+$' "$bootdev"
                set datadev=""
                if [ -n "$bootdisk" ]; then
                  set p1="$bootdisk,${{partstyle}}1"
                  set p2="$bootdisk,${{partstyle}}2"
                  if [ -e ($p1)/{marker} ]; then
                    set datadev="$p1"
                  elif [ -e ($p2)/{marker} ]; then
                    set datadev="$p2"
                  fi
                fi
                if [ -z "$datadev" ]; then
                  search --no-floppy --file /{marker} --set=datadev
                fi
                set iso_full="($datadev)$iso_path"
                # Delete a loopback device left by a previous
                # failed attempt first, or GRUB prints
                # "device name already exists" on every retry.
                if [ -n "$bootra_loopdev" ]; then
                  loopback -d $bootra_loopdev
                  set bootra_loopdev=""
                fi
                set loopdev="loop"
                if ! loopback loop "$iso_full"; then
                  # One retry with a fresh search: USB devices can
                  # renumber or wake slowly under some firmware.
                  # A second device name avoids deleting a possibly
                  # nonexistent loop device, which GRUB reports as
                  # a noisy "error: device not found." on screen.
                  search --no-floppy --file /{marker} --set=datadev
                  set iso_full="($datadev)$iso_path"
                  set loopdev="loop2"
                  if ! loopback loop2 "$iso_full"; then
                    echo "ERROR: could not open the ISO file."
                    echo "iso=$iso_full datadev=$datadev bootdev=$bootdev"
                    sleep 10
                    set bootra_ok=0
                  fi
                fi
                if [ "$bootra_ok" = "1" ]; then
                  set bootra_loopdev="$loopdev"
                fi
              fi
              if [ "$bootra_ok" = "1" ]; then
                regexp --set=1:iso_name '^.*/(.*)$' "$iso_path"
                echo ""
                echo "  Bootra"
                echo "  ----------------------------------------"
                echo ""
                echo "  $iso_name"
                echo ""
                if [ "$kind" = "setup" ]; then
                  echo "  Loading Windows Setup..."
                else
                  echo "  Loading WinPE..."
                fi
                echo "  Reading boot.wim into RAM. This can take a"
                echo "  minute on a slow USB drive."
                echo ""
                # Boot-device disk first (v0.7.6), data mirror first
              # within it (v0.7.3 HP Legacy fix).
{bootdev_probe}
                set root=$bootdev
                set prefix=($bootdev)/bootra
                set wimboot_file="wimboot"
                if [ "$grub_platform" != "pc" ]; then
                  if [ "$grub_cpu" = "i386" ]; then
                    set wimboot_file="wimboot.i386"
                  fi
                fi
                if [ ! -f ($bootdev)/bootra/$wimboot_file ]; then
                  echo "ERROR: $wimboot_file is missing on the boot partition."
                  echo "bootdev=$bootdev root=$root prefix=$prefix"
                  sleep 10
                  set bootra_ok=0
                fi
                if [ "$bootra_ok" = "1" ]; then
                  if [ ! -f ($loopdev)$wim_path ]; then
                    echo "ERROR: boot.wim is not readable inside the ISO."
                    echo "iso=$iso_full wim=$wim_path bootdev=$bootdev"
                    sleep 10
                    set bootra_ok=0
                  fi
                fi
                if [ "$bootra_ok" = "1" ]; then
                  if [ "$kind" = "setup" ]; then
                    if [ ! -f ($bootdev)/bootra/winpeshl.ini ]; then
                      echo "ERROR: winpeshl.ini is missing on the boot partition."
                      echo "bootdev=$bootdev"
                      sleep 10
                      set bootra_ok=0
                    fi
                    if [ ! -f ($bootdev)/bootra/Bootra.ini ]; then
                      echo "ERROR: Bootra.ini is missing on the boot partition."
                      echo "bootdev=$bootdev"
                      sleep 10
                      set bootra_ok=0
                    fi
                    if [ ! -f ($bootdev)/bootra/BootraMount64.exe ]; then
                      echo "ERROR: BootraMount64.exe is missing on the boot partition."
                      echo "bootdev=$bootdev"
                      sleep 10
                      set bootra_ok=0
                    fi
                    if [ ! -f ($bootdev)/bootra/BootraMount32.exe ]; then
                      echo "ERROR: BootraMount32.exe is missing on the boot partition."
                      echo "bootdev=$bootdev"
                      sleep 10
                      set bootra_ok=0
                    fi
                    if [ ! -f ($bootdev)/boot/grub/grubenv ]; then
                      echo "ERROR: grubenv is missing on the boot partition."
                      echo "bootdev=$bootdev"
                      sleep 10
                      set bootra_ok=0
                    fi
                  fi
                fi
              fi
              if [ "$bootra_ok" = "1" ]; then
                set bcdarg=""
                if [ "$kind" = "setup" ]; then
                  if [ "$legacywin" = "1" ]; then
                    if [ -f ($bootdev)/bootra/BCD-win7 ]; then
                      set bcdarg="newc:BCD:($bootdev)/bootra/BCD-win7"
                    fi
                  fi
                fi
                if [ "$grub_platform" = "pc" ]; then
                  linux16 ($bootdev)/bootra/wimboot gui quiet
                  # Swap only when the USB drive is hd0 (firmware
                  # booted it first) and a second disk (hd1) exists;
                  # if USB is already hd1 the internal disk is hd0,
                  # and swapping with no hd1 would break BIOS order.
                  regexp --set=1:bootdisk '^(hd[0-9]+)' "$bootdev"
                  if [ "$bootdisk" = "hd0" ]; then
                    set has_hd1=0
                    if [ -e (hd1,msdos1) ]; then set has_hd1=1; fi
                    if [ -e (hd1,gpt1) ]; then set has_hd1=1; fi
                    if [ -e (hd1,msdos2) ]; then set has_hd1=1; fi
                    if [ -e (hd1,gpt2) ]; then set has_hd1=1; fi
                    if [ "$has_hd1" = "1" ]; then
                      drivemap -s hd0 hd1
                    fi
                  fi
                  if [ "$kind" = "setup" ]; then
                    initrd16 newc:boot.wim:($loopdev)$wim_path newc:winpeshl.ini:($bootdev)/bootra/winpeshl.ini newc:Bootra.ini:($bootdev)/bootra/Bootra.ini newc:BootraMount64.exe:($bootdev)/bootra/BootraMount64.exe newc:BootraMount32.exe:($bootdev)/bootra/BootraMount32.exe newc:Bootra.env:($bootdev)/boot/grub/grubenv $bcdarg
                  else
                    initrd16 newc:boot.wim:($loopdev)$wim_path
                  fi
                else
                  # UEFI only (fix17, KiA hardware): manual Enter
                  # failed/hung reading wimboot ("failure reading
                  # sector ... from hd0") while the same entry via
                  # timeout booted. The USB read is transiently
                  # unstable right at manual selection; retry after
                  # a short settle, then fall back to the wimboot
                  # copy on the other Bootra partition (data mirror
                  # <-> FAT32 boot partition). Legacy/Single paths
                  # are untouched.
                  set wimboot_loaded=0
                  if linux ($bootdev)/bootra/$wimboot_file gui quiet; then
                    set wimboot_loaded=1
                  fi
                  if [ "$wimboot_loaded" = "0" ]; then
                    sleep 2
                    if linux ($bootdev)/bootra/$wimboot_file gui quiet; then
                      set wimboot_loaded=1
                    fi
                  fi
                  if [ "$wimboot_loaded" = "0" ]; then
                    regexp --set=1:bootdisk '^(hd[0-9]+),' "$bootdev"
                    regexp --set=1:partstyle ',(msdos|gpt)[0-9]+$' "$bootdev"
                    regexp --set=1:partfull ',((msdos|gpt)[0-9]+)$' "$bootdev"
                    set altdev=""
                    if [ "$partfull" = "${{partstyle}}1" ]; then set altdev="$bootdisk,${{partstyle}}2"; fi
                    if [ "$partfull" = "${{partstyle}}2" ]; then set altdev="$bootdisk,${{partstyle}}1"; fi
                    if [ -n "$altdev" ]; then
                      if [ -f ($altdev)/bootra/$wimboot_file ]; then
                        if linux ($altdev)/bootra/$wimboot_file gui quiet; then
                          set bootdev="$altdev"
                          set root=$bootdev
                          set prefix=($bootdev)/bootra
                          set wimboot_loaded=1
                          if [ "$kind" = "setup" ]; then
                            save_env -f ($bootdev)/boot/grub/grubenv iso_path
                            set bcdarg=""
                            if [ "$legacywin" = "1" ]; then
                              if [ -f ($bootdev)/bootra/BCD-win7 ]; then
                                set bcdarg="newc:BCD:($bootdev)/bootra/BCD-win7"
                              fi
                            fi
                          fi
                        fi
                      fi
                    fi
                  fi
                  if [ "$wimboot_loaded" = "1" ]; then
                    if [ "$kind" = "setup" ]; then
                      initrd newc:boot.wim:($loopdev)$wim_path newc:winpeshl.ini:($bootdev)/bootra/winpeshl.ini newc:Bootra.ini:($bootdev)/bootra/Bootra.ini newc:BootraMount64.exe:($bootdev)/bootra/BootraMount64.exe newc:BootraMount32.exe:($bootdev)/bootra/BootraMount32.exe newc:Bootra.env:($bootdev)/boot/grub/grubenv $bcdarg
                    else
                      initrd newc:boot.wim:($loopdev)$wim_path
                    fi
                  else
                    echo "ERROR: could not load wimboot."
                    echo "Try another USB port, or boot in Legacy mode."
                    sleep 10
                  fi
                fi
              fi
            }}
            fi
          fi
        done
        fi
        loopback -d loop
      fi
      if [ "$anywim" = "0" ]; then
        menuentry "$isoname (not bootable)$where" {{
          echo ""
          echo "  This ISO cannot be booted."
          echo ""
          echo "  It contains no Windows or WinPE boot image"
          echo "  (boot.wim), so it is probably a data or"
          echo "  driver-pack ISO. Copy a Windows install or"
          echo "  WinPE recovery ISO to boot from it."
          echo ""
          echo "  Press ESC to return to the menu."
          sleep 30
        }}
      fi
    fi
  fi
done

if [ "$found" = "0" ]; then
  if [ "$skipped" = "1" ]; then
    menuentry "No usable ISO found - rename files with unsupported characters" {{
      echo ""
      echo "One or more ISO files were skipped because their"
      echo "name contains characters GRUB cannot quote safely"
      echo "(quotes or backslash). Rename them and reboot."
      echo ""
      echo "Press ESC to return to the menu."
      sleep 30
    }}
  else
    menuentry "No ISO found - copy ISO files onto this drive" {{
      echo ""
      echo "No ISO file was found on this drive."
      echo "Copy your Windows or WinPE recovery .iso files"
      echo "onto the large partition (the root folder or"
      echo "any folder on it), then boot again."
      echo ""
      echo "Press ESC to return to the menu."
      sleep 30
    }}
  fi
fi

menuentry "Reboot" {{
  reboot
}}
menuentry "Power off" {{
  halt
}}
"#,
        version = APP_VERSION,
        timeout = grub_timeout,
        marker = DATA_MARKER,
        scan = scan,
        bootdev_probe = grub_bootdev_probe()
    )
}


/// Single-mode GRUB config (v0.8.0): the ISO's files were extracted
/// onto the NTFS data partition (Rufus-style), so there is no ISO
/// scan and no menu - timeout 0 boots the one extracted boot.wim
/// directly via wimboot. Setup media gets the helper injection with
/// Bootra.env carrying single=1 (helper launches setup.exe from the
/// extracted files, no ISO mount); generic WinPE boots unmodified.
pub fn grub_cfg_single(wim_path: &str, is_setup: bool, legacywin: bool) -> String {
    let kind = if is_setup { "setup" } else { "winpe" };
    let legacy = if legacywin { "1" } else { "0" };
    format!(
        r#"# Bootra {version} - Single mode. Generated; do not edit.
set timeout=0
set default=0
set enable_progress_indicator=1
terminal_output console
set gfxmode=text
set gfxpayload=text
{bootdev_probe}
set datadev=""
regexp --set=1:bootdisk '^(hd[0-9]+),' "$bootdev"
regexp --set=1:partstyle ',(msdos|gpt)[0-9]+$' "$bootdev"
if [ -n "$bootdisk" ]; then
  set p1="$bootdisk,${{partstyle}}1"
  set p2="$bootdisk,${{partstyle}}2"
  if [ -e ($p1)/{marker} ]; then
    set datadev="$p1"
  elif [ -e ($p2)/{marker} ]; then
    set datadev="$p2"
  fi
fi
if [ -z "$datadev" ]; then
  search --no-floppy --file /{marker} --set=datadev
fi
set root=$bootdev
set prefix=($bootdev)/bootra
menuentry "Bootra" {{
  set bootra_ok=1
{bootdev_probe}
  if [ ! -f ($bootdev)/bootra/grub.cfg ]; then
    echo "ERROR: could not find the Bootra boot partition."
    sleep 10
    set bootra_ok=0
  fi
  if [ "$bootra_ok" = "1" ]; then
    set root=$bootdev
    set prefix=($bootdev)/bootra
    regexp --set=1:bootdisk '^(hd[0-9]+),' "$bootdev"
    regexp --set=1:partstyle ',(msdos|gpt)[0-9]+$' "$bootdev"
    set datadev=""
    if [ -n "$bootdisk" ]; then
      set p1="$bootdisk,${{partstyle}}1"
      set p2="$bootdisk,${{partstyle}}2"
      if [ -e ($p1)/{marker} ]; then
        set datadev="$p1"
      elif [ -e ($p2)/{marker} ]; then
        set datadev="$p2"
      fi
    fi
    if [ -z "$datadev" ]; then
      search --no-floppy --file /{marker} --set=datadev
    fi
    echo ""
    echo "  Bootra"
    echo "  ----------------------------------------"
    echo ""
    if [ "{kind}" = "setup" ]; then
      echo "  Loading Windows Setup..."
    else
      echo "  Loading WinPE..."
    fi
    echo ""
    if [ ! -f ($bootdev)/bootra/wimboot ]; then
      echo "ERROR: wimboot is missing on the boot partition."
      sleep 10
      set bootra_ok=0
    fi
    if [ ! -f ($datadev){wim_path} ]; then
      echo "ERROR: boot.wim is missing on this drive."
      echo "wim=($datadev){wim_path}"
      sleep 10
      set bootra_ok=0
    fi
  fi
  if [ "$bootra_ok" = "1" ]; then
    set bcdarg=""
    if [ "{kind}" = "setup" ]; then
      if [ "{legacy}" = "1" ]; then
        if [ -f ($bootdev)/bootra/BCD-win7 ]; then
          set bcdarg="newc:BCD:($bootdev)/bootra/BCD-win7"
        fi
      fi
    fi
    if [ "$grub_platform" = "pc" ]; then
      linux16 ($bootdev)/bootra/wimboot gui quiet
      regexp --set=bootdisk '^(hd[0-9]+)' "$bootdev"
      if [ "$bootdisk" = "hd0" ]; then
        drivemap -s hd0 hd1
      fi
      if [ "{kind}" = "setup" ]; then
        initrd16 newc:boot.wim:($datadev){wim_path} newc:winpeshl.ini:($bootdev)/bootra/winpeshl.ini newc:Bootra.ini:($bootdev)/bootra/Bootra.ini newc:BootraMount64.exe:($bootdev)/bootra/BootraMount64.exe newc:BootraMount32.exe:($bootdev)/bootra/BootraMount32.exe newc:Bootra.env:($bootdev)/bootra/BootraSingle.env $bcdarg
      else
        initrd16 newc:boot.wim:($datadev){wim_path}
      fi
    elif [ "$grub_cpu" = "i386" ]; then
      linux ($bootdev)/bootra/wimboot.i386 gui quiet
      if [ "{kind}" = "setup" ]; then
        initrd newc:boot.wim:($datadev){wim_path} newc:winpeshl.ini:($bootdev)/bootra/winpeshl.ini newc:Bootra.ini:($bootdev)/bootra/Bootra.ini newc:BootraMount64.exe:($bootdev)/bootra/BootraMount64.exe newc:BootraMount32.exe:($bootdev)/bootra/BootraMount32.exe newc:Bootra.env:($bootdev)/bootra/BootraSingle.env $bcdarg
      else
        initrd newc:boot.wim:($datadev){wim_path}
      fi
    else
      linux ($bootdev)/bootra/wimboot gui quiet
      if [ "{kind}" = "setup" ]; then
        initrd newc:boot.wim:($datadev){wim_path} newc:winpeshl.ini:($bootdev)/bootra/winpeshl.ini newc:Bootra.ini:($bootdev)/bootra/Bootra.ini newc:BootraMount64.exe:($bootdev)/bootra/BootraMount64.exe newc:BootraMount32.exe:($bootdev)/bootra/BootraMount32.exe newc:Bootra.env:($bootdev)/bootra/BootraSingle.env $bcdarg
      else
        initrd newc:boot.wim:($datadev){wim_path}
      fi
    fi
  fi
}}
"#,
        version = APP_VERSION,
        marker = DATA_MARKER,
        bootdev_probe = grub_bootdev_probe(),
        wim_path = wim_path,
        kind = kind,
        legacy = legacy,
    )
}

/// GRUB environment block (exactly 1024 bytes) holding iso_path.
pub fn grubenv_content() -> Vec<u8> {
    let mut block = b"# GRUB Environment Block\niso_path=\n".to_vec();
    block.resize(1024, b'#');
    block
}

pub fn winpeshl_ini_content() -> String {
    // Launch the GUI-subsystem helper directly: no cmd window is
    // ever created in WinPE. Both architectures are listed (the
    // boot.wim architecture is not known here); the matching one
    // runs the whole flow and never exits except by restarting or
    // shutting down, the other simply fails to launch and
    // winpeshl moves on to the next entry.
    "[LaunchApps]\r\n\
     %SYSTEMDRIVE%\\Windows\\System32\\BootraMount64.exe, --start\r\n\
     %SYSTEMDRIVE%\\Windows\\System32\\BootraMount32.exe, --start\r\n"
        .into()
}

/// Settings for the WinPE helper, injected into boot.wim next to it
/// as Bootra.ini (replaces the generated BootraStart.cmd of older
/// versions; there is no startup script and no console any more).
pub fn start_config_content(settings: &Settings) -> String {
    format!(
        "[Bootra]\r\nwin11_bypass={}\r\n",
        if settings.win11_bypass { 1 } else { 0 }
    )
}

/// Marker + instructions placed at the root of the data partition
/// by Prepare, and rewritten by Update (with the drive-icon files,
/// the only data-partition files Update writes; ISO/user files are
/// never touched). Carries the one fixed code: the same constant
/// on every drive/version.
pub fn data_marker_content() -> String {
    format!(
        "Bootra {APP_VERSION} copy-ISO drive.\r\n\
         {BOOTRA_CODE_LINE_PREFIX}{BOOTRA_FIXED_CODE}\r\n\
         Copy your Windows or WinPE recovery ISO files onto this drive\r\n\
         (the root folder or any folder on it), then boot from it.\r\n\
         Secure Boot: with Secure Boot support on (default), the first\r\n\
         boot shows a blue MokManager screen - choose Enroll key from\r\n\
         disk, open the BOOTRABOOT partition (FAT32), select\r\n\
         {MOK_CERT_NAME}, Continue, Yes, Reboot. Once per PC.\r\n"
    )
}

/// autorun.inf content: drive icon + label only, nothing runs.
pub fn autorun_inf_content() -> String {
    format!("[autorun]\r\nIcon={DRIVE_ICON_FILE},0\r\nLabel={APP_NAME}\r\n")
}

// ============================================================================
// Legacy GRUB boot sector patching (pure byte logic, unit-tested)
// ============================================================================

/// Sectors the legacy core image occupies in the post-MBR/GPT gap.
pub fn core_sector_count(core_len: usize) -> u64 {
    (core_len as u64).div_ceil(512)
}

/// Patches GRUB boot.img for writing to sector 0: kernel_sector points at
/// the core image, and bytes 440..512 (disk signature + partition table)
/// are preserved from the disk's existing sector 0.
pub fn patch_boot_img(boot_img: &[u8], existing_sector0: &[u8], core_lba: u64) -> Vec<u8> {
    let mut out = vec![0u8; 512];
    let n = boot_img.len().min(512);
    out[..n].copy_from_slice(&boot_img[..n]);
    out[0x5c..0x60].copy_from_slice(&(core_lba as u32).to_le_bytes());
    out[0x60..0x64].copy_from_slice(&((core_lba >> 32) as u32).to_le_bytes());
    if existing_sector0.len() >= 512 {
        out[440..512].copy_from_slice(&existing_sector0[440..512]);
    }
    out[510] = 0x55;
    out[511] = 0xAA;
    out
}

/// Patches the core image's first sector (diskboot) blocklist so it loads
/// the rest of the core from core_lba+1, and pads to whole sectors.
/// Blocklist entry at offset 500: u64 start sector, u16 length in
/// sectors, u16 load segment (0x0820, as generated by grub-mkimage).
pub fn patch_core_img(core_img: &[u8], core_lba: u64) -> Vec<u8> {
    let sectors = core_sector_count(core_img.len());
    let mut out = vec![0u8; (sectors * 512) as usize];
    out[..core_img.len()].copy_from_slice(core_img);
    if out.len() >= 512 {
        out[500..508].copy_from_slice(&(core_lba + 1).to_le_bytes());
        out[508..510].copy_from_slice(&((sectors - 1) as u16).to_le_bytes());
    }
    out
}

/// True when the core image fits entirely before the first partition.
/// The first partition offset is read back from Windows and checked here;
/// it is never assumed. Sector 0 and the gap sectors lie outside every
/// volume's extents, which is what makes the raw disk-handle write legal
/// without locking or dismounting any volume (Microsoft WriteFile docs:
/// a write on a disk handle succeeds when the sectors do not fall within
/// a volume's extents).
pub fn core_fits_before(
    core_len: usize,
    style: PartitionStyle,
    first_partition_offset_bytes: u64,
) -> bool {
    first_partition_offset_bytes.is_multiple_of(512)
        && style.core_lba() + core_sector_count(core_len) <= first_partition_offset_bytes / 512
}

// ============================================================================
// Prepare / update step ordering (pure decision logic, unit-tested)
//
// The legacy boot code is written while no formatted volume exists on the
// drive (prepare) or while no drive letter is assigned (update), so no
// volume lock/dismount is ever needed. Volume locking failed on real
// hardware twice (error 5) and is not used anywhere.
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrepareStep {
    /// Clear/initialize, create both partitions with NO drive letters,
    /// no formatting yet.
    PartitionWithoutLetters,
    /// Raw sector 0 + gap write; no mounted filesystem exists yet.
    WriteLegacyBootCode,
    /// Format both partitions, then assign drive letters.
    FormatAndAssignLetters,
    WriteBootFiles,
    Verify,
    /// Remove the boot partition's letter (hidden, one visible drive).
    HideBootPartition,
}

pub fn prepare_steps(settings: &Settings) -> Vec<PrepareStep> {
    let mut steps = vec![PrepareStep::PartitionWithoutLetters];
    if settings.boot_mode != BootMode::Uefi {
        steps.push(PrepareStep::WriteLegacyBootCode);
    }
    steps.push(PrepareStep::FormatAndAssignLetters);
    steps.push(PrepareStep::WriteBootFiles);
    if settings.verify_after_write {
        steps.push(PrepareStep::Verify);
    }
    steps.push(PrepareStep::HideBootPartition);
    steps
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateStep {
    AssignBootLetter,
    WriteBootFiles,
    Verify,
    /// Remove BOTH drive letters before the raw legacy write.
    RemoveBothLetters,
    WriteLegacyBootCode,
    /// Restore only the data letter; the boot partition stays hidden.
    RestoreDataLetter,
    HideBootPartition,
}

pub fn update_steps(settings: &Settings) -> Vec<UpdateStep> {
    let mut steps = vec![UpdateStep::AssignBootLetter, UpdateStep::WriteBootFiles];
    if settings.verify_after_write {
        steps.push(UpdateStep::Verify);
    }
    if settings.boot_mode != BootMode::Uefi {
        steps.push(UpdateStep::RemoveBothLetters);
        steps.push(UpdateStep::WriteLegacyBootCode);
        steps.push(UpdateStep::RestoreDataLetter);
    } else {
        steps.push(UpdateStep::HideBootPartition);
    }
    steps
}

/// What an update will actually do, decided from the selected settings
/// and the partition style the drive really has. Pure logic so the
/// honesty rules are unit-tested:
/// - The legacy core image is always written for the drive's real
///   style, never the GUI selection. A differing selection is reported
///   (style_note), not silently ignored and not applied: changing
///   MBR/GPT requires Prepare, which erases the drive.
/// - Legacy-only removes the UEFI boot files, so the boot mode change
///   really takes effect. UEFI-only does not rewrite legacy code; any
///   existing legacy GRUB code is left in place and reported
///   (legacy_note), because there is no safe way to un-write it.
#[derive(Debug, Clone, PartialEq)]
pub struct UpdatePlan {
    pub effective_style: PartitionStyle,
    pub write_uefi_files: bool,
    pub remove_uefi_files: bool,
    pub write_legacy_code: bool,
    pub style_note: Option<String>,
    pub legacy_note: Option<String>,
}

pub fn update_plan(settings: &Settings, actual_style: PartitionStyle) -> UpdatePlan {
    let style_note = if settings.partition_style != actual_style {
        Some(format!(
            "Note: this drive is {} and stays {}; the selected {} partition style was not applied. Changing the partition style requires Prepare, which erases the drive.",
            actual_style.as_str(),
            actual_style.as_str(),
            settings.partition_style.as_str()
        ))
    } else {
        None
    };
    let legacy_note = if settings.boot_mode == BootMode::Uefi {
        Some(
            "Note: UEFI-only selected; existing Legacy boot code was left unchanged (it cannot be safely removed). Use Prepare to rebuild the drive without it."
                .to_string(),
        )
    } else {
        None
    };
    UpdatePlan {
        effective_style: actual_style,
        write_uefi_files: settings.boot_mode != BootMode::Legacy,
        remove_uefi_files: settings.boot_mode == BootMode::Legacy,
        write_legacy_code: settings.boot_mode != BootMode::Uefi,
        style_note,
        legacy_note,
    }
}

/// Error when Update is pointed at a drive that is not a Bootra drive.
/// Update never guesses and never formats; Prepare is the only way to
/// turn such a drive into a Bootra drive, and it erases it.
pub fn not_bootra_drive_error() -> String {
    "This USB drive is not a Bootra drive, so there is nothing to update. Update never formats. Use Prepare first if you want to make it a Bootra drive (Prepare erases everything on it)."
        .to_string()
}

/// Error when the layout matches but the data-partition marker is gone:
/// without the marker the boot menu cannot find the ISO partition, and
/// guessing could rewrite the wrong drive's boot files.
pub fn marker_missing_error() -> String {
    format!(
        "This drive has the Bootra layout but the {DATA_MARKER} marker file is missing from the BOOTRA drive, so Update stopped without changing the boot files. Restore that file at the root of the BOOTRA drive, then run Update again. Your ISO files were not touched."
    )
}

/// Error when the layout matches but the marker does not contain
/// the exact fixed code:
/// Update stops before writing anything.
pub fn wrong_code_error() -> String {
    format!(
        "This drive has the Bootra layout but the {DATA_MARKER} marker does not contain the Bootra code, so Update stopped without changing anything. Your ISO files were not touched."
    )
}

/// Error when the layout matches but the data partition has no drive
/// letter. The drive is still a Bootra drive; Update restores the
/// letter, so this must never direct the user to erase it.
pub fn data_letter_missing_error() -> String {
    "This drive has the Bootra layout but the BOOTRA data partition has no drive letter, so its marker file could not be checked. Run Update boot files to restore the drive letter and update it. Your ISO files will not be touched."
        .to_string()
}

/// UEFI boot files on the boot partition. A Legacy-only update removes
/// exactly these (nothing else) so the UEFI boot entry disappears.
pub const EFI_BOOT_FILES: [&str; 5] = [
    "EFI\\Boot\\bootx64.efi",
    "EFI\\Boot\\grubx64.efi",
    "EFI\\Boot\\mmx64.efi",
    "EFI\\Boot\\bootia32.efi",
    "EFI\\Boot\\bootra.cer",
];

/// Public Secure Boot certificate name on the data partition root,
/// where MokManager's "Enroll key from disk" can find it.
pub const MOK_CERT_NAME: &str = "ENROLL_THIS_KEY_IN_MOKMANAGER.cer";

/// Plain-English one-time enrollment steps shown after Prepare/
/// Update with Secure Boot support on.
pub fn secure_boot_enroll_text() -> &'static str {
    "One small step on the first boot: a blue screen appears once per PC.\n\
     1. Enroll key from disk\n\
     2. Open BOOTRABOOT and select ENROLL_THIS_KEY_IN_MOKMANAGER.cer\n\
     3. Continue, then Yes, then Reboot\n\
     After that, Secure Boot can stay on."
}

/// Friendly success text (Multi Prepare). `has_uefi` false means
/// Legacy-only; `secure_boot` is the toggle the operation ran with.
pub fn multi_prepared_text(has_uefi: bool, secure_boot: bool) -> String {
    let base = "All set! Copy your Windows ISO files onto the BOOTRA drive \
                (root folder or any folder), then boot from it and pick one from the menu.";
    if !has_uefi {
        format!("{base}\n\nThis drive boots in Legacy BIOS mode.")
    } else if secure_boot {
        format!("{base}\n\n{}", secure_boot_enroll_text())
    } else {
        format!("{base}\n\nOne note: Secure Boot must be off in the PC BIOS.")
    }
}

/// Friendly success text (Multi Update, ISOs kept).
pub fn multi_updated_text(has_uefi: bool, secure_boot: bool) -> String {
    let base = "All set! The boot files are up to date and your ISO files \
                are untouched - nothing was formatted.";
    if !has_uefi {
        format!("{base}\n\nThis drive boots in Legacy BIOS mode.")
    } else if secure_boot {
        format!("{base}\n\n{}", secure_boot_enroll_text())
    } else {
        format!("{base}\n\nOne note: Secure Boot must be off in the PC BIOS.")
    }
}

/// Friendly success text (Single Write).
pub fn single_done_text() -> &'static str {
    "All set! The Windows files are on the drive. Boot from it and \
     Windows Setup starts right away."
}

// ============================================================================
// Update check (GitHub latest release)
// ============================================================================

pub const GITHUB_URL: &str = "https://github.com/kiaashkan/Bootra";

/// Marker file remembering the first-launch update question was
/// already asked, so later launches never prompt (and never touch
/// the network). Lives under %LOCALAPPDATA%\Bootra; None when the
/// base path is unknown/empty (then ask, as before).
pub fn update_asked_path(local_app_data: Option<&str>) -> Option<std::path::PathBuf> {
    let base = local_app_data?.trim();
    if base.is_empty() {
        return None;
    }
    Some(
        std::path::Path::new(base)
            .join("Bootra")
            .join("update-asked.txt"),
    )
}

/// Ask about updates only on the very first launch: once the
/// marker exists, never again (About has a manual check).
pub fn should_ask_update(marker_exists: bool) -> bool {
    !marker_exists
}

/// Parse "v1.2.3" / "1.2" into numeric components; None on junk.
pub fn parse_version(s: &str) -> Option<Vec<u64>> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    if s.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for part in s.split('.') {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        out.push(part.parse::<u64>().ok()?);
    }
    Some(out)
}

/// True when `latest` is strictly newer than `current`.
pub fn version_is_newer(latest: &str, current: &str) -> bool {
    let (Some(a), Some(b)) = (parse_version(latest), parse_version(current)) else {
        return false;
    };
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (
            a.get(i).copied().unwrap_or(0),
            b.get(i).copied().unwrap_or(0),
        );
        if x != y {
            return x > y;
        }
    }
    false
}

#[derive(Debug, Clone, PartialEq)]
pub struct UpdateInfo {
    pub version: String,
    pub url: String,
    /// Asset size from the GitHub API (0 when unknown).
    pub size: u64,
    /// Asset SHA-256 from the GitHub API digest, when provided.
    pub sha256: Option<String>,
}

/// Extract tag + download URL from a GitHub "latest release" JSON
/// body. Prefers the direct .exe asset, falls back to the release
/// page. Only https://github.com/ URLs are accepted.
pub fn parse_latest_release(body: &str) -> Option<UpdateInfo> {
    let v = json::parse(body).ok()?;
    let tag = v.get("tag_name")?.as_str()?;
    parse_version(tag)?;
    let version = tag.trim().trim_start_matches(['v', 'V']).to_string();
    let mut url = String::new();
    let mut size: u64 = 0;
    let mut sha256: Option<String> = None;
    if let Some(assets) = v.get("assets").and_then(|a| a.as_arr()) {
        for asset in assets {
            let name = asset.get("name").and_then(|n| n.as_str()).unwrap_or("");
            if name.to_ascii_lowercase().ends_with(".exe") {
                if let Some(dl) = asset.get("browser_download_url").and_then(|u| u.as_str()) {
                    url = dl.to_string();
                    size = asset
                        .get("size")
                        .and_then(|n| n.as_i64())
                        .filter(|n| *n > 0)
                        .unwrap_or(0) as u64;
                    sha256 = asset
                        .get("digest")
                        .and_then(|d| d.as_str())
                        .and_then(|d| d.strip_prefix("sha256:"))
                        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
                        .map(|h| h.to_ascii_lowercase());
                    break;
                }
            }
        }
    }
    // In-app update needs a real exe asset on github.com; without
    // one there is nothing safe to download.
    if !url.starts_with("https://github.com/") {
        return None;
    }
    Some(UpdateInfo { version, url, size, sha256 })
}

/// Result of a user-approved update check. The check only ever
/// runs after the user picks "Update" at startup; "Not now" means
/// no network connection at all.
#[derive(Debug, Clone, PartialEq)]
pub enum UpdateCheckOutcome {
    Newer(UpdateInfo),
    UpToDate,
    /// Offline, timeout, or an unreadable response.
    Failed,
}

pub fn classify_latest_release(body: Option<&str>, current: &str) -> UpdateCheckOutcome {
    let Some(info) = body.and_then(parse_latest_release) else {
        return UpdateCheckOutcome::Failed;
    };
    if version_is_newer(&info.version, current) {
        UpdateCheckOutcome::Newer(info)
    } else {
        UpdateCheckOutcome::UpToDate
    }
}

/// Verify a downloaded update before it replaces anything: exact
/// size when known, SHA-256 when GitHub provided a digest, and a
/// plausible exe size either way.
pub fn verify_download(info: &UpdateInfo, data: &[u8]) -> Result<(), String> {
    if data.len() < 1_000_000 {
        return Err("The downloaded file is too small to be Bootra.".into());
    }
    if info.size > 0 && data.len() as u64 != info.size {
        return Err(format!(
            "Download incomplete: {} of {} bytes.",
            data.len(),
            info.size
        ));
    }
    if let Some(expected) = &info.sha256 {
        if &sha256::sha256_hex(data) != expected {
            return Err("Downloaded file failed its SHA-256 check.".into());
        }
    }
    if !data.starts_with(b"MZ") {
        return Err("Downloaded file is not a Windows program.".into());
    }
    Ok(())
}

pub fn old_exe_path(current: &std::path::Path) -> std::path::PathBuf {
    let mut name = current.file_name().unwrap_or_default().to_os_string();
    name.push(".old");
    current.with_file_name(name)
}

pub fn new_exe_path(current: &std::path::Path) -> std::path::PathBuf {
    let mut name = current.file_name().unwrap_or_default().to_os_string();
    name.push(".new");
    current.with_file_name(name)
}

/// Swap the running exe for the verified download: current ->
/// .old, download -> current. On any failure the old exe is put
/// back, so the user is never left without a working Bootra.
/// Returns the .old path (cleaned up on next start).
pub fn replace_exe(
    current: &std::path::Path,
    downloaded: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    let old = old_exe_path(current);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(current, &old)
        .map_err(|e| format!("Could not move the current Bootra aside: {e}"))?;
    if let Err(e) = std::fs::rename(downloaded, current) {
        // Roll back: the old version goes back into place.
        let _ = std::fs::rename(&old, current);
        return Err(format!("Could not install the new Bootra: {e}"));
    }
    Ok(old)
}

/// Remove the previous version left by a self-update. Best
/// effort: a still-running old copy may hold it briefly.
pub fn cleanup_old_exe(current: &std::path::Path) {
    let _ = std::fs::remove_file(old_exe_path(current));
    let _ = std::fs::remove_file(new_exe_path(current));
}

// ============================================================================
// About dialog (compact; details live on the project page)
// ============================================================================

pub fn about_text() -> String {
    format!(
        "Bootra v{APP_VERSION}\n\n\
         Prepare a USB drive once, copy your Windows ISO files onto it,\n\
         and boot them from a menu.\n\n\
         Created by KiA Ashkan, with Muse.\n\n\
         Project: github.com/kiaashkan/Bootra\n\
         Third-party licenses: see the project page."
    )
}

// ============================================================================
// Licenses for bundled components
// ============================================================================

pub fn licenses_text() -> String {
    format!(
        "Bootra {APP_VERSION}\n\n\
         Bootra prepares a USB drive for booting Windows ISO files that you\n\
         copy onto it yourself. With Secure Boot support on (default) it\n\
         boots with Secure Boot on after a one-time key enrollment.\n\n\
         Project and updates: {GITHUB_URL}\n\
         Built by KiA Ashkan, with the help of Muse.\n\n\
         Bundled open-source components (written to the USB boot partition):\n\
         - GRUB 2.12 (boot menu) - GNU GPL v3 or later\n\
         - wimboot 2.9.0 with EFI LoadFile2 initrd patch (boots boot.wim) - GNU GPL v2\n\
         - shim 15.8 + MokManager (Secure Boot chain, Fedora build) - BSD 2-Clause\n\
         - ImDisk 2.1.2 (ISO mount driver for Windows 7 PE) - GNU GPL v2\n\
         - xHCI98 3.6.0.0 generic USB 3.0 host controller driver\n\
           (embedded in the WinPE helper, loaded only in old WinPE\n\
           without an inbox USB 3.0 driver, e.g. Windows 7) -\n\
           GNU GPL v2 or later, https://github.com/yeokm1/xhci98\n\
         Full license texts are in the LICENSES folder of the Bootra\n\
         source repository, together with the GRUB progress-module\n\
         source and build recipe for Bootra's modifications.\n\
         No Microsoft files are bundled.\n"
    )
}

/// Parses IOCTL_DISK_GET_DRIVE_LAYOUT_EX output
/// (DRIVE_LAYOUT_INFORMATION_EX + PARTITION_INFORMATION_EX[144]
/// entries after a 48-byte header) into
/// (partition_number, offset, size) for real partitions only.
/// Empty MBR slots (number 0 / length 0) are skipped. Pure and
/// unit-tested: the Legacy boot write re-reads the layout
/// through this natively, with no PowerShell in the path
/// (field failure 2026-12-26: Utility cmdlets unrecognized
/// mid-Write, drive left unformatted).
pub fn parse_drive_layout_ex(buf: &[u8]) -> Vec<(i64, i64, i64)> {
    fn u32_at(b: &[u8], o: usize) -> u32 {
        b.get(o..o + 4)
            .map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
            .unwrap_or(0)
    }
    fn i64_at(b: &[u8], o: usize) -> i64 {
        b.get(o..o + 8)
            .map(|x| i64::from_le_bytes(x.try_into().unwrap_or([0; 8])))
            .unwrap_or(0)
    }
    if buf.len() < 48 || u32_at(buf, 0) > 1 {
        return Vec::new(); // RAW / unknown style: no partitions
    }
    let count = (u32_at(buf, 4) as usize).min(256);
    let mut out = Vec::new();
    for i in 0..count {
        let base = 48 + i * 144;
        if base + 32 > buf.len() {
            break;
        }
        let offset = i64_at(buf, base + 8);
        let size = i64_at(buf, base + 16);
        let number = u32_at(buf, base + 24) as i64;
        if number > 0 && offset > 0 && size > 0 {
            out.push((number, offset, size));
        }
    }
    out.sort();
    out
}
