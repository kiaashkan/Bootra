//! Bootra core logic: copy-ISO mode only.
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
pub const APP_VERSION: &str = "0.7.9";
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
    let mut env: Vec<(String, String)> = vec![
        ("SystemRoot".into(), win_root.into()),
        ("windir".into(), win_root.into()),
        (
            "PATH".into(),
            format!("{sys};{sys}\\Wbem;{sys}\\WindowsPowerShell\\v1.0"),
        ),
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
  for dev in hd0,msdos1 hd0,gpt1 hd0,msdos2 hd0,gpt2 hd1,msdos1 hd1,gpt1 hd1,msdos2 hd1,gpt2; do
    if [ -z "$bootdev" ]; then
      set try=1
      if [ "$pass" = "1" ]; then
        regexp --set=1:devdisk '^(hd[0-9]+),' "$dev"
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
        if picked.len() >= 3 {
            break;
        }
    }
    if picked.is_empty() {
        picked = text
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .take(3)
            .collect();
    }
    let joined = picked.join("\n");
    if joined.chars().count() > 600 {
        let truncated: String = joined.chars().take(597).collect();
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
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            boot_mode: BootMode::Both,
            partition_style: PartitionStyle::Mbr,
            timeout_sec: 10,
            win11_bypass: false,
            verify_after_write: true,
        }
    }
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
            bus_type: v.str_field("BusType"),
            friendly_name: v.str_field("FriendlyName"),
            is_boot: v.bool_field("IsBoot"),
            is_system: v.bool_field("IsSystem"),
            partition_style: v.str_field("PartitionStyle"),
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
    let snap_ser = snapshot.serial_number.trim();
    let cur_ser = current.serial_number.trim();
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

echo "Bootra - choose an ISO"
echo ""

set found=0
for isofile in{scan}; do
  if [ -e "$isofile" ]; then
    # Reject names GRUB cannot quote safely (quote, $, backslash,
    # control chars) instead of interpolating them into menuentry.
    set unsafe_name=0
    set safe=""
    regexp --set=1:safe '^([^"$\\]*)$' "$isofile"
    if [ -z "$safe" ] || [ "$safe" != "$isofile" ]; then set unsafe_name=1; fi
    regexp --set=1:plain '^\([^)]*\)(/.*)$' "$isofile"
    # Never list deleted/system files: Windows keeps them in these
    # two top-level folders, and a deleted ISO there is not a
    # copied ISO the user wants to boot.
    set skip="$unsafe_name"
    regexp --set=1:top '^/([^/]*)/' "$plain"
    if [ "$top" = '$RECYCLE.BIN' ]; then set skip=1; fi
    if [ "$top" = "System Volume Information" ]; then set skip=1; fi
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
        if [ -e (loop)/efi/boot/bootaa64.efi ]; then set armonly=1; fi
        if [ -e (loop)/EFI/BOOT/BOOTAA64.EFI ]; then set armonly=1; fi
        if [ -e (loop)/efi/boot/bootia64.efi ]; then set armonly=1; fi
        if [ -e (loop)/efi/boot/bootx64.efi ]; then set armonly=0; fi
        if [ -e (loop)/EFI/BOOT/BOOTX64.EFI ]; then set armonly=0; fi
        if [ -e (loop)/efi/boot/bootia32.efi ]; then set armonly=0; fi
        if [ -e (loop)/EFI/BOOT/BOOTIA32.EFI ]; then set armonly=0; fi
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
          if [ -e (loop)$wim ]; then
            set anywim=1
            # Generic auto-detection by ISO contents, no per-app
            # list: Windows install media carries setup.exe and/or
            # an install image; any other boot.wim ISO is generic
            # WinPE/recovery media and boots with its own shell.
            set kind="winpe"
            if [ -e (loop)/setup.exe ]; then set kind="setup"; fi
            if [ -e (loop)/sources/setup.exe ]; then set kind="setup"; fi
            if [ -e (loop)/sources/install.wim ]; then set kind="setup"; fi
            if [ -e (loop)/sources/install.esd ]; then set kind="setup"; fi
            if [ -e (loop)/sources/install.swm ]; then set kind="setup"; fi
            if [ "$wim" = "/x64/sources/boot.wim" ]; then
              if [ -e (loop)/x64/setup.exe ]; then set kind="setup"; fi
              if [ -e (loop)/x64/sources/setup.exe ]; then set kind="setup"; fi
              if [ -e (loop)/x64/sources/install.wim ]; then set kind="setup"; fi
              if [ -e (loop)/x64/sources/install.esd ]; then set kind="setup"; fi
              if [ -e (loop)/x64/sources/install.swm ]; then set kind="setup"; fi
              set label="$isoname (64-bit)$where"
            elif [ "$wim" = "/x86/sources/boot.wim" ]; then
              if [ -e (loop)/x86/setup.exe ]; then set kind="setup"; fi
              if [ -e (loop)/x86/sources/setup.exe ]; then set kind="setup"; fi
              if [ -e (loop)/x86/sources/install.wim ]; then set kind="setup"; fi
              if [ -e (loop)/x86/sources/install.esd ]; then set kind="setup"; fi
              if [ -e (loop)/x86/sources/install.swm ]; then set kind="setup"; fi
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
            menuentry "$label" "$isofile" "$plain" "$wim" "$kind" "$legacywin" {{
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
                if [ ! -f ($bootdev)/bootra/wimboot ]; then
                  echo "ERROR: wimboot is missing on the boot partition."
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
                    if [ ! -f ($bootdev)/bootra/BootraMount64.exe ]; then
                      echo "ERROR: BootraMount64.exe is missing on the boot partition."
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
                  # booted it first); if it is already hd1 the
                  # internal disk is hd0 and swapping would invert
                  # the correct order.
                  regexp --set=bootdisk '^(hd[0-9]+)' "$bootdev"
                  if [ "$bootdisk" = "hd0" ]; then
                    drivemap -s hd0 hd1
                  fi
                  if [ "$kind" = "setup" ]; then
                    initrd16 newc:boot.wim:($loopdev)$wim_path newc:winpeshl.ini:($bootdev)/bootra/winpeshl.ini newc:Bootra.ini:($bootdev)/bootra/Bootra.ini newc:BootraMount64.exe:($bootdev)/bootra/BootraMount64.exe newc:BootraMount32.exe:($bootdev)/bootra/BootraMount32.exe newc:Bootra.env:($bootdev)/boot/grub/grubenv $bcdarg
                  else
                    initrd16 newc:boot.wim:($loopdev)$wim_path
                  fi
                elif [ "$grub_cpu" = "i386" ]; then
                  linux ($bootdev)/bootra/wimboot.i386 gui quiet
                  if [ "$kind" = "setup" ]; then
                    initrd newc:boot.wim:($loopdev)$wim_path newc:winpeshl.ini:($bootdev)/bootra/winpeshl.ini newc:Bootra.ini:($bootdev)/bootra/Bootra.ini newc:BootraMount64.exe:($bootdev)/bootra/BootraMount64.exe newc:BootraMount32.exe:($bootdev)/bootra/BootraMount32.exe newc:Bootra.env:($bootdev)/boot/grub/grubenv $bcdarg
                  else
                    initrd newc:boot.wim:($loopdev)$wim_path
                  fi
                else
                  linux ($bootdev)/bootra/wimboot gui quiet
                  if [ "$kind" = "setup" ]; then
                    initrd newc:boot.wim:($loopdev)$wim_path newc:winpeshl.ini:($bootdev)/bootra/winpeshl.ini newc:Bootra.ini:($bootdev)/bootra/Bootra.ini newc:BootraMount64.exe:($bootdev)/bootra/BootraMount64.exe newc:BootraMount32.exe:($bootdev)/bootra/BootraMount32.exe newc:Bootra.env:($bootdev)/boot/grub/grubenv $bcdarg
                  else
                    initrd newc:boot.wim:($loopdev)$wim_path
                  fi
                fi
              fi
            }}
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
         Secure Boot must be off in the PC BIOS.\r\n"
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
pub const EFI_BOOT_FILES: [&str; 4] = [
    "EFI\\Boot\\bootx64.efi",
    "EFI\\Boot\\grubx64.efi",
    "EFI\\Boot\\mmx64.efi",
    "EFI\\Boot\\bootia32.efi",
];

// ============================================================================
// Update check (GitHub latest release)
// ============================================================================

pub const GITHUB_URL: &str = "https://github.com/kiaashkan/Bootra";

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
         copy onto it yourself. Secure Boot must be off in the PC BIOS.\n\n\
         Project and updates: {GITHUB_URL}\n\
         Built by KiA Ashkan, with the help of Muse.\n\n\
         Bundled open-source components (written to the USB boot partition):\n\
         - GRUB 2.12 (boot menu) - GNU GPL v3 or later\n\
         - wimboot 2.9.0 with EFI LoadFile2 initrd patch (boots boot.wim) - GNU GPL v2\n\
         - shim 16.1 + MokManager (Secure Boot chain) - BSD 2-Clause\n\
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
