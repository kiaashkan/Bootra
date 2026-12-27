//! Windows engine: prepares a copy-ISO USB drive.
//!
//! - PowerShell Storage cmdlets run from a static embedded helper script;
//!   parameters pass through environment variables only.
//! - Partitioning reuses the v0.3.2 Clear-Disk/Initialize-Disk polling fix.
//! - Legacy boot writes GRUB boot.img/core.img into the post-MBR/GPT gap
//!   of the identity-verified USB disk only, preserving the partition
//!   table. It runs while no formatted volume exists (prepare: partitions
//!   created without letters, before formatting) or while no drive letter
//!   is assigned (update), so no volume lock/dismount is ever attempted:
//!   locking failed with Windows error 5 on real hardware in v0.4.0 and
//!   again in v0.4.3. Sector 0 and the gap lie outside every volume's
//!   extents, so the raw disk-handle write needs no lock (Microsoft
//!   WriteFile documentation).

use crate::*;

pub type LogFn = std::sync::Arc<dyn Fn(&str) + Send + Sync>;
/// Real Single Write progress, 0..=100 (100 only after verify).
pub type ProgressFn = std::sync::Arc<dyn Fn(u32, u32) + Send + Sync>;
pub type Log<'a> = &'a LogFn;

#[cfg(not(windows))]
mod imp {
    use super::*;
    fn unsupported<T>() -> Result<T, String> {
        Err("This app only runs on Windows".into())
    }
    pub fn list_usb_disks(_log: Log) -> Result<Vec<DiskInfo>, String> {
        unsupported()
    }
    pub fn device_status(_snapshot: &DiskSnapshot) -> String {
        "Bootra on device: -".into()
    }
    pub fn probe_bootra(_snapshot: &DiskSnapshot) -> BootraProbe {
        BootraProbe::Unavailable
    }
    pub fn prepare(_s: &DiskSnapshot, _set: &Settings, _log: Log) -> Result<(), String> {
        unsupported()
    }
    pub fn prepare_single(_s: &DiskSnapshot, _set: &Settings, _iso: &str, _log: Log, _progress: &ProgressFn, _cancel: &CancelFlag) -> Result<(), String> {
        unsupported()
    }
    pub fn update_boot_files(_s: &DiskSnapshot, _set: &Settings, _log: Log) -> Result<(), String> {
        unsupported()
    }
    pub fn relaunch_self() {}
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// The ONLY way this engine starts a child process. Bootra is a
    /// GUI-subsystem app with no console, so a console child
    /// (powershell.exe, bcdedit.exe) started plainly gets a brand
    /// new visible console window - v0.6.1/v0.6.2 flashed ~16 cmd
    /// windows in a row during Update, one per bcdedit call that
    /// lacked the flag the PowerShell path already had.
    /// CREATE_NO_WINDOW + null stdin keeps every child invisible
    /// in Prepare, Update and refresh/list alike. Elevation is
    /// unaffected: the UAC prompt comes from the manifest
    /// (requireAdministrator) at Bootra startup, not from children.
    fn hidden_command(program: &Path) -> Command {
        let mut cmd = Command::new(program);
        cmd.stdin(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        // Bootra is elevated, so children never inherit its
        // environment (v0.7.6): a crafted PSModulePath/PATH/TEMP
        // in the launching environment must not steer the
        // elevated powershell.exe/bcdedit.exe/icacls.exe. Clear
        // everything, then apply the fixed allowlist derived
        // from the real system directory, and run from there so
        // the working directory cannot plant DLLs either. If the
        // system directory cannot be determined the child still
        // gets an empty environment (callers that need a system
        // tool already fail closed before spawning).
        cmd.env_clear();
        if let Some(sysdir) = raw::system_directory() {
            for (key, value) in child_env(&sysdir.to_string_lossy()) {
                cmd.env(key, value);
            }
            cmd.current_dir(&sysdir);
        }
        // PowerShell/Storage expect a user profile in the
        // environment; supply the real one from the process
        // token (never inherited, so it cannot be crafted).
        if let Some(profile) = raw::user_profile_directory() {
            cmd.env("USERPROFILE", &profile);
            cmd.env("APPDATA", format!("{profile}\\AppData\\Roaming"));
            cmd.env("LOCALAPPDATA", format!("{profile}\\AppData\\Local"));
            if profile.len() >= 2 && profile.as_bytes()[1] == b':' {
                cmd.env("HOMEDRIVE", &profile[..2]);
                cmd.env("HOMEPATH", &profile[2..]);
            }
        }
        cmd
    }

    /// Relaunch Bootra itself after a self-update swap, through
    /// the same hidden spawn path as every other child.
    pub fn relaunch_self() {
        if let Ok(exe) = std::env::current_exe() {
            let _ = hidden_command(&exe).arg("--bootra-updated").spawn();
        }
    }

    // Embedded boot components (see README for sources and licenses).
    const SHIM_X64: &[u8] = include_bytes!("../assets/shimx64.efi");
    const MM_X64: &[u8] = include_bytes!("../assets/mmx64.efi");
    const BOOTRA_CER: &[u8] = include_bytes!("../assets/bootra.cer");
    const GRUB_X64: &[u8] = include_bytes!("../assets/grubx64.efi");
    const GRUB_IA32: &[u8] = include_bytes!("../assets/grubia32.efi");
    const GRUB_BOOT_IMG: &[u8] = include_bytes!("../assets/boot.img");
    const GRUB_CORE_IMG: &[u8] = include_bytes!("../assets/core.img");
    const WIMBOOT: &[u8] = include_bytes!("../assets/wimboot");
    const WIMBOOT_I386: &[u8] = include_bytes!("../assets/wimboot.i386");
    const MOUNT_64: &[u8] = include_bytes!("../assets/BootraMount64.exe");
    const MOUNT_32: &[u8] = include_bytes!("../assets/BootraMount32.exe");
    // No ImDisk files here (v0.7.6): the WinPE helper embeds its
    // own copies and installs only those, so no kernel driver is
    // ever copied from the writable USB partitions.
    // Same logo icon as the exe/window icon; written to the data
    // partition root so Explorer shows it as the drive icon.
    const BOOTRA_ICO: &[u8] = include_bytes!("../assets/bootra.ico");

    fn log_line(log: Log, message: &str) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let tod = secs % 86_400;
        log.as_ref()(&format!(
            "[{:02}:{:02}:{:02}] {}",
            tod / 3600,
            (tod % 3600) / 60,
            tod % 60,
            message
        ));
    }

    const PS_HELPER: &str = r#"
param([Parameter(Mandatory)][string]$Mode)
$ErrorActionPreference = 'Stop'
# Storage cmdlets only. NO Microsoft.PowerShell.Utility (or
# any other module) cmdlet is used anywhere below: on a real
# machine Utility cmdlets were not recognized mid-Write even
# after explicit import (2026-12-26, twice), leaving the drive
# partitioned but unformatted. JSON is built by hand, sleeping
# and timestamps use .NET, output uses [Console]. The one
# remaining module, Storage, is imported explicitly by
# absolute path under $PSHOME (no autoloading, no planted
# module shadowing), and Rust runs a Preflight mode verifying
# every Storage cmdlet resolves BEFORE any destructive step.
$env:PSModulePath = [System.IO.Path]::Combine($PSHOME, 'Modules')
$bootraManifest = [System.IO.Path]::Combine($PSHOME, 'Modules', 'Storage', 'Storage.psd1')
if ([System.IO.File]::Exists($bootraManifest)) {
    Import-Module $bootraManifest -ErrorAction Stop
} else {
    Import-Module Storage -ErrorAction Stop
}
function Json-Escape {
    param([string]$Text)
    if ($null -eq $Text) { return '' }
    $sb = [System.Text.StringBuilder]::new()
    foreach ($ch in $Text.ToCharArray()) {
        if ($ch -eq '"') { $null = $sb.Append('\"') }
        elseif ($ch -eq '\') { $null = $sb.Append('\\') }
        elseif ([int]$ch -lt 32) { $null = $sb.AppendFormat('\u{0:x4}', [int]$ch) }
        else { $null = $sb.Append($ch) }
    }
    return $sb.ToString()
}
function Disk-Json {
    param($Disk)
    $boot = if ($Disk.IsBoot) { 'true' } else { 'false' }
    $sys = if ($Disk.IsSystem) { 'true' } else { 'false' }
    return ('{"Number":' + [int64]$Disk.Number +
        ',"UniqueId":"' + (Json-Escape "$($Disk.UniqueId)") +
        '","SerialNumber":"' + (Json-Escape "$($Disk.SerialNumber)") +
        '","Size":' + [int64]$Disk.Size +
        ',"BusType":"' + (Json-Escape "$($Disk.BusType)") +
        '","FriendlyName":"' + (Json-Escape "$($Disk.FriendlyName)") +
        '","IsBoot":' + $boot + ',"IsSystem":' + $sys +
        ',"PartitionStyle":"' + (Json-Escape "$($Disk.PartitionStyle)") + '"}')
}
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8
function Get-SafeUsbDisk {
    param([int]$DiskNumber)
    $d = Storage\Get-Disk -Number $DiskNumber
    if ($d.BusType -ne 'USB' -or $d.IsBoot -or $d.IsSystem) {
        throw "Refusing to touch a non-USB or system disk"
    }
    # When Rust passes the selected disk identity, re-verify it here,
    # inside the same process that is about to modify the disk, so a
    # swapped/reassigned disk number cannot redirect the operation.
    if ($env:BOOTRA_EXPECT_SIZE) {
        $uidOk = $false; $serOk = $false
        if ($env:BOOTRA_EXPECT_UNIQUE_ID) {
            $uidOk = ("$($d.UniqueId)".Trim() -ceq $env:BOOTRA_EXPECT_UNIQUE_ID.Trim())
            if (-not $uidOk) { throw "Refusing to touch disk: UniqueId does not match the selected drive" }
        }
        if ($env:BOOTRA_EXPECT_SERIAL) {
            # Native listing and PowerShell report serials with
            # different spacing/case; compare canonical forms.
            $norm = { param($s) ("$s" -replace '\s','').ToUpperInvariant() }
            $serOk = ((& $norm $d.SerialNumber) -ceq (& $norm $env:BOOTRA_EXPECT_SERIAL))
            if (-not $serOk) { throw "Refusing to touch disk: serial number does not match the selected drive" }
        }
        if (-not $uidOk -and -not $serOk) {
            throw "Refusing to touch disk: unique identity cannot be confirmed"
        }
        if ([int64]$d.Size -ne [int64]$env:BOOTRA_EXPECT_SIZE) {
            throw "Refusing to touch disk: size does not match the selected drive"
        }
    }
    return $d
}
switch ($Mode) {
    'ListDisks' {
        $items = @()
        foreach ($d in @(Storage\Get-Disk)) {
            if ("$($d.BusType)" -eq 'USB') { $items += (Disk-Json $d) }
        }
        [Console]::WriteLine('[' + ($items -join ',') + ']')
    }
    'GetDisk' {
        $disk = Storage\Get-Disk -Number ([int]$env:BOOTRA_DISK_NUMBER)
        [Console]::WriteLine((Disk-Json $disk))
    }
    'PartitionDisk' {
        $number = [int]$env:BOOTRA_DISK_NUMBER
        $requestedStyle = $env:BOOTRA_PARTITION_STYLE
        function Ensure-DiskOnlineWritable {
            param([int]$DiskNumber, $Disk)
            $changed = $false
            try {
                if ($Disk.IsOffline) {
                    $null = Storage\Set-Disk -Number $DiskNumber -IsOffline $false
                    $changed = $true
                }
                if ($Disk.IsReadOnly) {
                    $null = Storage\Set-Disk -Number $DiskNumber -IsReadOnly $false
                    $changed = $true
                }
            } catch {
                throw "USB drive is offline or read-only and could not be made writable: $($_.Exception.Message)"
            }
            if ($changed) {
                $again = Get-SafeUsbDisk -DiskNumber $DiskNumber
                if ($again.IsOffline -or $again.IsReadOnly) {
                    throw "USB drive is still offline or read-only after trying to make it writable"
                }
                return $again
            }
            return $Disk
        }
        function Get-DiskPartitionCount {
            param([int]$DiskNumber)
            try {
                $parts = @(Storage\Get-Partition -DiskNumber $DiskNumber -ErrorAction Stop)
                return $parts.Count
            } catch {
                # Only "no partitions exist" means zero; any other error
                # must not be mistaken for an empty disk.
                if ($_.CategoryInfo.Category -eq 'ObjectNotFound') { return 0 }
                throw
            }
        }
        # Storage\Clear-Disk -> Storage\Initialize-Disk race: right after clearing, the disk
        # may not report RAW yet (Storage\Initialize-Disk then fails with StorageWMI
        # 41001), and some Windows builds keep the old partition style with
        # no partitions. Poll until RAW, accept a stable requested style
        # with zero partitions, and retry Storage\Clear-Disk once before failing.
        $initialized = $false
        $lastStyle = 'unknown'
        $lastPartitionCount = 'unknown'
        for ($attempt = 1; $attempt -le 2 -and -not $initialized; $attempt++) {
            $disk = Ensure-DiskOnlineWritable -DiskNumber $number -Disk (Get-SafeUsbDisk -DiskNumber $number)
            $null = Storage\Clear-Disk -Number $number -RemoveData -RemoveOEM -Confirm:$false
            $deadline = [System.DateTime]::Now.AddSeconds(30)
            $stablePolls = 0
            while ([System.DateTime]::Now -lt $deadline -and -not $initialized) {
                try {
                    $disk = Ensure-DiskOnlineWritable -DiskNumber $number -Disk (Get-SafeUsbDisk -DiskNumber $number)
                } catch {
                    if ($_.Exception.Message -like 'Refusing to touch*' -or
                        $_.Exception.Message -like 'USB drive is offline*') {
                        throw
                    }
                    # Disk may briefly disappear or not be ready after clearing.
                    [System.Threading.Thread]::Sleep(500)
                    continue
                }
                $lastStyle = "$($disk.PartitionStyle)"
                $lastPartitionCount = Get-DiskPartitionCount -DiskNumber $number
                if ($lastStyle -eq 'RAW' -and $lastPartitionCount -eq 0) {
                    try {
                        $null = Storage\Initialize-Disk -Number $number -PartitionStyle $requestedStyle
                        $initialized = $true
                    } catch {
                        $initError = $_.Exception.Message
                        $acceptable = $false
                        try {
                            $recheck = Get-SafeUsbDisk -DiskNumber $number
                            $acceptable = ("$($recheck.PartitionStyle)" -eq $requestedStyle -and
                                (Get-DiskPartitionCount -DiskNumber $number) -eq 0)
                        } catch {
                            if ($_.Exception.Message -like 'Refusing to touch*') { throw }
                        }
                        if ($acceptable) {
                            $initialized = $true
                        } elseif ($attempt -lt 2) {
                            break
                        } else {
                            throw "Storage\Initialize-Disk failed: $initError"
                        }
                    }
                } elseif ($lastStyle -eq $requestedStyle -and $lastPartitionCount -eq 0) {
                    # Style kept after clearing: accept only once it is stable
                    # across several polls with no partitions remaining.
                    $stablePolls++
                    if ($stablePolls -ge 6) {
                        $initialized = $true
                    }
                } else {
                    $stablePolls = 0
                }
                if (-not $initialized) {
                    [System.Threading.Thread]::Sleep(500)
                }
            }
        }
        if (-not $initialized) {
            throw "USB drive could not be prepared for formatting: after clearing, partition style is '$lastStyle' with $lastPartitionCount partition(s) remaining (expected RAW, or '$requestedStyle' with no partitions). Unplug and reconnect the drive, then try again."
        }
        $disk = Ensure-DiskOnlineWritable -DiskNumber $number -Disk (Get-SafeUsbDisk -DiskNumber $number)
        if ($env:BOOTRA_LAYOUT -eq 'Single') {
            # Single mode: ONE partition for the whole drive,
            # created once, formatted once (next step). No boot
            # partition, no mirror. Offset 1 MiB like Multi.
            $diskSize = [int64]$disk.Size
            $partSize = $diskSize - 2097152
            $partSize = $partSize - ($partSize % 1048576)
            if ($partSize -lt (512MB)) { throw "USB drive is too small for the Single layout" }
            $part = Storage\New-Partition -DiskNumber $number -Offset 1048576 -Size $partSize
            if ($env:BOOTRA_PARTITION_STYLE -eq 'MBR') {
                $null = Storage\Set-Partition -DiskNumber $number -PartitionNumber $part.PartitionNumber -IsActive $true
                try { $null = Storage\Set-Partition -DiskNumber $number -PartitionNumber $part.PartitionNumber -MbrType FAT32 } catch { }
            }
            $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $part.PartitionNumber
            $letter = "$($part.DriveLetter)"
            if ($letter -match '^[A-Za-z]$') {
                $null = Storage\Remove-PartitionAccessPath -DiskNumber $number -PartitionNumber $part.PartitionNumber -AccessPath "$letter`:\"
                $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $part.PartitionNumber
                if ("$($part.DriveLetter)" -match '^[A-Za-z]$') {
                    throw "Drive letter $($part.DriveLetter): could not be removed from the new partition"
                }
            }
            [Console]::WriteLine('{"Partition":' + [int64]$part.PartitionNumber + ',"Offset":' + [int64]$part.Offset + ',"Size":' + [int64]$part.Size + '}')
            return
        }
        # Create both partitions WITHOUT drive letters and do not format
        # yet: the legacy boot code is written next, while no formatted
        # volume exists on the drive, so no volume lock is needed.
        # DATA partition FIRST (v0.6.1): Windows 7 mounts only the
        # first partition of removable USB media, so the ISO
        # partition must be first or Windows 7 Setup can never see
        # it. The boot/ESP partition is second (UEFI firmware and
        # GRUB find it there, as in Ventoy's layout). The data
        # partition starts at exactly 1 MiB, leaving the post-MBR/GPT
        # gap for the GRUB core image; offsets are read back and
        # checked in Rust before the raw write.
        $bootMB = [int64]$env:BOOTRA_BOOT_MB
        $diskSize = [int64]$disk.Size
        # Reserve 1 MiB head gap + boot partition + 1 MiB tail margin
        # (GPT backup structures), align data size down to 1 MiB.
        $dataSize = $diskSize - 1048576 - ($bootMB * 1MB) - 1048576
        $dataSize = $dataSize - ($dataSize % 1048576)
        if ($dataSize -lt (512MB)) { throw "USB drive is too small for the Bootra layout" }
        $dataPart = Storage\New-Partition -DiskNumber $number -Offset 1048576 -Size $dataSize
        if ($env:BOOTRA_PARTITION_STYLE -eq 'GPT') {
            # Real ESP partition type (as Ventoy/Rufus create): some
            # UEFI firmware only offers the fallback loader on an
            # ESP-typed partition, not on a basic-data FAT32 one.
            $bootPart = Storage\New-Partition -DiskNumber $number -Size ($bootMB * 1MB) -GptType '{c12a7328-f81f-11d2-ba4b-00a0c93ec93b}'
        } else {
            $bootPart = Storage\New-Partition -DiskNumber $number -Size ($bootMB * 1MB)
        }
        if ($env:BOOTRA_PARTITION_STYLE -eq 'MBR') {
            $null = Storage\Set-Partition -DiskNumber $number -PartitionNumber $bootPart.PartitionNumber -IsActive $true
        }
        # Windows must not have auto-assigned letters; remove any it did
        # and verify both partitions are letterless before returning.
        foreach ($created in @($bootPart, $dataPart)) {
            $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $created.PartitionNumber
            $letter = "$($part.DriveLetter)"
            if ($letter -match '^[A-Za-z]$') {
                $null = Storage\Remove-PartitionAccessPath -DiskNumber $number -PartitionNumber $part.PartitionNumber -AccessPath "$letter`:\"
                $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $created.PartitionNumber
                if ("$($part.DriveLetter)" -match '^[A-Za-z]$') {
                    throw "Drive letter $($part.DriveLetter): could not be removed from new partition $($part.PartitionNumber)"
                }
            }
        }
        $bootPart = Storage\Get-Partition -DiskNumber $number -PartitionNumber $bootPart.PartitionNumber
        $dataPart = Storage\Get-Partition -DiskNumber $number -PartitionNumber $dataPart.PartitionNumber
        [Console]::WriteLine('{"BootPartition":' + [int64]$bootPart.PartitionNumber + ',"DataPartition":' + [int64]$dataPart.PartitionNumber + ',"BootOffset":' + [int64]$bootPart.Offset + ',"DataOffset":' + [int64]$dataPart.Offset + '}')
    }
    'FormatPartitions' {
        # Format the two letterless partitions created by PartitionDisk
        # (after the legacy boot code was written), then assign letters.
        # Storage\the Storage format cmdlet formats a new volume on an existing
        # partition without needing a drive letter (Microsoft docs; the
        # Windows To Go procedure uses exactly this order).
        $number = [int]$env:BOOTRA_DISK_NUMBER
        $null = Get-SafeUsbDisk -DiskNumber $number
        if ($env:BOOTRA_LAYOUT -eq 'Single') {
            # Format the one Single partition FAT32, once, and
            # give it a letter: the one visible drive in Explorer.
            $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber ([int]$env:BOOTRA_PARTITION)
            $null = Storage\Format-Volume -Partition $part -FileSystem FAT32 -NewFileSystemLabel $env:BOOTRA_DATA_LABEL -Confirm:$false
            $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber ([int]$env:BOOTRA_PARTITION)
            $letter = "$($part.DriveLetter)"
            if ($letter -notmatch '^[A-Za-z]$') {
                $null = Storage\Add-PartitionAccessPath -DiskNumber $number -PartitionNumber $part.PartitionNumber -AssignDriveLetter
                $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $part.PartitionNumber
                $letter = "$($part.DriveLetter)"
            }
            if ($letter -notmatch '^[A-Za-z]$') { throw "Could not assign a drive letter to the Single partition" }
            [Console]::WriteLine('{"Letter":"' + $letter + '"}')
            return
        }
        $bootPart = Storage\Get-Partition -DiskNumber $number -PartitionNumber ([int]$env:BOOTRA_BOOT_PARTITION)
        $dataPart = Storage\Get-Partition -DiskNumber $number -PartitionNumber ([int]$env:BOOTRA_DATA_PARTITION)
        # Boot partition is 50 MiB (v0.7.2): pin a 512-byte
        # allocation unit so the FAT32 cluster count stays above
        # the 65525-cluster FAT32 minimum (~100k clusters here).
        $null = Storage\Format-Volume -Partition $bootPart -FileSystem FAT32 -AllocationUnitSize 512 -NewFileSystemLabel $env:BOOTRA_BOOT_LABEL -Confirm:$false
        $null = Storage\Format-Volume -Partition $dataPart -FileSystem NTFS -NewFileSystemLabel $env:BOOTRA_DATA_LABEL -Confirm:$false
        function Get-AssignedLetter {
            param([int]$PartitionNumber)
            $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $PartitionNumber
            $letter = "$($part.DriveLetter)"
            if ($letter -notmatch '^[A-Za-z]$') {
                $null = Storage\Add-PartitionAccessPath -DiskNumber $number -PartitionNumber $PartitionNumber -AssignDriveLetter
                $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $PartitionNumber
                $letter = "$($part.DriveLetter)"
            }
            if ($letter -notmatch '^[A-Za-z]$') {
                throw "Could not assign a drive letter to partition $PartitionNumber"
            }
            return $letter
        }
        $bootLetter = Get-AssignedLetter -PartitionNumber $bootPart.PartitionNumber
        $dataLetter = Get-AssignedLetter -PartitionNumber $dataPart.PartitionNumber
        [Console]::WriteLine('{"BootLetter":"' + $bootLetter + '","DataLetter":"' + $dataLetter + '"}')
    }
    'Partitions' {
        # All partitions, including the hidden letterless boot partition.
        $number = [int]$env:BOOTRA_DISK_NUMBER
        $null = Get-SafeUsbDisk -DiskNumber $number
        $result = @()
        try {
            $parts = @(Storage\Get-Partition -DiskNumber $number -ErrorAction Stop)
        } catch {
            # Blank/RAW disk: no partitions exist yet. Only that error
            # means an empty list; anything else must surface.
            if ($_.CategoryInfo.Category -eq 'ObjectNotFound') { $parts = @() } else { throw }
        }
        foreach ($part in $parts) {
            $volume = $part | Storage\Get-Volume -ErrorAction SilentlyContinue
            $letter = "$($part.DriveLetter)"
            if ($letter -notmatch '^[A-Za-z]$') { $letter = "" }
            $accessPath = ""
            foreach ($ap in @($part.AccessPaths)) {
                if ("$ap" -match '^\\\\\?\\Volume\{[0-9a-fA-F-]+\}\\$') { $accessPath = "$ap"; break }
            }
            $label = if ($volume) { "$($volume.FileSystemLabel)" } else { "" }
            $fs = if ($volume) { "$($volume.FileSystem)" } else { "" }
            $result += ('{"DriveLetter":"' + $letter +
                '","AccessPath":"' + (Json-Escape $accessPath) +
                '","DiskNumber":' + [int64]$part.DiskNumber +
                ',"PartitionNumber":' + [int64]$part.PartitionNumber +
                ',"Label":"' + (Json-Escape $label) +
                '","FileSystem":"' + (Json-Escape $fs) +
                '","Size":' + [int64]$part.Size +
                ',"Offset":' + [int64]$part.Offset + '}')
        }
        [Console]::WriteLine('[' + ($result -join ',') + ']')
    }
    'AssignLetter' {
        # Temporarily give the hidden boot partition a drive letter (update).
        $number = [int]$env:BOOTRA_DISK_NUMBER
        $partition = [int]$env:BOOTRA_PARTITION_NUMBER
        $null = Get-SafeUsbDisk -DiskNumber $number
        $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $partition
        $letter = "$($part.DriveLetter)"
        if ($letter -notmatch '^[A-Za-z]$') {
            $preferred = "$env:BOOTRA_PREFERRED_LETTER"
            $assigned = $false
            if ($preferred -match '^[A-Za-z]$') {
                try {
                    $null = Storage\Add-PartitionAccessPath -DiskNumber $number -PartitionNumber $partition -AccessPath "$preferred`:\" -ErrorAction Stop
                    $assigned = $true
                } catch { $assigned = $false }
            }
            if (-not $assigned) {
                $null = Storage\Add-PartitionAccessPath -DiskNumber $number -PartitionNumber $partition -AssignDriveLetter
            }
            $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $partition
            $letter = "$($part.DriveLetter)"
        }
        if ($letter -notmatch '^[A-Za-z]$') {
            throw "Could not assign a drive letter to partition $partition"
        }
        [Console]::WriteLine($letter)
    }
    'RemoveLetter' {
        # Hide a partition from Explorer by removing its drive letter.
        $number = [int]$env:BOOTRA_DISK_NUMBER
        $partition = [int]$env:BOOTRA_PARTITION_NUMBER
        $null = Get-SafeUsbDisk -DiskNumber $number
        $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $partition
        # Remove only the drive-letter access path. Folder mount
        # points the user created are theirs and stay untouched.
        foreach ($accessPath in @($part.AccessPaths)) {
            if ("$accessPath" -match '^[A-Za-z]:\\$') {
                $null = Storage\Remove-PartitionAccessPath -DiskNumber $number -PartitionNumber $partition -AccessPath "$accessPath"
            }
        }
        $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $partition
        if ("$($part.DriveLetter)" -match '^[A-Za-z]$') {
            throw "Drive letter $($part.DriveLetter): is still assigned to partition $partition"
        }
        foreach ($accessPath in @($part.AccessPaths)) {
            if ("$accessPath" -match '^[A-Za-z]:\\$') {
                throw "Access path $accessPath is still assigned to partition $partition"
            }
        }
    }
    'SetLabel' {
        # Migrate an old volume label (update); contents are not touched.
        $number = [int]$env:BOOTRA_DISK_NUMBER
        $null = Get-SafeUsbDisk -DiskNumber $number
        $part = Storage\Get-Partition -DriveLetter $env:BOOTRA_LETTER
        if ($part.DiskNumber -ne $number) {
            throw "Drive $($env:BOOTRA_LETTER): does not belong to the selected disk"
        }
        if ($env:BOOTRA_PARTITION_NUMBER -and $part.PartitionNumber -ne [int]$env:BOOTRA_PARTITION_NUMBER) {
            throw "Drive $($env:BOOTRA_LETTER): is not the expected partition"
        }
        $null = Storage\Set-Volume -DriveLetter $env:BOOTRA_LETTER -NewFileSystemLabel $env:BOOTRA_LABEL
        $volume = Storage\Get-Volume -DriveLetter $env:BOOTRA_LETTER
        if ("$($volume.FileSystemLabel)" -ne $env:BOOTRA_LABEL) {
            throw "Volume label did not change to $($env:BOOTRA_LABEL)"
        }
    }
    'MountIso' {
        # Single mode: mount the selected ISO read-only to extract
        # its files. Bootra mounts with -NoDriveLetter so no
        # virtual DVD drive ever appears in Explorer (KiA
        # 2026-12-26); extraction reads via the volume GUID path.
        # Output "<root>|0" when Bootra mounted it (must dismount)
        # or "<root>|1" when the user had it mounted already
        # (reuse as-is, never eject the user's mount).
        $before = Storage\Get-DiskImage -ImagePath $env:BOOTRA_ISO_PATH
        $wasMounted = [bool]$before.Attached
        $img = $before
        if (-not $wasMounted) {
            $img = Storage\Mount-DiskImage -ImagePath $env:BOOTRA_ISO_PATH -NoDriveLetter -PassThru
        }
        try {
            $vol = $img | Storage\Get-Volume
            $letter = "$($vol.DriveLetter)"
            if (-not $wasMounted -and $letter -match '^[A-Za-z]$') {
                throw "Mounted ISO unexpectedly got drive letter $letter"
            }
            if ($wasMounted -and $letter -match '^[A-Za-z]$') {
                $root = $letter + ':\'
            } else {
                $root = "$($vol.UniqueId)"
                if ($root -notmatch '^\\\\\?\\Volume\{[0-9a-fA-F-]+\}\\$') {
                    throw "Mounted ISO has no usable volume path"
                }
            }
        } catch {
            # Never leak a mount Bootra just created.
            if (-not $wasMounted) {
                try { $null = Storage\Dismount-DiskImage -ImagePath $env:BOOTRA_ISO_PATH } catch { }
            }
            throw
        }
        [Console]::WriteLine($root + '|' + $(if ($wasMounted) { '1' } else { '0' }))
    }
    'DismountIso' {
        # Dismount and VERIFY detached; a silent failure here left
        # a virtual DVD drive behind after every Single run
        # (2026-12-26). Retry briefly: Explorer/antivirus may hold
        # the volume for a moment after extraction.
        $lastError = ''
        for ($attempt = 1; $attempt -le 5; $attempt++) {
            try {
                $null = Storage\Dismount-DiskImage -ImagePath $env:BOOTRA_ISO_PATH -ErrorAction Stop
            } catch {
                $lastError = $_.Exception.Message
            }
            $img = Storage\Get-DiskImage -ImagePath $env:BOOTRA_ISO_PATH
            if (-not $img.Attached) {
                [Console]::WriteLine('OK')
                return
            }
            [System.Threading.Thread]::Sleep(500)
        }
        throw "ISO is still mounted after dismount attempts. $lastError"
    }
    'LetterDisk' {
        $part = Storage\Get-Partition -DriveLetter $env:BOOTRA_LETTER
        [Console]::WriteLine("$($part.DiskNumber),$($part.PartitionNumber)")
    }
    'Preflight' {
        # Verify every Storage cmdlet the destructive flows need
        # resolves in THIS environment, before Rust touches the
        # disk. Get-Command is Microsoft.PowerShell.Core (always
        # loaded, no module dependency).
        foreach ($cmdlet in @('Get-Disk','Set-Disk','Get-Partition','Clear-Disk','Initialize-Disk','New-Partition','Set-Partition','Remove-PartitionAccessPath','Add-PartitionAccessPath','Format-Volume','Get-Volume','Set-Volume','Mount-DiskImage','Dismount-DiskImage','Get-DiskImage')) {
            $null = Get-Command "Storage\$cmdlet" -ErrorAction Stop
        }
        [Console]::WriteLine('OK')
    }
    default { throw "Unknown helper mode: $Mode" }
}
"#;

    fn ps_helper(
        mode: &str,
        env: &[(&str, String)],
        description: &str,
        log: Log,
    ) -> Result<String, String> {
        // Unique, create-new helper path: this process is elevated, so a
        // predictable temp name must never be followed/truncated.
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        // Script folder: <Windows>\Temp from the real system
        // directory, never temp_dir() (which follows the
        // inherited TEMP variable - a planted TEMP could point
        // this elevated write at a junction, v0.7.6). Every
        // ancestor must be a real directory, not a reparse
        // point; anything else fails closed.
        let Some(sysdir) = raw::system_directory() else {
            return Err(
                "Windows system directory not found; operation stopped.".into(),
            );
        };
        let temp_dir = sysdir
            .parent()
            .map(|win_root| win_root.join("Temp"))
            .unwrap_or_else(|| sysdir.join("Temp"));
        for ancestor in temp_dir.ancestors() {
            match std::fs::symlink_metadata(ancestor) {
                Ok(meta)
                    if meta.is_dir() && !meta.file_type().is_symlink() => {}
                _ => {
                    return Err(
                        "System temp folder is not a plain directory; operation stopped."
                            .into(),
                    );
                }
            }
            if ancestor.parent().is_none() {
                break;
            }
        }
        let script_path = temp_dir.join(format!(
            "BootraHelper-{}-{}-{}-{}.ps1",
            std::process::id(),
            nanos,
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            mode
        ));
        // This process is elevated, so the helper script must not be
        // swappable between writing and PowerShell reading it. Write
        // it create-new sharing only reads, then hold a read handle
        // with FILE_SHARE_READ open until PowerShell exits: other
        // processes may read it (PowerShell must), but write/delete
        // opens are denied while the handle is held. A write handle
        // held instead would also block PowerShell's own read open
        // (its share mode does not permit our write access), so the
        // held handle is read-only; the brief close/reopen gap is
        // covered by re-reading and comparing the content, and
        // refusing a swapped-in link, before anything is launched.
        const FILE_SHARE_READ: u32 = 0x1;
        let mut script_file = {
            use std::io::{Read as _, Write as _};
            use std::os::windows::fs::OpenOptionsExt as _;
            let write_result = (|| -> Result<(), String> {
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .share_mode(FILE_SHARE_READ)
                    .open(&script_path)
                    .map_err(|e| format!("Cannot write helper script: {e}"))?;
                file.write_all(PS_HELPER.as_bytes())
                    .map_err(|e| format!("Cannot write helper script: {e}"))?;
                file.sync_all()
                    .map_err(|e| format!("Cannot write helper script: {e}"))
            })();
            if let Err(e) = write_result {
                let _ = std::fs::remove_file(&script_path);
                return Err(e);
            }
            let opened = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&script_path);
            let mut file = match opened {
                Ok(file) => file,
                Err(e) => {
                    let _ = std::fs::remove_file(&script_path);
                    return Err(format!("Cannot write helper script: {e}"));
                }
            };
            let is_link = std::fs::symlink_metadata(&script_path)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(true);
            let mut content = Vec::new();
            let intact = !is_link
                && file.read_to_end(&mut content).is_ok()
                && content == PS_HELPER.as_bytes();
            if !intact {
                drop(file);
                let _ = std::fs::remove_file(&script_path);
                return Err(
                    "Helper script changed before it could run; operation stopped.".into(),
                );
            }
            Some(file)
        };
        // Absolute path inside the real system directory (from
        // GetSystemDirectoryW, not an environment variable): never
        // run a powershell.exe planted beside Bootra.exe or found
        // through PATH. Missing means stop, not fall back.
        let ps_path = Some(
            sysdir
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe"),
        );
        let ps_path = match ps_path {
            Some(path) if path.is_file() => path,
            _ => {
                drop(script_file.take());
                let _ = std::fs::remove_file(&script_path);
                return Err(
                    "Windows PowerShell was not found in the system directory; operation stopped."
                        .into(),
                );
            }
        };
        let mut cmd = hidden_command(&ps_path);
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&script_path)
        .arg(mode)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
        for (key, value) in env {
            cmd.env(key, value);
        }
        log_line(log, description);
        // Bounded wait: a wedged cmdlet/device must produce a clear
        // error instead of hanging the app forever mid-operation.
        let timeout_secs: u64 = match mode {
            "PartitionDisk" | "FormatPartitions" => 900,
            "ListDisks" | "GetDisk" | "Partitions" | "LetterDisk" => 120,
            _ => 300,
        };
        let spawned = cmd.spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(e) => {
                drop(script_file.take());
                let _ = std::fs::remove_file(&script_path);
                return Err(format!("Failed to start {description}: {e}"));
            }
        };
        use std::io::Read as _;
        let mut out_pipe = child.stdout.take();
        let mut err_pipe = child.stderr.take();
        let out_thread = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(pipe) = out_pipe.as_mut() {
                let _ = pipe.read_to_end(&mut buf);
            }
            buf
        });
        let err_thread = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(pipe) = err_pipe.as_mut() {
                let _ = pipe.read_to_end(&mut buf);
            }
            buf
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if std::time::Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = out_thread.join();
                        let _ = err_thread.join();
                        drop(script_file.take());
                        let _ = std::fs::remove_file(&script_path);
                        return Err(format!(
                            "Timed out after {timeout_secs} seconds: {description}. The drive state is unknown; unplug and reconnect it, then run Prepare or Update again."
                        ));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Err(e) => {
                    // Never orphan a possibly-still-running elevated
                    // helper: kill and reap it like the timeout path.
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_thread.join();
                    let _ = err_thread.join();
                    drop(script_file.take());
                    let _ = std::fs::remove_file(&script_path);
                    return Err(format!(
                        "Failed: {description}: {e}. The drive state is unknown; unplug and reconnect it, then run Prepare or Update again."
                    ));
                }
            }
        };
        let stdout_bytes = out_thread.join().unwrap_or_default();
        let stderr_bytes = err_thread.join().unwrap_or_default();
        drop(script_file.take());
        let _ = std::fs::remove_file(&script_path);
        let code = status.code().unwrap_or(-1);
        let stdout = String::from_utf8_lossy(&stdout_bytes).into_owned();
        let stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();
        if code != 0 {
            let mut detail = meaningful_error_text(&stderr);
            if detail.is_empty() {
                detail = meaningful_error_text(&stdout);
            }
            if detail.is_empty() {
                detail = "no error output".into();
            }
            return Err(format!(
                "Failed: {description} (exit code {code})\n{detail}"
            ));
        }
        Ok(stdout)
    }

    /// ps_helper with the selected disk identity passed through, so the
    /// helper re-verifies it immediately before modifying the disk.
    fn ps_helper_for_disk(
        snapshot: &DiskSnapshot,
        mode: &str,
        env: &[(&str, String)],
        description: &str,
        log: Log,
    ) -> Result<String, String> {
        let mut full: Vec<(&str, String)> = env.to_vec();
        full.push(("BOOTRA_EXPECT_UNIQUE_ID", snapshot.unique_id.trim().to_string()));
        full.push(("BOOTRA_EXPECT_SERIAL", snapshot.serial_number.trim().to_string()));
        full.push(("BOOTRA_EXPECT_SIZE", snapshot.size.to_string()));
        ps_helper(mode, &full, description, log)
    }

    /// Before ANY destructive step: prove every Storage cmdlet
    /// the flow needs resolves in this environment. Failing
    /// here leaves the disk untouched; failing mid-Write left
    /// unformatted partitions (2026-12-26).
    fn preflight_powershell(log: Log) -> Result<(), String> {
        let out = ps_helper(
            "Preflight",
            &[],
            "Check Windows storage commands before touching the drive",
            log,
        )
        .map_err(|e| {
            format!(
                "Windows storage commands are not available, so nothing was changed on the drive.\n{e}"
            )
        })?;
        if out.trim() != "OK" {
            return Err(
                "Windows storage commands are not available, so nothing was changed on the drive."
                    .into(),
            );
        }
        Ok(())
    }

    fn parse_json(text: &str, what: &str) -> Result<json::Value, String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(json::Value::Arr(Vec::new()));
        }
        json::parse(trimmed).map_err(|e| format!("Cannot parse {what}: {e}"))
    }

    fn json_array(text: &str, what: &str) -> Result<Vec<json::Value>, String> {
        match parse_json(text, what)? {
            json::Value::Arr(items) => Ok(items),
            json::Value::Null => Ok(Vec::new()),
            single => Ok(vec![single]),
        }
    }

    pub fn list_usb_disks(log: Log) -> Result<Vec<DiskInfo>, String> {
        // Native enumeration first: detection must not depend on
        // PowerShell/Storage cmdlets starting correctly (field
        // report 2026-12-26: helper exit 1, no drive listed in
        // either tab, Refresh useless). PowerShell is only a
        // fallback when native finds nothing.
        log_line(log, "List USB disks");
        let native = raw::list_usb_disks_native();
        let reported = if native.is_empty() {
            let out = ps_helper("ListDisks", &[], "List USB disks (fallback)", log)?;
            json_array(&out, "disk list")?
                .iter()
                .map(DiskInfo::from_json)
                .collect::<Vec<_>>()
        } else {
            native
        };
        let mut disks = Vec::new();
        for d in reported {
            let check = disk_listable(&d);
            if check.ok {
                disks.push(d);
            } else {
                // Never drop a reported disk silently: the log must
                // say why a plugged-in flash is not listed.
                log_line(
                    log,
                    &format!(
                        "Not listing disk {} ({}): {}",
                        d.number.map(|n| n.to_string()).unwrap_or_else(|| "?".into()),
                        d.friendly_name,
                        check.reasons.join("; ")
                    ),
                );
            }
        }
        Ok(disks)
    }

    fn get_disk(number: i64, log: Log) -> Result<DiskInfo, String> {
        // Native first: identity re-verification runs before
        // every destructive step and must not depend on
        // PowerShell starting correctly. PowerShell is only a
        // fallback when the native read fails outright.
        if let Some(disk) = raw::disk_info_native(number) {
            return Ok(disk);
        }
        let out = ps_helper(
            "GetDisk",
            &[("BOOTRA_DISK_NUMBER", number.to_string())],
            "Re-read selected disk",
            log,
        )?;
        Ok(DiskInfo::from_json(&parse_json(&out, "disk info")?))
    }

    /// Right before any destructive/raw step: re-read and re-match identity.
    fn assert_disk_identity(snapshot: &DiskSnapshot, log: Log) -> Result<DiskInfo, String> {
        let mut current = get_disk(snapshot.number, log)?;
        // disk_info_native leaves unique_id empty; if the selection
        // snapshot came from PowerShell fallback and carries a UniqueId,
        // re-read through PowerShell instead of falsely failing.
        if !snapshot.unique_id.trim().is_empty() && current.unique_id.trim().is_empty() {
            let out = ps_helper(
                "GetDisk",
                &[("BOOTRA_DISK_NUMBER", snapshot.number.to_string())],
                "Re-read selected disk",
                log,
            )?;
            current = DiskInfo::from_json(&parse_json(&out, "disk info")?);
        }
        let safety = disk_safety(&current);
        if !safety.ok {
            return Err(format!(
                "Selected disk is no longer safe: {}",
                safety.reasons.join("; ")
            ));
        }
        let matched = disk_identity_match(snapshot, &current);
        if !matched.ok {
            return Err(format!(
                "Disk identity does not match your selection; operation stopped: {}",
                matched.reasons.join("; ")
            ));
        }
        Ok(current)
    }

    fn assert_letter_belongs_to_disk(
        letter: &str,
        disk_number: i64,
        partition: Option<i64>,
        log: Log,
    ) -> Result<(), String> {
        let clean = letter.trim_end_matches([':', '\\']);
        if let Some((owner, owner_partition)) = raw::letter_owner_native(clean) {
            if owner != disk_number {
                return Err(format!(
                    "Drive {clean}: does not belong to the selected disk; operation stopped"
                ));
            }
            if let Some(expected) = partition {
                if owner_partition != expected {
                    return Err(format!(
                        "Drive {clean}: is partition {owner_partition}, not the expected partition {expected}; operation stopped"
                    ));
                }
            }
            return Ok(());
        }
        let out = ps_helper(
            "LetterDisk",
            &[("BOOTRA_LETTER", clean.to_string())],
            "Verify drive letter belongs to selected disk",
            log,
        )?;
        let mut fields = out.trim().split(',');
        let owner: i64 = fields
            .next()
            .unwrap_or("")
            .trim()
            .parse()
            .map_err(|_| "Cannot verify drive letter owner".to_string())?;
        let owner_partition: i64 = fields
            .next()
            .unwrap_or("")
            .trim()
            .parse()
            .map_err(|_| "Cannot verify drive letter owner".to_string())?;
        if owner != disk_number {
            return Err(format!(
                "Drive {clean}: does not belong to the selected disk; operation stopped"
            ));
        }
        if let Some(expected) = partition {
            if owner_partition != expected {
                return Err(format!(
                    "Drive {clean}: is partition {owner_partition}, not the expected partition {expected}; operation stopped"
                ));
            }
        }
        Ok(())
    }

    /// Immediately before a batch of writes/reads through a drive
    /// letter: re-prove disk identity and that the letter still
    /// belongs to the expected partition of that disk, so a letter
    /// reassigned since it was first checked cannot redirect files
    /// onto another drive.
    fn assert_letter_write_ready(
        snapshot: &DiskSnapshot,
        letter: &str,
        partition: i64,
        log: Log,
    ) -> Result<(), String> {
        assert_disk_identity(snapshot, log)?;
        assert_letter_belongs_to_disk(letter, snapshot.number, Some(partition), log)
    }

    struct Letters {
        boot: String,
        data: String,
        boot_partition: i64,
        data_partition: i64,
    }

    /// Result of partitioning: both partitions exist, letterless and
    /// unformatted, so the legacy boot code can be written raw before
    /// any filesystem is mounted.
    struct Partitioned {
        boot_partition: i64,
        data_partition: i64,
        first_offset_bytes: u64,
    }

    /// Assigns a drive letter to one partition of the verified disk and
    /// re-proves the letter belongs to this disk. Single attempt;
    /// failure is a clear error, no retries.
    fn assign_letter(
        snapshot: &DiskSnapshot,
        partition: i64,
        description: &str,
        log: Log,
    ) -> Result<String, String> {
        assign_letter_preferred(snapshot, partition, "", description, log)
    }

    fn assign_letter_preferred(
        snapshot: &DiskSnapshot,
        partition: i64,
        preferred: &str,
        description: &str,
        log: Log,
    ) -> Result<String, String> {
        assert_disk_identity(snapshot, log)?;
        let out = ps_helper_for_disk(
            snapshot,
            "AssignLetter",
            &[
                ("BOOTRA_DISK_NUMBER", snapshot.number.to_string()),
                ("BOOTRA_PARTITION_NUMBER", partition.to_string()),
                ("BOOTRA_PREFERRED_LETTER", preferred.to_string()),
            ],
            description,
            log,
        )?;
        let letter = out.trim().to_string();
        if letter.len() != 1 || !letter.chars().all(|c| c.is_ascii_alphabetic()) {
            return Err(format!(
                "Could not assign a drive letter to partition {partition}"
            ));
        }
        assert_letter_belongs_to_disk(&letter, snapshot.number, Some(partition), log)?;
        Ok(letter)
    }

    /// Removes one partition's drive letter. Single attempt, fail fast.
    fn remove_letter(
        snapshot: &DiskSnapshot,
        partition: i64,
        description: &str,
        log: Log,
    ) -> Result<(), String> {
        assert_disk_identity(snapshot, log)?;
        ps_helper_for_disk(
            snapshot,
            "RemoveLetter",
            &[
                ("BOOTRA_DISK_NUMBER", snapshot.number.to_string()),
                ("BOOTRA_PARTITION_NUMBER", partition.to_string()),
            ],
            description,
            log,
        )?;
        Ok(())
    }

    /// Hides the boot partition so Explorer shows only the BOOTRA drive.
    fn hide_boot_partition(
        snapshot: &DiskSnapshot,
        partition: i64,
        log: Log,
    ) -> Result<(), String> {
        remove_letter(
            snapshot,
            partition,
            "Hide boot partition (remove its drive letter)",
            log,
        )?;
        log_line(
            log,
            "Boot partition hidden; only the BOOTRA drive is shown in Explorer.",
        );
        Ok(())
    }

    /// The destructive step, part 1: clear/initialize and create both
    /// partitions WITHOUT drive letters and WITHOUT formatting. Identity
    /// is re-verified first; the helper script re-checks USB/non-system
    /// itself before Clear-Disk.
    fn partition_target_disk(
        snapshot: &DiskSnapshot,
        settings: &Settings,
        log: Log,
    ) -> Result<Partitioned, String> {
        let disk = assert_disk_identity(snapshot, log)?;
        log_line(
            log,
            &format!(
                "Formatting USB drive: {} - disk {}",
                disk.friendly_name,
                disk.number.unwrap_or(-1)
            ),
        );
        let out = ps_helper_for_disk(
            snapshot,
            "PartitionDisk",
            &[
                ("BOOTRA_DISK_NUMBER", snapshot.number.to_string()),
                (
                    "BOOTRA_PARTITION_STYLE",
                    settings.partition_style.as_str().into(),
                ),
                ("BOOTRA_BOOT_MB", BOOT_PARTITION_MB.to_string()),
            ],
            "Partition USB drive (no drive letters yet)",
            log,
        )?;
        let value = parse_json(&out, "partition result")?;
        let boot_partition = value.i64_field("BootPartition");
        let data_partition = value.i64_field("DataPartition");
        let boot_offset = value.i64_field("BootOffset");
        let data_offset = value.i64_field("DataOffset");
        if boot_partition <= 0
            || data_partition <= 0
            || boot_partition == data_partition
            || data_offset != 1_048_576
            || boot_offset <= data_offset
            || data_partition >= boot_partition
        {
            return Err(format!(
                "Partitioning reported an unexpected layout (boot partition {boot_partition} at {boot_offset}, data partition {data_partition} at {data_offset}); operation stopped. Run Prepare again."
            ));
        }
        log_line(
            log,
            &format!(
                "Partitions created without drive letters (data partition first at byte {data_offset}, boot partition second at byte {boot_offset})."
            ),
        );
        Ok(Partitioned {
            boot_partition,
            data_partition,
            first_offset_bytes: data_offset as u64,
        })
    }

    /// Part 2, after the legacy boot code is written: format both
    /// partitions and assign drive letters. Identity re-verified first.
    fn format_partitions(
        snapshot: &DiskSnapshot,
        partitioned: &Partitioned,
        log: Log,
    ) -> Result<Letters, String> {
        assert_disk_identity(snapshot, log)?;
        let out = ps_helper_for_disk(
            snapshot,
            "FormatPartitions",
            &[
                ("BOOTRA_DISK_NUMBER", snapshot.number.to_string()),
                (
                    "BOOTRA_BOOT_PARTITION",
                    partitioned.boot_partition.to_string(),
                ),
                (
                    "BOOTRA_DATA_PARTITION",
                    partitioned.data_partition.to_string(),
                ),
                ("BOOTRA_BOOT_LABEL", BOOT_VOLUME_LABEL.into()),
                ("BOOTRA_DATA_LABEL", DATA_VOLUME_LABEL.into()),
            ],
            "Format USB partitions and assign drive letters",
            log,
        )?;
        let value = parse_json(&out, "format result")?;
        let boot = value.str_field("BootLetter");
        let data = value.str_field("DataLetter");
        let valid_letter = |l: &str| l.len() == 1 && l.chars().all(|c| c.is_ascii_alphabetic());
        if !valid_letter(&boot) || !valid_letter(&data) || boot.eq_ignore_ascii_case(&data) {
            return Err(format!(
                "Unexpected drive letters after formatting (boot '{boot}', data '{data}'); operation stopped. Run Prepare again."
            ));
        }
        assert_letter_belongs_to_disk(
            &boot,
            snapshot.number,
            Some(partitioned.boot_partition),
            log,
        )?;
        assert_letter_belongs_to_disk(
            &data,
            snapshot.number,
            Some(partitioned.data_partition),
            log,
        )?;
        log_line(
            log,
            &format!("Boot partition: {boot}: - data partition: {data}:"),
        );
        Ok(Letters {
            boot,
            data,
            boot_partition: partitioned.boot_partition,
            data_partition: partitioned.data_partition,
        })
    }

    fn write_file(path: &Path, bytes: &[u8], log: Log) -> Result<(), String> {
        // Refuse junctions/symlinks anywhere in the target path: an
        // elevated write must never be redirected off the USB drive
        // by a reparse point planted in e.g. the data mirror folder.
        {
            let mut cur = PathBuf::new();
            for comp in path.components() {
                cur.push(comp.as_os_str());
                if let Ok(md) = std::fs::symlink_metadata(&cur) {
                    use std::os::windows::fs::MetadataExt as _;
                    if md.file_attributes() & 0x400 != 0 {
                        return Err(format!(
                            "Refusing to write through a junction or symlink: {}",
                            cur.display()
                        ));
                    }
                }
            }
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
        }
        // Write to a temp name on the same volume, flush, then rename
        // over the target: an interruption never truncates the old file.
        // Unique temp name + create_new: a pre-planted symlink or
        // stale file at a predictable name can never redirect this
        // elevated write onto another file.
        static TMP_COUNTER: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(0);
        let n = TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = path.with_extension(format!(
            "bootra-tmp-{}-{n}",
            std::process::id()
        ));
        let write_tmp = (|| -> Result<(), String> {
            use std::io::Write as _;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)
                .map_err(|e| format!("Cannot write {}: {e}", tmp.display()))?;
            file.write_all(bytes)
                .map_err(|e| format!("Cannot write {}: {e}", tmp.display()))?;
            file.sync_all()
                .map_err(|e| format!("Cannot flush {}: {e}", tmp.display()))?;
            Ok(())
        })();
        if let Err(e) = write_tmp {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        std::fs::rename(&tmp, path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("Cannot write {}: {e}", path.display())
        })?;
        log_line(log, &format!("Write {}", path.display()));
        Ok(())
    }

    fn rel(root: &Path, relative: &str) -> PathBuf {
        let mut out = root.to_path_buf();
        for part in relative.split('\\') {
            if !part.is_empty() {
                out.push(part);
            }
        }
        out
    }

    /// Writes GRUB/wimboot/helpers to the BOOT partition, and mirrors
    /// the bootra\ set (grub.cfg, wimboot, helpers, grubenv) into a
    /// hidden bootra\ folder on the DATA partition (v0.7.3). Why:
    /// the boot partition sits at the END of the disk (data first,
    /// for Windows 7), and some BIOSes (HP mini PCs, same failure
    /// with Ventoy) cannot read that far in Legacy mode - GRUB's
    /// embedded config hung searching for grub.cfg there, black
    /// screen with a blinking cursor. GRUB searches partitions in
    /// order, so it now finds the data-partition copy first (start
    /// of disk, always readable) and Legacy never touches the last
    /// partition. UEFI still loads shim/GRUB from the ESP, then
    /// likewise uses the data copy. Copied ISOs and user files are
    /// never written; only Bootra's own hidden folder is.
    /// Settings are applied by
    /// regenerating grub.cfg (menu timeout) and Bootra.ini (Win11
    /// bypass). Legacy-only removes the UEFI boot files so the boot
    /// mode change really takes effect.
    fn write_boot_partition_files(
        boot_letter: &str,
        data_letter: &str,
        settings: &Settings,
        cfg_override: Option<&str>,
        log: Log,
    ) -> Result<(), String> {
        let boot_root = PathBuf::from(format!("{boot_letter}:\\"));
        let data_root = PathBuf::from(format!("{data_letter}:\\"));
        if settings.boot_mode != BootMode::Legacy {
            if settings.secure_boot {
                // Secure Boot chain: Microsoft-signed shim as the
                // fallback loader, chainloading our signed GRUB;
                // MokManager (vendor-signed) enrolls the public
                // Bootra cert once per PC. Cert goes on the boot
                // partition and the data root, where MokManager's
                // "Enroll key from disk" finds it easily.
                write_file(&rel(&boot_root, "EFI\\Boot\\bootx64.efi"), SHIM_X64, log)?;
                write_file(&rel(&boot_root, "EFI\\Boot\\grubx64.efi"), GRUB_X64, log)?;
                write_file(&rel(&boot_root, "EFI\\Boot\\mmx64.efi"), MM_X64, log)?;
                write_file(&rel(&boot_root, "EFI\\Boot\\bootra.cer"), BOOTRA_CER, log)?;
                // UEFI/MokManager normally reads only FAT32, not NTFS,
                // so the enrollment cert must live on BOOTRABOOT root.
                write_file(&rel(&boot_root, MOK_CERT_NAME), BOOTRA_CER, log)?;
                write_file(&rel(&data_root, MOK_CERT_NAME), BOOTRA_CER, log)?;
            } else {
                // Direct GRUB, no shim: Secure Boot must be off.
                write_file(&rel(&boot_root, "EFI\\Boot\\bootx64.efi"), GRUB_X64, log)?;
                write_file(&rel(&boot_root, "EFI\\Boot\\grubx64.efi"), GRUB_X64, log)?;
                for stale in ["EFI\\Boot\\mmx64.efi", "EFI\\Boot\\bootra.cer", MOK_CERT_NAME] {
                    let path = rel(&boot_root, stale);
                    if path.is_file() {
                        std::fs::remove_file(&path)
                            .map_err(|e| format!("Cannot remove {}: {e}", path.display()))?;
                    }
                }
                let cert = rel(&data_root, MOK_CERT_NAME);
                if cert.is_file() {
                    std::fs::remove_file(&cert)
                        .map_err(|e| format!("Cannot remove {}: {e}", cert.display()))?;
                }
            }
            write_file(&rel(&boot_root, "EFI\\Boot\\bootia32.efi"), GRUB_IA32, log)?;
        }
        for root in [&boot_root, &data_root] {
            write_file(
                &rel(root, "boot\\grub\\grubenv"),
                &grubenv_content(),
                log,
            )?;
            write_file(&rel(root, "bootra\\wimboot"), WIMBOOT, log)?;
            write_file(&rel(root, "bootra\\wimboot.i386"), WIMBOOT_I386, log)?;
            write_file(
                &rel(root, "bootra\\winpeshl.ini"),
                winpeshl_ini_content().as_bytes(),
                log,
            )?;
            write_file(
                &rel(root, "bootra\\Bootra.ini"),
                start_config_content(settings).as_bytes(),
                log,
            )?;
            // Older versions started WinPE with a cmd script (visible
            // console); remove it so an update leaves no trace of it.
            let stale_cmd = rel(root, "bootra\\BootraStart.cmd");
            if stale_cmd.is_file() {
                std::fs::remove_file(&stale_cmd)
                    .map_err(|e| format!("Cannot remove {}: {e}", stale_cmd.display()))?;
                log_line(log, "Remove bootra\\BootraStart.cmd (old startup script)");
            }
            write_file(&rel(root, "bootra\\BootraMount64.exe"), MOUNT_64, log)?;
            write_file(&rel(root, "bootra\\BootraMount32.exe"), MOUNT_32, log)?;
            // ImDisk driver/program copies are no longer written
            // to the USB (v0.7.6: BootraMount installs only its
            // embedded copies); remove stale ones an older
            // version left on either partition.
            for stale in [
                "bootra\\imdisk64.sys",
                "bootra\\imdisk32.sys",
                "bootra\\imdisk64.exe",
                "bootra\\imdisk32.exe",
                "bootra\\imdisk64.cpl",
                "bootra\\imdisk32.cpl",
            ] {
                let path = rel(root, stale);
                if path.is_file() {
                    std::fs::remove_file(&path)
                        .map_err(|e| format!("Cannot remove {}: {e}", path.display()))?;
                    log_line(log, &format!("Remove {stale} (embedded in helper since v0.7.6)"));
                }
            }
            write_file(
                &rel(root, "bootra\\LICENSES.txt"),
                licenses_text().as_bytes(),
                log,
            )?;
            write_win7_bcd(root, log);
            // grub.cfg last: it is what applies the new settings, so write
            // it only after every file it references is in place.
            if cfg_override.is_some() {
                write_file(
                    &rel(root, "bootra\\BootraSingle.env"),
                    b"single=1\n",
                    log,
                )?;
            }
            write_file(
                &rel(root, "bootra\\grub.cfg"),
                cfg_override
                    .map(|c| c.as_bytes().to_vec())
                    .unwrap_or_else(|| grub_cfg_content(settings).into_bytes())
                    .as_slice(),
                log,
            )?;
        }
        // Keep the data-partition mirror out of the user's way:
        // hidden+system folders, like the drive-icon files.
        // NOTE: the ACL lock is deliberately NOT applied here.
        // Locking before verification made the verify read of
        // bootra\grub.cfg fail on real Windows (reported
        // "missing or incomplete" right after a successful
        // write). Callers lock via lock_data_mirror() only
        // after verification has read the mirror back.
        for folder in ["bootra", "boot"] {
            let path = data_root.join(folder);
            if path.is_dir() {
                set_file_attributes(&path, 0x2 | 0x4)?;
            }
        }
        if settings.boot_mode == BootMode::Legacy {
            // Remove UEFI files only after the replacement set is written.
            for relative in EFI_BOOT_FILES {
                let path = rel(&boot_root, relative);
                if path.is_file() {
                    std::fs::remove_file(&path)
                        .map_err(|e| format!("Cannot remove {}: {e}", path.display()))?;
                    log_line(log, &format!("Remove {} (Legacy only)", path.display()));
                }
            }
            for root in [&boot_root, &data_root] {
                let cert = rel(root, MOK_CERT_NAME);
                if cert.is_file() {
                    std::fs::remove_file(&cert)
                        .map_err(|e| format!("Cannot remove {}: {e}", cert.display()))?;
                    log_line(log, &format!("Remove {} (Legacy only)", cert.display()));
                }
            }
        }
        Ok(())
    }


    /// Applies the ACL lock to the data-partition mirror folders.
    /// Must run only AFTER verify_boot_files has read the mirror
    /// back (or immediately after writing when verification is
    /// off): locking first broke the verify read on real
    /// Windows (fix13).
    fn lock_data_mirror(data_letter: &str, log: Log) {
        let data_root = PathBuf::from(format!("{data_letter}:\\"));
        for folder in ["bootra", "boot"] {
            let path = data_root.join(folder);
            if path.is_dir() {
                lock_data_folder(&path, log);
            }
        }
    }

    /// Locks a Bootra folder on the writable NTFS data partition
    /// (v0.7.6): Administrators/SYSTEM full, standard users
    /// read+execute only, no inheritance from the partition root
    /// the user copies ISOs into. Hidden/system attributes alone
    /// never stopped a non-admin process from swapping wimboot,
    /// BootraMount or grub.cfg in the mirror GRUB loads. Runs
    /// icacls.exe from the real system directory through
    /// hidden_command (clean environment). Non-fatal: a failure
    /// is logged as a clear warning and the drive still works,
    /// but the mirror then stays user-writable.
    fn lock_data_folder(path: &Path, log: Log) {
        let Some(sysdir) = raw::system_directory() else {
            log_line(log, "Warning: system directory not found; data-partition Bootra folder not locked.");
            return;
        };
        let icacls = sysdir.join("icacls.exe");
        let result = hidden_command(&icacls)
            .args(icacls_lock_args(&path.to_string_lossy()))
            .output();
        match result {
            Ok(out) if out.status.success() => {
                log_line(log, &format!("Lock {} (administrators only)", path.display()));
            }
            Ok(out) => {
                log_line(log, &format!(
                    "Warning: could not lock {} (icacls exit {}); the folder stays writable by standard users.",
                    path.display(),
                    out.status.code().unwrap_or(-1)
                ));
            }
            Err(e) => {
                log_line(log, &format!(
                    "Warning: could not lock {} ({e}); the folder stays writable by standard users.",
                    path.display()
                ));
            }
        }
    }

    /// Generates bootra\BCD-win7 with the host's own bcdedit.exe: a
    /// WinPE ramdisk BCD with testsigning ON, used only for
    /// Windows 7/Vista-era install media (GRUB heuristic: no
    /// EFI/BOOT/BOOTX64.EFI in the ISO). Windows 7 PE x64 has no
    /// inbox USB 3.0 (xHCI) driver and enforces driver signatures,
    /// so the bundled generic xHCI driver can only load with
    /// testsigning on. No Microsoft file is bundled: the store is
    /// created by the user's own Windows. Failure is logged and
    /// non-fatal (GRUB checks the file exists before using it);
    /// everything else about the drive still works.
    fn write_win7_bcd(boot_root: &Path, log: Log) {
        let dir = rel(boot_root, "bootra");
        let target = dir.join("BCD-win7");
        static BCD_COUNTER: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(0);
        let bn = BCD_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = dir.join(format!("BCD-win7-{}-{bn}.tmp", std::process::id()));
        let Some(sysdir) = raw::system_directory() else {
            log_line(log, "Warning: could not find the Windows system directory; BCD-win7 not generated (Windows 7 USB 3.0 support unavailable).");
            return;
        };
        let bcdedit = sysdir.join("bcdedit.exe");
        let run = |args: &[&str]| -> Result<String, String> {
            let out = hidden_command(&bcdedit)
                .args(args)
                .output()
                .map_err(|e| format!("bcdedit failed to start: {e}"))?;
            if !out.status.success() {
                return Err(format!(
                    "bcdedit {} failed: {}",
                    args.join(" "),
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        };
        let store = tmp.to_string_lossy().into_owned();
        let result = (|| -> Result<(), String> {
            run(&["/createstore", &store])?;
            run(&["/store", &store, "/create", "{bootmgr}", "/d", "Windows Boot Manager"])?;
            run(&["/store", &store, "/create", "{ramdiskoptions}", "/d", "Ramdisk options"])?;
            run(&["/store", &store, "/set", "{ramdiskoptions}", "ramdisksdidevice", "boot"])?;
            run(&["/store", &store, "/set", "{ramdiskoptions}", "ramdisksdipath", "\\boot\\boot.sdi"])?;
            let created = run(&["/store", &store, "/create", "/d", "Windows Setup", "/application", "osloader"])?;
            let guid = created
                .split(|c| c == '{' || c == '}')
                .nth(1)
                .map(|g| format!("{{{g}}}"))
                .filter(|g| g.len() == 38)
                .ok_or_else(|| format!("bcdedit did not return a loader GUID: {created}"))?;
            for (key, value) in [
                ("device", "ramdisk=[boot]\\sources\\boot.wim,{ramdiskoptions}"),
                ("osdevice", "ramdisk=[boot]\\sources\\boot.wim,{ramdiskoptions}"),
                ("path", "\\windows\\system32\\boot\\winload.exe"),
                ("systemroot", "\\windows"),
                ("detecthal", "yes"),
                ("winpe", "yes"),
                ("testsigning", "yes"),
            ] {
                run(&["/store", &store, "/set", &guid, key, value])?;
            }
            run(&["/store", &store, "/set", "{bootmgr}", "default", &guid])?;
            run(&["/store", &store, "/set", "{bootmgr}", "displayorder", &guid])?;
            run(&["/store", &store, "/set", "{bootmgr}", "timeout", "5"])?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                match std::fs::rename(&tmp, &target) {
                    Ok(()) => log_line(log, "Write bootra\\BCD-win7 (testsigning BCD for Windows 7 USB 3.0 driver)"),
                    Err(e) => log_line(log, &format!("Warning: could not write BCD-win7: {e} (Windows 7 USB 3.0 support unavailable)")),
                }
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                log_line(log, &format!("Warning: BCD-win7 not generated: {e} (Windows 7 USB 3.0 support unavailable)"));
            }
        }
    }

    /// Sets/clears file attributes via SetFileAttributesW.
    fn set_file_attributes(path: &Path, attrs: u32) -> Result<(), String> {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn SetFileAttributesW(name: *const u16, attrs: u32) -> i32;
        }
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        if unsafe { SetFileAttributesW(wide.as_ptr(), attrs) } == 0 {
            return Err(format!(
                "Cannot set attributes on {}: {}",
                path.display(),
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }

    /// Drive-icon files (bootra.ico + autorun.inf, icon/label only)
    /// at the data root, hidden+system so the drive stays clean and
    /// Explorer shows the Bootra logo as the drive icon. Existing
    /// copies have their attributes cleared first so the atomic
    /// rename-over in write_file cannot fail on a hidden/system
    /// target. Only these two Bootra-owned files are touched.
    fn write_drive_icon_files(data_root: &Path, log: Log) -> Result<(), String> {
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
        const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
        let autorun = autorun_inf_content();
        for (name, bytes) in [
            (DRIVE_ICON_FILE, BOOTRA_ICO),
            (AUTORUN_FILE, autorun.as_bytes()),
        ] {
            let path = data_root.join(name);
            if path.exists() {
                set_file_attributes(&path, FILE_ATTRIBUTE_NORMAL)?;
            }
            write_file(&path, bytes, log)?;
            set_file_attributes(
                &path,
                FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM,
            )?;
        }
        notify_explorer_drive_icon(data_root);
        Ok(())
    }

    /// Tell Explorer the drive icon/label changed so the logo shows
    /// without unplugging the flash .
    /// SHCNE_ASSOCCHANGED refreshes shell icons; SHCNE_DRIVEADD with
    /// the drive root path re-reads that drive's autorun.inf.
    fn notify_explorer_drive_icon(data_root: &Path) {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "shell32")]
        extern "system" {
            fn SHChangeNotify(
                event: i32,
                flags: u32,
                item1: *const std::ffi::c_void,
                item2: *const std::ffi::c_void,
            );
        }
        const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
        const SHCNE_DRIVEADD: i32 = 0x0000_0100;
        const SHCNF_IDLIST: u32 = 0x0000;
        const SHCNF_PATHW: u32 = 0x0005;
        let wide: Vec<u16> = data_root
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            SHChangeNotify(
                SHCNE_DRIVEADD,
                SHCNF_PATHW,
                wide.as_ptr() as *const std::ffi::c_void,
                std::ptr::null(),
            );
            SHChangeNotify(
                SHCNE_ASSOCCHANGED,
                SHCNF_IDLIST,
                std::ptr::null(),
                std::ptr::null(),
            );
        }
    }

    /// Verify counterpart: icon bytes and autorun content exact.
    fn verify_drive_icon_files(data_root: &Path) -> Result<(), String> {
        let icon = std::fs::read(data_root.join(DRIVE_ICON_FILE)).unwrap_or_default();
        if icon.len() != BOOTRA_ICO.len()
            || crate::sha256::sha256(&icon) != crate::sha256::sha256(BOOTRA_ICO)
        {
            return Err(format!(
                "Verification failed: {DRIVE_ICON_FILE} missing or incomplete"
            ));
        }
        let autorun = std::fs::read(data_root.join(AUTORUN_FILE)).unwrap_or_default();
        if autorun != autorun_inf_content().as_bytes() {
            return Err(format!(
                "Verification failed: {AUTORUN_FILE} missing or incomplete"
            ));
        }
        Ok(())
    }

    /// Prepare: marker (with the fixed code), instructions and the
    /// drive-icon files on the data partition.
    fn write_data_partition_files(data_letter: &str, log: Log) -> Result<(), String> {
        let data_root = PathBuf::from(format!("{data_letter}:\\"));
        write_file(
            &data_root.join(DATA_MARKER),
            data_marker_content().as_bytes(),
            log,
        )?;
        write_file(
            &data_root.join("README-Bootra.txt"),
            data_marker_content().as_bytes(),
            log,
        )?;
        write_drive_icon_files(&data_root, log)
    }

    /// Update: rewrites ONLY the marker file (preserving the fixed
    /// code, same constant every drive/version) and the drive-icon
    /// files. Copied ISOs and user files are never touched.
    fn write_marker_file(data_letter: &str, log: Log) -> Result<(), String> {
        let data_root = PathBuf::from(format!("{data_letter}:\\"));
        write_file(
            &data_root.join(DATA_MARKER),
            data_marker_content().as_bytes(),
            log,
        )?;
        write_drive_icon_files(&data_root, log)
    }

    /// Migrates an old volume label to the current one (label only;
    /// contents untouched). Identity and letter ownership are checked
    /// in Rust and again inside the helper.
    fn set_volume_label(
        snapshot: &DiskSnapshot,
        letter: &str,
        partition: i64,
        label: &str,
        log: Log,
    ) -> Result<(), String> {
        assert_disk_identity(snapshot, log)?;
        assert_letter_belongs_to_disk(letter, snapshot.number, Some(partition), log)?;
        ps_helper_for_disk(
            snapshot,
            "SetLabel",
            &[
                ("BOOTRA_DISK_NUMBER", snapshot.number.to_string()),
                ("BOOTRA_LETTER", letter.to_string()),
                ("BOOTRA_PARTITION_NUMBER", partition.to_string()),
                ("BOOTRA_LABEL", label.to_string()),
            ],
            &format!("Set volume label {letter}: to {label}"),
            log,
        )?;
        Ok(())
    }

    // ------------------------------------------------------------------
    // Legacy GRUB MBR/gap write (raw sectors, identity-verified USB only)
    // ------------------------------------------------------------------

    mod raw {
        use crate::DiskInfo;
        use std::ffi::c_void;

        pub type Handle = *mut c_void;
        pub const INVALID: Handle = -1isize as Handle;
        const GENERIC_READ: u32 = 0x8000_0000;
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const FILE_SHARE_READ: u32 = 0x1;
        const FILE_SHARE_WRITE: u32 = 0x2;
        const OPEN_EXISTING: u32 = 3;
        const FILE_FLAG_WRITE_THROUGH: u32 = 0x8000_0000;

        #[link(name = "kernel32")]
        extern "system" {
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
                handle: Handle,
                buffer: *mut u8,
                to_read: u32,
                read: *mut u32,
                overlapped: *mut c_void,
            ) -> i32;
            fn WriteFile(
                handle: Handle,
                buffer: *const u8,
                to_write: u32,
                written: *mut u32,
                overlapped: *mut c_void,
            ) -> i32;
            fn SetFilePointerEx(
                handle: Handle,
                distance: i64,
                new_pos: *mut i64,
                method: u32,
            ) -> i32;
            fn FlushFileBuffers(handle: Handle) -> i32;
            fn CloseHandle(handle: Handle) -> i32;
            fn GetLastError() -> u32;
            fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
            fn GetWindowsDirectoryW(buffer: *mut u16, size: u32) -> u32;
            fn DeviceIoControl(
                handle: Handle,
                code: u32,
                in_buf: *const u8,
                in_len: u32,
                out_buf: *mut u8,
                out_len: u32,
                returned: *mut u32,
                overlapped: *mut c_void,
            ) -> i32;
            fn GetCurrentProcess() -> Handle;
            fn GetDiskFreeSpaceExW(
                dir: *const u16,
                free_available: *mut u64,
                total_bytes: *mut u64,
                total_free: *mut u64,
            ) -> i32;
        }

        #[link(name = "advapi32")]
        extern "system" {
            fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
        }

        #[link(name = "userenv")]
        extern "system" {
            fn GetUserProfileDirectoryW(token: Handle, buffer: *mut u16, size: *mut u32) -> i32;
        }

        /// Real user profile directory from the process token, so
        /// elevated children get USERPROFILE/APPDATA without
        /// inheriting the launching environment.
        pub fn user_profile_directory() -> Option<String> {
            const TOKEN_QUERY: u32 = 0x0008;
            unsafe {
                let mut token: Handle = std::ptr::null_mut();
                if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0
                    || token.is_null()
                {
                    return None;
                }
                let mut buf = vec![0u16; 260];
                let mut len = buf.len() as u32;
                let ok = GetUserProfileDirectoryW(token, buf.as_mut_ptr(), &mut len);
                CloseHandle(token);
                if ok == 0 || len == 0 || len as usize > buf.len() {
                    return None;
                }
                let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
                Some(String::from_utf16_lossy(&buf[..end]))
            }
        }

        /// The real Windows system directory (e.g. C:\\Windows\\System32)
        /// from the OS, never from an environment variable.
        pub fn system_directory() -> Option<std::path::PathBuf> {
            let mut buf = vec![0u16; 260];
            let mut len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
            if len as usize >= buf.len() {
                buf = vec![0u16; len as usize + 1];
                len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
            }
            if len == 0 || len as usize >= buf.len() {
                return None;
            }
            Some(std::path::PathBuf::from(String::from_utf16_lossy(
                &buf[..len as usize],
            )))
        }

        fn wide(s: &str) -> Vec<u16> {
            s.encode_utf16().chain(std::iter::once(0)).collect()
        }

        pub struct RawHandle(pub Handle);
        impl Drop for RawHandle {
            fn drop(&mut self) {
                unsafe { CloseHandle(self.0) };
            }
        }

        fn open(path: &str, write: bool, flags: u32) -> Result<RawHandle, String> {
            let access = if write {
                GENERIC_READ | GENERIC_WRITE
            } else {
                GENERIC_READ
            };
            let handle = unsafe {
                CreateFileW(
                    wide(path).as_ptr(),
                    access,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null_mut(),
                    OPEN_EXISTING,
                    flags,
                    std::ptr::null_mut(),
                )
            };
            if handle == INVALID || handle.is_null() {
                return Err(format!("Cannot open {path} (Windows error {})", unsafe {
                    GetLastError()
                }));
            }
            Ok(RawHandle(handle))
        }

        /// Locked+dismounted volume guard. Windows refuses raw
        /// writes to a mounted volume's sectors (error 5, KiA
        /// fix8 field report) even after the drive letter is
        /// removed - the volume stays mounted. Locking and
        /// dismounting first is the documented way; the handle
        /// stays open for the whole raw write, unlock on drop.
        pub struct VolumeLock {
            handle: RawHandle,
        }
        impl Drop for VolumeLock {
            fn drop(&mut self) {
                const FSCTL_UNLOCK_VOLUME: u32 = 0x0009_001C;
                let mut returned = 0u32;
                unsafe {
                    DeviceIoControl(
                        self.handle.0,
                        FSCTL_UNLOCK_VOLUME,
                        std::ptr::null(),
                        0,
                        std::ptr::null_mut(),
                        0,
                        &mut returned,
                        std::ptr::null_mut(),
                    );
                }
            }
        }

        pub fn lock_and_dismount_volume(letter: &str) -> Result<VolumeLock, String> {
            const FSCTL_LOCK_VOLUME: u32 = 0x0009_0018;
            const FSCTL_DISMOUNT_VOLUME: u32 = 0x0009_0020;
            let handle = open(&format!("\\\\.\\{letter}:"), true, 0)
                .map_err(|e| format!("Cannot open the USB volume to lock it: {e}"))?;
            let mut returned = 0u32;
            let mut last_err = 0u32;
            let mut locked = false;
            // Explorer/antivirus may hold the volume briefly.
            for attempt in 0..10 {
                let ok = unsafe {
                    DeviceIoControl(
                        handle.0,
                        FSCTL_LOCK_VOLUME,
                        std::ptr::null(),
                        0,
                        std::ptr::null_mut(),
                        0,
                        &mut returned,
                        std::ptr::null_mut(),
                    )
                };
                if ok != 0 {
                    locked = true;
                    break;
                }
                last_err = unsafe { GetLastError() };
                if attempt < 9 {
                    std::thread::sleep(std::time::Duration::from_millis(300));
                }
            }
            if !locked {
                return Err(format!(
                    "Cannot lock the USB volume (Windows error {last_err}). Close any Explorer window or program using the drive, then run Single Write again. Nothing was written to the boot sector."
                ));
            }
            let ok = unsafe {
                DeviceIoControl(
                    handle.0,
                    FSCTL_DISMOUNT_VOLUME,
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    0,
                    &mut returned,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                return Err(format!(
                    "Cannot dismount the USB volume (Windows error {err}). Close any Explorer window or program using the drive, then run Single Write again. Nothing was written to the boot sector."
                ));
            }
            Ok(VolumeLock { handle })
        }

        pub fn open_physical_drive(disk_number: i64) -> Result<RawHandle, String> {
            open(
                &format!("\\\\.\\PhysicalDrive{disk_number}"),
                true,
                FILE_FLAG_WRITE_THROUGH,
            )
        }

        pub fn read_sectors(handle: &RawHandle, lba: u64, count: usize) -> Result<Vec<u8>, String> {
            let mut buf = vec![0u8; count * 512];
            unsafe {
                if SetFilePointerEx(handle.0, (lba * 512) as i64, std::ptr::null_mut(), 0) == 0 {
                    return Err(format!(
                        "Cannot seek on USB disk (Windows error {})",
                        GetLastError()
                    ));
                }
                let mut done = 0u32;
                if ReadFile(
                    handle.0,
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                    &mut done,
                    std::ptr::null_mut(),
                ) == 0
                {
                    return Err(format!(
                        "Cannot read USB disk sectors (Windows error {})",
                        GetLastError()
                    ));
                }
                if done as usize != buf.len() {
                    return Err(format!(
                        "Short read on USB disk ({done} of {} bytes)",
                        buf.len()
                    ));
                }
            }
            Ok(buf)
        }

        pub fn write_sectors(handle: &RawHandle, lba: u64, data: &[u8]) -> Result<(), String> {
            debug_assert_eq!(data.len() % 512, 0);
            unsafe {
                if SetFilePointerEx(handle.0, (lba * 512) as i64, std::ptr::null_mut(), 0) == 0 {
                    return Err(format!(
                        "Cannot seek on USB disk (Windows error {})",
                        GetLastError()
                    ));
                }
                let mut done = 0u32;
                if WriteFile(
                    handle.0,
                    data.as_ptr(),
                    data.len() as u32,
                    &mut done,
                    std::ptr::null_mut(),
                ) == 0
                {
                    return Err(format!(
                        "Cannot write USB disk sectors (Windows error {})",
                        GetLastError()
                    ));
                }
                if done as usize != data.len() {
                    return Err(format!(
                        "Short write on USB disk ({done} of {} bytes); Legacy boot code may be incomplete - run Update or Prepare again to repair it (UEFI boot is unaffected)",
                        data.len()
                    ));
                }
                if FlushFileBuffers(handle.0) == 0 {
                    return Err(format!(
                        "Cannot flush USB disk writes (Windows error {})",
                        GetLastError()
                    ));
                }
            }
            Ok(())
        }

        /// Write bytes at an absolute byte offset (512-aligned
        /// offsets/lengths from the FAT32 format generation).
        pub fn write_at(handle: &RawHandle, offset: u64, data: &[u8]) -> Result<(), String> {
            unsafe {
                if SetFilePointerEx(handle.0, offset as i64, std::ptr::null_mut(), 0) == 0 {
                    return Err(format!(
                        "Cannot seek on USB disk (Windows error {})",
                        GetLastError()
                    ));
                }
                let mut done = 0u32;
                if WriteFile(
                    handle.0,
                    data.as_ptr(),
                    data.len() as u32,
                    &mut done,
                    std::ptr::null_mut(),
                ) == 0
                {
                    return Err(format!(
                        "Cannot write USB disk (Windows error {})",
                        GetLastError()
                    ));
                }
                if done as usize != data.len() {
                    return Err(format!(
                        "Short write on USB disk ({done} of {} bytes)",
                        data.len()
                    ));
                }
                if FlushFileBuffers(handle.0) == 0 {
                    return Err(format!(
                        "Cannot flush USB disk writes (Windows error {})",
                        GetLastError()
                    ));
                }
            }
            Ok(())
        }

        fn ioctl(handle: &RawHandle, code: u32, input: &[u8], out_len: usize) -> Option<Vec<u8>> {
            let mut out = vec![0u8; out_len];
            let mut returned = 0u32;
            let ok = unsafe {
                DeviceIoControl(
                    handle.0,
                    code,
                    if input.is_empty() {
                        std::ptr::null()
                    } else {
                        input.as_ptr()
                    },
                    input.len() as u32,
                    out.as_mut_ptr(),
                    out.len() as u32,
                    &mut returned,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                None
            } else {
                out.truncate(returned as usize);
                Some(out)
            }
        }

        fn u32_at(buf: &[u8], offset: usize) -> u32 {
            buf.get(offset..offset + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .unwrap_or(0)
        }

        fn ansi_at(buf: &[u8], offset: u32) -> String {
            if offset == 0 || offset as usize >= buf.len() {
                return String::new();
            }
            let start = offset as usize;
            let end = buf[start..]
                .iter()
                .position(|c| *c == 0)
                .map(|p| start + p)
                .unwrap_or(buf.len());
            String::from_utf8_lossy(&buf[start..end]).trim().to_string()
        }

        /// Disk number holding the running Windows volume, so it
        /// is never offered as a target even if it is USB-attached.
        fn windows_disk_number() -> Option<i64> {
            let mut buf = vec![0u16; 260];
            let len = unsafe { GetWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
            if len == 0 || len as usize >= buf.len() {
                return None;
            }
            let win = String::from_utf16_lossy(&buf[..len as usize]);
            let letter = win.chars().next().filter(|c| c.is_ascii_alphabetic())?;
            let handle = open(&format!("\\\\.\\{letter}:"), false, 0).ok()?;
            // IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: count, then
            // extents of {DiskNumber u32, pad, StartingOffset i64,
            // ExtentLength i64}.
            let out = ioctl(&handle, 0x0056_0000, &[], 512)?;
            if out.len() < 16 || u32_at(&out, 0) == 0 {
                return None;
            }
            Some(u32_at(&out, 8) as i64)
        }

        /// One disk natively (no PowerShell), or None when the
        /// disk cannot be opened/read. Bus type may be non-USB;
        /// callers apply disk_safety themselves.
        pub fn disk_info_native(number: i64) -> Option<DiskInfo> {
            const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
            const IOCTL_DISK_GET_LENGTH_INFO: u32 = 0x0007_405C;
            const IOCTL_DISK_GET_DRIVE_LAYOUT_EX: u32 = 0x0007_0050;
            let handle = open(&format!("\\\\.\\PhysicalDrive{number}"), false, 0).ok()?;
            let query = [0u8; 12];
            let desc = ioctl(&handle, IOCTL_STORAGE_QUERY_PROPERTY, &query, 1024)?;
            if desc.len() < 36 {
                return None;
            }
            let bus = match u32_at(&desc, 28) {
                7 => "USB",
                1 => "SCSI",
                2 => "ATAPI",
                3 => "ATA",
                8 => "RAID",
                9 => "iSCSI",
                10 => "SAS",
                11 => "SATA",
                12 => "SD",
                13 => "MMC",
                17 => "NVMe",
                _ => "Unknown",
            };
            let vendor = ansi_at(&desc, u32_at(&desc, 12));
            let product = ansi_at(&desc, u32_at(&desc, 16));
            let serial = ansi_at(&desc, u32_at(&desc, 24));
            let size = ioctl(&handle, IOCTL_DISK_GET_LENGTH_INFO, &[], 8)
                .filter(|b| b.len() >= 8)
                .map(|b| i64::from_le_bytes(b[..8].try_into().unwrap_or([0; 8])))
                .unwrap_or(0);
            let partition_style = ioctl(&handle, IOCTL_DISK_GET_DRIVE_LAYOUT_EX, &[], 65536)
                .map(|b| match u32_at(&b, 0) {
                    0 => "MBR",
                    1 => "GPT",
                    _ => "RAW",
                })
                .unwrap_or("RAW")
                .to_string();
            let friendly = format!("{vendor} {product}").trim().to_string();
            let is_windows = windows_disk_number() == Some(number);
            Some(DiskInfo {
                number: Some(number),
                unique_id: String::new(),
                serial_number: serial,
                size,
                bus_type: bus.to_string(),
                friendly_name: if friendly.is_empty() {
                    "USB drive".to_string()
                } else {
                    friendly
                },
                is_boot: is_windows,
                is_system: is_windows,
                partition_style,
            })
        }

        /// Partition layout natively via
        /// IOCTL_DISK_GET_DRIVE_LAYOUT_EX: (number, offset, size)
        /// per real partition. This replaces the PowerShell
        /// 'Partitions' re-read before the Legacy boot write -
        /// the exact step that died mid-Write on 2026-12-26.
        pub fn partition_layout_native(
            number: i64,
        ) -> Result<Vec<(i64, i64, i64)>, String> {
            const IOCTL_DISK_GET_DRIVE_LAYOUT_EX: u32 = 0x0007_0050;
            let handle = open(&format!("\\\\.\\PhysicalDrive{number}"), false, 0)
                .map_err(|e| format!("Re-read partitions before Legacy boot write: {e}"))?;
            let buf = ioctl(&handle, IOCTL_DISK_GET_DRIVE_LAYOUT_EX, &[], 65536)
                .ok_or_else(|| {
                    format!(
                        "Re-read partitions before Legacy boot write failed (Windows error {})",
                        unsafe { GetLastError() }
                    )
                })?;
            Ok(crate::parse_drive_layout_ex(&buf))
        }

        /// Which (disk, partition) a drive letter belongs to,
        /// natively: volume disk extents give disk + offset, the
        /// native layout maps offset to partition number.
        pub fn letter_owner_native(letter: &str) -> Option<(i64, i64)> {
            let clean = letter.trim_end_matches([':', '\\']);
            if clean.len() != 1 {
                return None;
            }
            let handle = open(&format!("\\\\.\\{clean}:"), false, 0).ok()?;
            // IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS
            let out = ioctl(&handle, 0x0056_0000, &[], 512)?;
            if out.len() < 32 || u32_at(&out, 0) == 0 {
                return None;
            }
            let disk = u32_at(&out, 8) as i64;
            let offset = i64::from_le_bytes(out[16..24].try_into().ok()?);
            let partition = partition_layout_native(disk)
                .ok()?
                .iter()
                .find(|(_, off, _)| *off == offset)
                .map(|(num, _, _)| *num)?;
            Some((disk, partition))
        }

        pub fn free_space_bytes(dir: &std::path::Path) -> Option<u64> {
            let mut free_avail: u64 = 0;
            let mut total: u64 = 0;
            let mut total_free: u64 = 0;
            let path = wide(&dir.to_string_lossy());
            let ok = unsafe {
                GetDiskFreeSpaceExW(
                    path.as_ptr(),
                    &mut free_avail,
                    &mut total,
                    &mut total_free,
                )
            };
            if ok != 0 {
                Some(free_avail)
            } else {
                None
            }
        }

        /// Native USB disk enumeration (no PowerShell): the drive
        /// list must work even when the Storage cmdlets cannot
        /// run. Bus type, serial, size and partition style come
        /// from the storage stack itself.
        pub fn list_usb_disks_native() -> Vec<DiskInfo> {
            (0..64i64)
                .filter_map(disk_info_native)
                .filter(|d| d.bus_type == "USB")
                .collect()
        }
    }

    /// Writes GRUB legacy boot code: core image into the gap, boot.img to
    /// sector 0 preserving the partition table, then read-back verify.
    ///
    /// No volume lock/dismount is attempted (it failed with error 5 on
    /// real hardware twice). Callers guarantee no formatted volume is
    /// lettered at this point (prepare: partitions exist but are
    /// unformatted and letterless; update: both letters removed first),
    /// and the first partition offset is checked so sector 0 and the gap
    /// lie outside every volume's extents - the condition under which
    /// Microsoft documents raw disk-handle writes as succeeding without
    /// a lock. Identity is re-verified immediately before the write.
    fn write_legacy_boot(
        snapshot: &DiskSnapshot,
        settings: &Settings,
        first_partition_offset_bytes: u64,
        log: Log,
    ) -> Result<(), String> {
        if !core_fits_before(
            GRUB_CORE_IMG.len(),
            settings.partition_style,
            first_partition_offset_bytes,
        ) {
            return Err(format!(
                "GRUB legacy core image does not fit before the first partition (first partition starts at byte {first_partition_offset_bytes})"
            ));
        }
        let current = assert_disk_identity(snapshot, log)?;
        if PartitionStyle::parse(&current.partition_style) != Some(settings.partition_style) {
            return Err(format!(
                "Partition style changed to '{}' since it was read; Legacy boot code was not written. Run the operation again.",
                current.partition_style
            ));
        }
        // Re-read layout immediately before raw writes; a concurrent
        // repartition must abort, not land core.img inside a volume.
        // Native IOCTL re-read, no PowerShell: this exact step
        // died mid-Write on 2026-12-26 when Utility cmdlets
        // were not recognized, leaving unformatted partitions.
        let read_layout = || -> Result<Vec<(i64, i64, i64)>, String> {
            log_line(log, "Re-read partitions before Legacy boot write");
            let layout = raw::partition_layout_native(snapshot.number)?;
            let first = layout.iter().map(|x| x.1).min();
            if layout.len() != 2
                || layout.iter().any(|x| x.1 <= 0 || x.2 <= 0)
                || first != Some(first_partition_offset_bytes as i64)
            {
                return Err("Legacy boot write stopped: partition layout or first-partition offset changed. Nothing was written; run the operation again.".into());
            }
            Ok(layout)
        };
        let expected_layout = read_layout()?;
        log_line(log, "Writing Legacy (BIOS) boot code...");
        let drive = raw::open_physical_drive(snapshot.number)
            .map_err(|e| format!("Legacy boot write: {e}"))?;
        let current = assert_disk_identity(snapshot, log)?;
        if PartitionStyle::parse(&current.partition_style) != Some(settings.partition_style) {
            return Err(
                "Partition style changed during the operation; Legacy boot code was not written."
                    .into(),
            );
        }
        if read_layout()? != expected_layout {
            return Err("Legacy boot write stopped: partition layout changed. Nothing was written; run the operation again.".into());
        }
        let sector0 = raw::read_sectors(&drive, 0, 1)
            .map_err(|e| format!("Legacy boot write, reading sector 0: {e}"))?;
        let core_lba = settings.partition_style.core_lba();
        let core = patch_core_img(GRUB_CORE_IMG, core_lba);
        if read_layout()? != expected_layout {
            return Err("Legacy boot write stopped: partition layout changed. Nothing was written; run the operation again.".into());
        }
        raw::write_sectors(&drive, core_lba, &core)
            .map_err(|e| format!("Legacy boot write, core image at sector {core_lba}: {e}"))?;
        let boot = patch_boot_img(GRUB_BOOT_IMG, &sector0, core_lba);
        raw::write_sectors(&drive, 0, &boot)
            .map_err(|e| format!("Legacy boot write, sector 0: {e}"))?;
        let check0 = raw::read_sectors(&drive, 0, 1)
            .map_err(|e| format!("Legacy boot write, verifying sector 0: {e}"))?;
        if check0 != boot {
            return Err("Legacy boot sector verification failed".into());
        }
        let check_core = raw::read_sectors(&drive, core_lba, core.len() / 512)
            .map_err(|e| format!("Legacy boot write, verifying core image: {e}"))?;
        if check_core != core {
            return Err("Legacy core image verification failed".into());
        }
        log_line(log, "Legacy boot code written and verified.");
        Ok(())
    }

    // ------------------------------------------------------------------
    // Prepared-drive lookup, status, verification
    // ------------------------------------------------------------------

    /// Why a prepared layout was not found, structured so the GUI
    /// probe and the status line never compare error strings.
    enum FindPreparedError {
        SingleDrive,
        NotBootra,
        MarkerMissing,
        WrongCode,
        DataLetterMissing,
        Other(String),
    }

    impl FindPreparedError {
        fn message(&self) -> String {
            match self {
                FindPreparedError::SingleDrive => "This is a Single-mode drive: it boots its extracted Windows directly. Multi Update does not apply to it, so nothing was changed. To change it, write it again in the Single tab (or Prepare it in Multi, which erases it).".into(),
                FindPreparedError::NotBootra => not_bootra_drive_error(),
                FindPreparedError::MarkerMissing => marker_missing_error(),
                FindPreparedError::WrongCode => wrong_code_error(),
                FindPreparedError::DataLetterMissing => data_letter_missing_error(),
                FindPreparedError::Other(e) => e.clone(),
            }
        }
    }

    impl From<String> for FindPreparedError {
        fn from(e: String) -> Self {
            FindPreparedError::Other(e)
        }
    }

    /// Finds a prepared layout without relying on a boot drive letter
    /// (the boot partition is hidden after prepare). Strict layout
    /// PLUS the exact fixed code in the data-partition marker
    /// confirm it is really a Bootra drive; a missing marker, a
    /// wrong code, or a pre-code old marker all stop here, before
    /// anything is written (no legacy migration). With
    /// `restore_data_letter` (Update), a letterless data partition
    /// gets a letter assigned so the code can be verified; the
    /// letter is left assigned, restoring the visible BOOTRA
    /// drive. Without it (probe/status) nothing is changed - no
    /// writes, no drive-letter changes - and a letterless data
    /// partition's marker is read through its volume GUID path.
    /// Reads (bounded) and classifies the marker's fixed code.
    /// Unreadable/non-UTF8 content is Wrong, never guessed.
    fn read_marker_code(path: &Path) -> MarkerCode {
        use std::io::Read as _;
        let Ok(file) = std::fs::File::open(path) else {
            return if path.exists() {
                MarkerCode::Wrong
            } else {
                MarkerCode::Missing
            };
        };
        let mut buf = Vec::new();
        if file.take(64 * 1024).read_to_end(&mut buf).is_err() {
            return MarkerCode::Wrong;
        }
        match String::from_utf8(buf) {
            Ok(content) => classify_marker_content(&content),
            Err(_) => MarkerCode::Wrong,
        }
    }

    fn boot_config_fingerprint_ok(partitions: &[PartitionInfo], layout: &PreparedLayout) -> bool {
        let root = if let Some(letter) = &layout.boot_letter {
            PathBuf::from(format!("{letter}:\\"))
        } else if let Some(p) = partitions
            .iter()
            .find(|p| p.partition_number == layout.boot_partition)
        {
            if p.access_path.is_empty() {
                return false;
            }
            PathBuf::from(&p.access_path)
        } else {
            return false;
        };
        use std::io::Read as _;
        let Ok(file) = std::fs::File::open(root.join("bootra\\grub.cfg")) else {
            return false;
        };
        let mut buf = Vec::new();
        if file.take(64 * 1024 + 1).read_to_end(&mut buf).is_err() || buf.len() > 64 * 1024 {
            return false;
        }
        let config = String::from_utf8_lossy(&buf);
        config.starts_with("# Bootra ") && config.contains(DATA_MARKER) && config.contains("set found=0")
    }

    fn find_prepared_inner(
        snapshot: &DiskSnapshot,
        log: Log,
        restore_data_letter: bool,
    ) -> Result<PreparedLayout, FindPreparedError> {
        assert_disk_identity(snapshot, log)?;
        let out = ps_helper_for_disk(
            snapshot,
            "Partitions",
            &[("BOOTRA_DISK_NUMBER", snapshot.number.to_string())],
            "Read USB partitions",
            log,
        )?;
        let partitions: Vec<PartitionInfo> = json_array(&out, "partition list")?
            .iter()
            .map(PartitionInfo::from_json)
            .collect();
        let Some(mut layout) = classify_prepared(&partitions) else {
            // One-partition Single drive: recognized by its
            // marker, so the probe reports SingleDrive and Multi
            // Update refuses with a clear message instead of
            // treating it as an unknown drive.
            if partitions.len() == 1 {
                let part = &partitions[0];
                let root = if !part.drive_letter.is_empty() {
                    Some(PathBuf::from(format!("{}:\\", part.drive_letter)))
                } else if !part.access_path.is_empty() {
                    Some(PathBuf::from(&part.access_path))
                } else {
                    None
                };
                if let Some(root) = root {
                    if root.join(SINGLE_MARKER).is_file()
                        || root.join("bootra\\BootraSingle.env").is_file()
                    {
                        return Err(FindPreparedError::SingleDrive);
                    }
                }
            }
            return Err(FindPreparedError::NotBootra);
        };
        let marker_path = if let Some(data_letter) = layout.data_letter.clone() {
            assert_letter_belongs_to_disk(
                &data_letter,
                snapshot.number,
                Some(layout.data_partition),
                log,
            )?;
            PathBuf::from(format!("{data_letter}:\\")).join(DATA_MARKER)
        } else if restore_data_letter {
            let data_letter = assign_letter(
                snapshot,
                layout.data_partition,
                "Restore data partition drive letter",
                log,
            )?;
            layout.data_letter = Some(data_letter.clone());
            PathBuf::from(format!("{data_letter}:\\")).join(DATA_MARKER)
        } else if let Some(access_path) = layout.data_access_path.clone() {
            // Read-only code check without assigning a letter.
            PathBuf::from(access_path).join(DATA_MARKER)
        } else {
            return Err(FindPreparedError::DataLetterMissing);
        };
        match read_marker_code(&marker_path) {
            // Marker alone never authorizes Update: also require the
            // Bootra boot-config fingerprint on the boot partition.
            MarkerCode::Fixed if boot_config_fingerprint_ok(&partitions, &layout) => Ok(layout),
            MarkerCode::Fixed => Err(FindPreparedError::WrongCode),
            MarkerCode::Missing => Err(FindPreparedError::MarkerMissing),
            MarkerCode::Wrong => Err(FindPreparedError::WrongCode),
        }
    }

    fn find_prepared(
        snapshot: &DiskSnapshot,
        log: Log,
        restore_data_letter: bool,
    ) -> Result<PreparedLayout, String> {
        find_prepared_inner(snapshot, log, restore_data_letter)
            .map_err(|e| e.message())
    }

    /// Read-only probe for the GUI: is the selected drive one
    /// Bootra prepared earlier? Strict layout + exact fixed code,
    /// exactly the check Update itself runs first (find_prepared
    /// with restore), minus the letter restore - the probe never
    /// writes and never assigns or removes a drive letter
    /// (letterless data is read via its volume GUID path). Any
    /// failure to check (unplugged mid-probe, swapped disk,
    /// helper error) is Unavailable, which keeps Update disabled.
    pub fn probe_bootra(snapshot: &DiskSnapshot) -> BootraProbe {
        let quiet: LogFn = std::sync::Arc::new(|_: &str| {});
        match find_prepared_inner(snapshot, &quiet, false) {
            Ok(layout) => {
                let single_env = layout
                    .data_letter
                    .as_ref()
                    .map(|l| PathBuf::from(format!("{l}:\\bootra\\BootraSingle.env")))
                    .or_else(|| {
                        layout
                            .data_access_path
                            .as_ref()
                            .map(|p| PathBuf::from(p).join("bootra\\BootraSingle.env"))
                    });
                if single_env.map(|p| p.is_file()).unwrap_or(false) {
                    BootraProbe::SingleDrive
                } else {
                    BootraProbe::Prepared
                }
            }
            Err(FindPreparedError::DataLetterMissing) => {
                BootraProbe::PreparedDataLetterMissing
            }
            Err(FindPreparedError::MarkerMissing) => BootraProbe::MarkerMissing,
            Err(FindPreparedError::WrongCode) => BootraProbe::WrongCode,
            Err(FindPreparedError::SingleDrive) => BootraProbe::SingleDrive,
            Err(FindPreparedError::NotBootra) => BootraProbe::NotBootra,
            Err(FindPreparedError::Other(_)) => BootraProbe::Unavailable,
        }
    }

    pub fn device_status(snapshot: &DiskSnapshot) -> String {
        status_text_for_probe(probe_bootra(snapshot)).into()
    }

    /// Verifies the boot partition only (read-only on the data
    /// partition: an update must not depend on, or touch, its
    /// contents). grub.cfg and Bootra.ini must match the selected
    /// settings exactly, proving timeout/bypass were applied.
    /// Reads a file and compares it to the expected bytes,
    /// retrying the read once after a short pause. A just-
    /// written file on a freshly formatted USB volume can be
    /// momentarily unreadable/incomplete through the drive
    /// letter (cache/Explorer/antivirus), which previously
    /// failed verification as "missing or incomplete" even
    /// though the write had succeeded (fix13).
    fn read_matches_expected(path: &Path, expected: &[u8]) -> bool {
        for attempt in 0..2 {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            if let Ok(actual) = std::fs::read(path) {
                if actual == expected {
                    return true;
                }
            }
        }
        false
    }

    fn verify_boot_files(
        boot_letter: &str,
        data_letter: &str,
        settings: &Settings,
        cfg_override: Option<&str>,
        log: Log,
    ) -> Result<(), String> {
        log_line(log, "Verifying the boot files...");
        let boot_root = PathBuf::from(format!("{boot_letter}:\\"));
        let data_root = PathBuf::from(format!("{data_letter}:\\"));
        let mut checks: Vec<(PathBuf, Vec<u8>)> = vec![
            (rel(&boot_root, "bootra\\wimboot"), WIMBOOT.to_vec()),
            (
                rel(&boot_root, "bootra\\wimboot.i386"),
                WIMBOOT_I386.to_vec(),
            ),
            (
                rel(&boot_root, "bootra\\BootraMount64.exe"),
                MOUNT_64.to_vec(),
            ),
            (
                rel(&boot_root, "bootra\\BootraMount32.exe"),
                MOUNT_32.to_vec(),
            ),
            (
                rel(&boot_root, "bootra\\winpeshl.ini"),
                winpeshl_ini_content().into_bytes(),
            ),
            (rel(&boot_root, "boot\\grub\\grubenv"), grubenv_content()),
            (
                rel(&boot_root, "bootra\\LICENSES.txt"),
                licenses_text().into_bytes(),
            ),
        ];
        if settings.boot_mode != BootMode::Legacy {
            if settings.secure_boot {
                checks.push((rel(&boot_root, "EFI\\Boot\\bootx64.efi"), SHIM_X64.to_vec()));
                checks.push((rel(&boot_root, "EFI\\Boot\\mmx64.efi"), MM_X64.to_vec()));
                checks.push((rel(&boot_root, "EFI\\Boot\\bootra.cer"), BOOTRA_CER.to_vec()));
                checks.push((rel(&boot_root, MOK_CERT_NAME), BOOTRA_CER.to_vec()));
                checks.push((rel(&data_root, MOK_CERT_NAME), BOOTRA_CER.to_vec()));
            } else {
                checks.push((rel(&boot_root, "EFI\\Boot\\bootx64.efi"), GRUB_X64.to_vec()));
            }
            checks.push((rel(&boot_root, "EFI\\Boot\\grubx64.efi"), GRUB_X64.to_vec()));
            checks.push((
                rel(&boot_root, "EFI\\Boot\\bootia32.efi"),
                GRUB_IA32.to_vec(),
            ));
        } else {
            for relative in EFI_BOOT_FILES {
                let path = rel(&boot_root, relative);
                if path.is_file() {
                    return Err(format!(
                        "Verification failed: {} still present in Legacy-only mode",
                        path.display()
                    ));
                }
            }
            for root in [&boot_root, &data_root] {
                let cert = rel(root, MOK_CERT_NAME);
                if cert.is_file() {
                    return Err(format!(
                        "Verification failed: {} still present in Legacy-only mode",
                        cert.display()
                    ));
                }
            }
        }
        for (path, expected) in checks {
            // Full content compare, not just size: same-size
            // corruption or a swapped file must fail verification.
            // One retry after a pause (fix13): a just-written
            // file can read back incomplete momentarily.
            if !read_matches_expected(&path, &expected) {
                return Err(format!(
                    "Verification failed: {} missing or incomplete",
                    path.display()
                ));
            }
        }
        let cfg = std::fs::read_to_string(rel(&boot_root, "bootra\\grub.cfg"))
            .map_err(|e| format!("Verification failed: cannot read grub.cfg: {e}"))?;
        if cfg != cfg_override.map(|c| c.to_string()).unwrap_or_else(|| grub_cfg_content(settings)) {
            return Err(
                "Verification failed: grub.cfg does not match the selected settings".into(),
            );
        }
        let config = std::fs::read_to_string(rel(&boot_root, "bootra\\Bootra.ini"))
            .map_err(|e| format!("Verification failed: cannot read Bootra.ini: {e}"))?;
        if config != start_config_content(settings) {
            return Err(
                "Verification failed: Bootra.ini does not match the selected settings".into(),
            );
        }
        // Data-partition mirror (v0.7.3): the copy Legacy GRUB
        // actually loads on BIOSes that cannot read the last
        // partition must be exact too.
        for (relative, expected) in [
            ("bootra\\grub.cfg", cfg_override.map(|c| c.as_bytes().to_vec()).unwrap_or_else(|| grub_cfg_content(settings).into_bytes())),
            ("bootra\\Bootra.ini", start_config_content(settings).into_bytes()),
            ("bootra\\winpeshl.ini", winpeshl_ini_content().into_bytes()),
            ("bootra\\wimboot", WIMBOOT.to_vec()),
            ("bootra\\wimboot.i386", WIMBOOT_I386.to_vec()),
            ("bootra\\BootraMount64.exe", MOUNT_64.to_vec()),
            ("bootra\\BootraMount32.exe", MOUNT_32.to_vec()),
            ("bootra\\LICENSES.txt", licenses_text().into_bytes()),
            ("boot\\grub\\grubenv", grubenv_content()),
        ] {
            let path = rel(&data_root, relative);
            if !read_matches_expected(&path, &expected) {
                return Err(format!(
                    "Verification failed: {} missing or incomplete",
                    path.display()
                ));
            }
        }
        log_line(log, "Verification passed.");
        Ok(())
    }

    // ------------------------------------------------------------------
    // Prepare / Update
    // ------------------------------------------------------------------

    /// Prepare, in prepare_steps() order: partition without letters,
    /// write legacy boot code while no formatted volume exists, format
    /// and assign letters, write boot files, verify, hide boot partition.
    /// Any failure stops immediately with a precise error; no retries,
    /// no resume.
    fn operation_guard() -> Result<std::sync::MutexGuard<'static, ()>, String> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.try_lock()
            .map_err(|_| "Another Bootra operation is already running.".to_string())
    }

    pub fn prepare(snapshot: &DiskSnapshot, settings: &Settings, log: Log) -> Result<(), String> {
        let _guard = operation_guard()?;
        let letters = prepare_inner(snapshot, settings, None, log)?;
        log_line(
            log,
            &format!(
                "Done. Copy your Windows ISO files onto the BOOTRA drive ({}:, root folder).",
                letters.data
            ),
        );
        if settings.secure_boot && settings.boot_mode != BootMode::Legacy {
            log_line(log, secure_boot_enroll_text());
        } else if settings.boot_mode != BootMode::Legacy {
            log_line(log, "Secure Boot must be off in the PC BIOS.");
        }
        Ok(())
    }

    /// RAII ISO mount: dismounts on drop (success, failure and
    /// panic alike) ONLY if Bootra created the mount. Failure is
    /// logged, never silently ignored - a silent dismount failure
    /// left a virtual DVD drive after every Single run.
    struct IsoMountGuard {
        iso_path: String,
        owned: bool,
        log: LogFn,
    }

    impl Drop for IsoMountGuard {
        fn drop(&mut self) {
            if !self.owned {
                return;
            }
            match ps_helper(
                "DismountIso",
                &[("BOOTRA_ISO_PATH", self.iso_path.clone())],
                "Unmount ISO",
                &self.log,
            ) {
                Ok(_) => log_line(&self.log, "ISO unmounted."),
                Err(e) => log_line(
                    &self.log,
                    &format!(
                        "Warning: could not unmount the ISO; its virtual DVD drive may remain in Explorer. Eject it manually. ({e})"
                    ),
                ),
            }
        }
    }

    /// Cooperative cancellation checkpoint (Single Write).
    fn check_cancel(cancel: &CancelFlag) -> Result<(), String> {
        if cancel_requested(cancel) {
            Err(CANCELLED_ERROR.into())
        } else {
            Ok(())
        }
    }

    /// Single mode (v0.8.0), Rufus-style: user selects ONE ISO in
    /// the app; Bootra writes it to ONE visible FAT32 partition -
    /// partition once, format once, extract the ISO's files, boot
    /// directly with the ISO's own boot files (bootmgr/BCD Legacy,
    /// efi/boot UEFI). No second partition, no mirror, no GRUB.
    /// install.wim over 4 GB is split with DISM (install.swm);
    /// install.esd over 4 GB is converted then split. Windows
    /// 7-era media gets the WinPE helper injected into boot.wim
    /// (xHCI USB 3.0 staging) via DISM; the Windows 11 bypass is
    /// an autounattend.xml LabConfig file. Everything (ISO boot
    /// files, large files, DISM work) is validated/prepared
    /// BEFORE the erase.
    pub fn prepare_single(
        snapshot: &DiskSnapshot,
        settings: &Settings,
        iso_path: &str,
        log: Log,
        progress: &ProgressFn,
        cancel: &CancelFlag,
    ) -> Result<(), String> {
        use std::io::Read;
        let _guard = operation_guard()?;
        check_cancel(cancel)?;
        preflight_powershell(log)?;
        check_cancel(cancel)?;
        let disk = assert_disk_identity(snapshot, log)?;
        let mut effective = settings.clone();
        effective.timeout_sec = 0;
        let meta = std::fs::metadata(iso_path)
            .map_err(|e| format!("Cannot read the selected ISO file: {e}"))?;
        if !meta.is_file() {
            return Err("The selected ISO path is not a file.".into());
        }
        let state = SingleState {
            settings: effective.clone(),
            iso_path: Some(iso_path.to_string()),
        };
        state.validate(disk.size, Some(meta.len() as i64))?;
        if let Some(letter) = iso_path.chars().next().filter(|c| c.is_ascii_alphabetic()) {
            if iso_path.chars().nth(1) == Some(':') {
                if let Ok(out) = ps_helper(
                    "LetterDisk",
                    &[("BOOTRA_LETTER", letter.to_string())],
                    "Check ISO is not on the target drive",
                    log,
                ) {
                    let src_disk: Option<i64> =
                        out.trim().split(',').next().and_then(|v| v.trim().parse().ok());
                    if src_disk == Some(snapshot.number) {
                        return Err("The ISO file is on the same USB drive that would be erased. Move it to another drive first.".into());
                    }
                }
            }
        }
        {
            let mut f = std::fs::File::open(iso_path)
                .map_err(|e| format!("Cannot open the selected ISO file: {e}"))?;
            let mut header = vec![0u8; 32774];
            f.read_exact(&mut header)
                .map_err(|_| "The selected file is too small to be an ISO image.".to_string())?;
            if !iso9660_magic_ok(&header) {
                return Err("The selected file is not a valid ISO image.".into());
            }
        }
        let file_name = Path::new(iso_path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|n| is_iso_filename(n))
            .ok_or("The selected ISO file has no valid file name.")?;
        // Mount read-only and inspect BEFORE erasing anything.
        // The guard dismounts on EVERY exit (success, failure,
        // panic) but only a mount Bootra created; a user's
        // pre-mounted ISO is reused and left alone.
        let mount_out = ps_helper(
            "MountIso",
            &[("BOOTRA_ISO_PATH", iso_path.to_string())],
            "Mount ISO to extract its files",
            log,
        )
        .map_err(|e| format!("Could not mount the ISO file. It may be damaged.\n{e}"))?;
        let (mount_root, was_mounted) = parse_iso_mount_output(&mount_out)
            .ok_or("Mounted ISO has no usable volume path.")?;
        let _mount_guard = IsoMountGuard {
            iso_path: iso_path.to_string(),
            owned: !was_mounted,
            log: log.clone(),
        };
        progress(single_progress_pct(false, SinglePhase::Prep, 1, 1), single_phase_code(SinglePhase::Prep));
        // Mount guard dismounts on the cancel path too (drop).
        check_cancel(cancel)?;
        prepare_single_mounted(
            snapshot,
            &effective,
            iso_path,
            &file_name,
            &mount_root,
            disk.size,
            log,
            progress,
            cancel,
        )
    }

    /// Single write, one partition: validate everything and
    /// prepare any DISM work (split/convert/injection) BEFORE the
    /// erase, then partition once, format FAT32 once, extract,
    /// install Legacy boot code, verify Single files only.
    fn prepare_single_mounted(
        snapshot: &DiskSnapshot,
        effective: &Settings,
        _iso_path: &str,
        file_name: &str,
        mount_root: &str,
        disk_size: i64,
        log: Log,
        progress: &ProgressFn,
        cancel: &CancelFlag,
    ) -> Result<(), String> {
        check_cancel(cancel)?;
        let src_root = PathBuf::from(mount_root);
        let wim_candidates = [
            "sources\\boot.wim",
            "x64\\sources\\boot.wim",
            "x86\\sources\\boot.wim",
            "boot\\boot.wim",
        ];
        let wim_rel = wim_candidates
            .iter()
            .find(|rel| src_root.join(rel).is_file())
            .ok_or("This ISO has no Windows/WinPE boot image (boot.wim), so it cannot be written as a bootable Single drive. Use Multi for data ISOs.")?;
        let prefix = if wim_rel.starts_with("x64\\") {
            "x64\\"
        } else if wim_rel.starts_with("x86\\") {
            "x86\\"
        } else {
            ""
        };
        let has = |rel: &str| src_root.join(rel).is_file();
        let is_setup = has("setup.exe")
            || has(&format!("{prefix}setup.exe"))
            || has(&format!("{prefix}sources\\setup.exe"))
            || has(&format!("{prefix}sources\\install.wim"))
            || has(&format!("{prefix}sources\\install.esd"))
            || has(&format!("{prefix}sources\\install.swm"));
        let iso_boot = SingleIsoBoot {
            efi_x64: has("efi\\boot\\bootx64.efi"),
            efi_ia32: has("efi\\boot\\bootia32.efi"),
            efi_bcd: has("efi\\microsoft\\boot\\BCD"),
            bootmgr: has("bootmgr"),
            legacy_bcd: has("boot\\BCD"),
            bootsect: has("boot\\bootsect.exe"),
            is_setup,
            legacy_windows: is_setup && !has("efi\\boot\\bootx64.efi") && !has("efi\\boot\\bootia32.efi"),
        };
        let plan = single_plan(effective.boot_mode, &iso_boot)?;
        for note in &plan.notes {
            log_line(log, note);
        }
        // Single uses one FAT32 partition (max 2 TiB on 512-byte sectors).
        // Reject oversized drives before any DISM work or erase.
        let est_part_size = ((disk_size.saturating_sub(2_097_152)) as u64) & !(1048576u64 - 1);
        let Some(fat_layout) = fat32_layout(est_part_size) else {
            return Err("This USB drive is too large or too small for a FAT32 Single partition (FAT32 supports up to 2 TB). Use Multi mode for drives over 2 TB. Nothing was changed on the drive.".into());
        };
        // Inventory before erase: size (including FAT32 cluster slack), large-file actions.
        let mut files: Vec<(String, u64)> = Vec::new();
        collect_tree_rel(&src_root, "", &mut files)?;
        let total: u64 = files.iter().map(|f| f.1).sum();
        let cluster_bytes = fat_layout.sectors_per_cluster * 512;
        let required: u64 = files
            .iter()
            .map(|f| if f.1 == 0 { 0 } else { f.1.div_ceil(cluster_bytes) * cluster_bytes })
            .sum();
        if required.max(total) > est_part_size.saturating_sub(128 * 1024 * 1024) {
            return Err("The ISO contents (including FAT32 cluster overhead) are larger than the USB drive. Nothing was changed on the drive.".into());
        }
        let mut split_jobs: Vec<(String, SingleFileAction)> = Vec::new();
        for (rel, size) in &files {
            match single_file_action(rel, *size) {
                SingleFileAction::Copy => {}
                action @ (SingleFileAction::SplitWim
                | SingleFileAction::ConvertEsdThenSplit) => {
                    split_jobs.push((rel.clone(), action))
                }
                SingleFileAction::Reject => {
                    return Err(format!(
                        "This ISO contains a file over 4 GB that cannot be stored on a FAT32 Single drive: {rel}. Nothing was changed on the drive; use Multi for this ISO."
                    ));
                }
            }
        }
        let needs_injection = iso_boot.legacy_windows;
        let needs_dism = !split_jobs.is_empty() || needs_injection;
        let dism = if needs_dism {
            Some(dism_path().ok_or(
                "This ISO needs DISM (large install image and/or Windows 7 USB 3.0 support), but DISM was not found in the Windows system directory. Nothing was changed on the drive.",
            )?)
        } else {
            None
        };
        // Temp workspace for DISM output, prepared pre-erase.
        let temp = single_temp_dir()?;
        let result = prepare_single_inner(
            snapshot, effective, file_name, &src_root, wim_rel, prefix,
            &iso_boot, &plan, &files, total, &split_jobs,
            needs_injection, dism.as_deref(),
            &temp, disk_size, log, progress, cancel,
        );
        let _ = std::fs::remove_dir_all(&temp);
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_single_inner(
        snapshot: &DiskSnapshot,
        effective: &Settings,
        file_name: &str,
        src_root: &Path,
        wim_rel: &str,
        prefix: &str,
        iso_boot: &SingleIsoBoot,
        plan: &SinglePlan,
        files: &[(String, u64)],
        total: u64,
        split_jobs: &[(String, SingleFileAction)],
        needs_injection: bool,
        dism: Option<&Path>,
        temp: &Path,
        disk_size: i64,
        log: Log,
        progress: &ProgressFn,
        cancel: &CancelFlag,
    ) -> Result<(), String> {
        let needs_dism = !split_jobs.is_empty() || needs_injection;
        // Monotonic real percentage; 100 only after verification.
        let last_pct = std::cell::Cell::new(0u32);
        let last_stage = std::cell::Cell::new(u32::MAX);
        let report = |phase: SinglePhase, done: u64, total: u64| {
            let pct = single_progress_pct(needs_dism, phase, done, total);
            let stage = single_phase_code(phase);
            if pct > last_pct.get() || stage != last_stage.get() {
                last_pct.set(pct.max(last_pct.get()));
                last_stage.set(stage);
                progress(last_pct.get(), stage);
            }
        };
        // ---- DISM preparation, before touching the drive ----
        // Verify temp free space upfront before running large DISM jobs.
        if needs_dism {
            let mut need_bytes: u64 = 0;
            for (rel, action) in split_jobs {
                let sz = files.iter().find(|(r, _)| r == rel).map(|f| f.1).unwrap_or(0);
                // ESD -> WIM -> SWM can need ~3x image size; split WIM needs ~1.5x.
                need_bytes = need_bytes.saturating_add(match action {
                    SingleFileAction::ConvertEsdThenSplit => sz.saturating_mul(3).saturating_add(512 * 1024 * 1024),
                    SingleFileAction::SplitWim => sz.saturating_mul(3) / 2 + 512 * 1024 * 1024,
                    _ => 0,
                });
            }
            if needs_injection {
                let wim_sz = files.iter().find(|(r, _)| r.eq_ignore_ascii_case(wim_rel)).map(|f| f.1).unwrap_or(512 * 1024 * 1024);
                need_bytes = need_bytes.saturating_add(wim_sz.saturating_mul(2).saturating_add(512 * 1024 * 1024));
            }
            if let Some(free) = raw::free_space_bytes(temp) {
                if free < need_bytes {
                    return Err(format!(
                        "Not enough free space in {} for DISM preparation (need about {} MB, have {} MB). Free up space on the Windows drive and try again. Nothing was changed on the drive.",
                        temp.display(),
                        need_bytes / (1024 * 1024),
                        free / (1024 * 1024),
                    ));
                }
            }
        }
        let is_vol_guid = |p: &Path| p.to_string_lossy().starts_with(r"\\?\Volume{");
        let mut split_parts: Vec<(PathBuf, String)> = Vec::new();
        for (job_index, (rel, action)) in split_jobs.iter().enumerate() {
            check_cancel(cancel)?;
            report(SinglePhase::Dism, job_index as u64, (split_jobs.len() + needs_injection as usize) as u64);
            let dism = dism.expect("dism checked");
            let job_dir = temp.join(format!("split{job_index}"));
            std::fs::create_dir_all(&job_dir)
                .map_err(|e| format!("Cannot create temp folder: {e}"))?;
            let dest_dir = rel
                .rsplit_once('\\')
                .map(|(dir, _)| dir.to_string())
                .unwrap_or_default();
            let mut src_image = src_root.join(rel);
            if *action == SingleFileAction::ConvertEsdThenSplit {
                log_line(log, "Converting install.esd to install.wim, then splitting for FAT32 (DISM)...");
                let export_args = |src: &Path| {
                    vec![
                        "/Export-Image".into(),
                        format!("/SourceImageFile:{}", src.display()),
                        "/SourceIndex:*".into(),
                        format!("/DestinationImageFile:{}", job_dir.join("install.wim").display()),
                        "/Compress:max".into(),
                        "/CheckIntegrity".into(),
                    ]
                };
                if let Err(e) = run_dism_cancel(dism, cancel, &export_args(&src_image), log) {
                    if is_cancelled_error(&e) || !is_vol_guid(&src_image) {
                        return Err(e);
                    }
                    log_line(log, "DISM rejected the volume-GUID ISO path; copying install.esd to temp and retrying...");
                    let local = job_dir.join("src-install.esd");
                    copy_file_chunked(&src_image, &local, cancel, &mut |_| {})?;
                    run_dism_cancel(dism, cancel, &export_args(&local), log)?;
                    let _ = std::fs::remove_file(&local);
                }
            } else {
                log_line(log, "Splitting install.wim for FAT32 (DISM)...");
            }
            if *action == SingleFileAction::ConvertEsdThenSplit {
                src_image = job_dir.join("install.wim");
            }
            let split_args = |src: &Path| {
                vec![
                    "/Split-Image".into(),
                    format!("/ImageFile:{}", src.display()),
                    format!("/SWMFile:{}", job_dir.join("install.swm").display()),
                    format!("/FileSize:{SINGLE_SPLIT_MB}"),
                ]
            };
            if let Err(e) = run_dism_cancel(dism, cancel, &split_args(&src_image), log) {
                if is_cancelled_error(&e) || *action == SingleFileAction::ConvertEsdThenSplit || !is_vol_guid(&src_image) {
                    return Err(e);
                }
                log_line(log, "DISM rejected the volume-GUID ISO path; copying install.wim to temp and retrying...");
                let local = job_dir.join("src-install.wim");
                copy_file_chunked(&src_image, &local, cancel, &mut |_| {})?;
                run_dism_cancel(dism, cancel, &split_args(&local), log)?;
                let _ = std::fs::remove_file(&local);
            }
            let _ = std::fs::remove_file(job_dir.join("install.wim"));
            for part in collect_split_parts(&job_dir)? {
                split_parts.push((part, dest_dir.clone()));
            }
        }
        let mut modified_boot_wim: Option<PathBuf> = None;
        if needs_injection {
            check_cancel(cancel)?;
            report(SinglePhase::Dism, split_jobs.len() as u64, (split_jobs.len() + 1) as u64);
            let dism = dism.expect("dism checked");
            log_line(log, "Preparing Windows 7 USB 3.0 support in boot.wim (DISM)...");
            let work_wim = temp.join("boot.wim");
            std::fs::copy(src_root.join(wim_rel), &work_wim)
                .map_err(|e| format!("Cannot copy boot.wim for preparation: {e}. Nothing was changed on the drive."))?;
            if let Ok(mut perm) = std::fs::metadata(&work_wim).map(|m| m.permissions()) {
                perm.set_readonly(false);
                let _ = std::fs::set_permissions(&work_wim, perm);
            }
            let mount_dir = temp.join("wimmount");
            std::fs::create_dir_all(&mount_dir)
                .map_err(|e| format!("Cannot create DISM mount folder: {e}"))?;
            // /English ensures consistent Index/Bootable/Yes parsing on non-English hosts.
            let info = hidden_command(dism)
                .args(["/English", "/Get-ImageInfo", &format!("/ImageFile:{}", work_wim.display())])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            let boot_index = dism_bootable_index(&info);
            if let Err(e) = run_dism_cancel(dism, cancel, &[
                "/Mount-Image".into(),
                format!("/ImageFile:{}", work_wim.display()),
                format!("/Index:{boot_index}"),
                format!("/MountDir:{}", mount_dir.display()),
            ], log) {
                unmount_wim_discard(dism, &mount_dir, log);
                return Err(e);
            }
            let inject = (|| -> Result<(), String> {
                let system32 = mount_dir.join("Windows\\System32");
                std::fs::create_dir_all(&system32)
                    .map_err(|e| format!("Cannot write into boot.wim: {e}"))?;
                for (name, bytes) in [
                    ("winpeshl.ini", winpeshl_ini_content().into_bytes()),
                    ("BootraMount64.exe", MOUNT_64.to_vec()),
                    ("BootraMount32.exe", MOUNT_32.to_vec()),
                    ("Bootra.ini", start_config_content(effective).into_bytes()),
                    ("Bootra.env", b"single=1\n".to_vec()),
                ] {
                    std::fs::write(system32.join(name), bytes)
                        .map_err(|e| format!("Cannot write {name} into boot.wim: {e}"))?;
                }
                Ok(())
            })();
            if let Err(e) = inject {
                unmount_wim_discard(dism, &mount_dir, log);
                return Err(format!("{e}. Nothing was changed on the drive."));
            }
            if let Err(e) = run_dism_cancel(dism, cancel, &[
                "/Unmount-Image".into(),
                format!("/MountDir:{}", mount_dir.display()),
                "/Commit".into(),
            ], log) {
                unmount_wim_discard(dism, &mount_dir, log);
                return Err(e);
            }
            modified_boot_wim = Some(work_wim);
        }
        let bypass = effective.win11_bypass && iso_boot.is_setup;
        let iso_has_unattend = src_root.join("autounattend.xml").is_file();
        if bypass && iso_has_unattend {
            log_line(log, "Warning: this ISO already has autounattend.xml, so the Windows 11 bypass was not added (the ISO file is kept as-is).");
        }

        // ---- One partition, formatted once ----
        log_line(
            log,
            &format!(
                "Single mode: writing {file_name} ({} files, {} MB) to one FAT32 partition.",
                files.len(),
                total / 1_000_000
            ),
        );
        // Last checkpoint before the destructive erase.
        check_cancel(cancel)?;
        report(SinglePhase::PartitionFormat, 0, 2);
        let (partition, offset, part_size) = partition_single_disk(snapshot, effective, log)?;
        // fix5: MBR code goes in NOW, while no formatted volume
        // exists (the Multi order). Writing sector 0 raw while
        // the volume was mounted let Windows' cached sector 0
        // win on flush, leaving a drive that hung at a blinking
        // cursor. single_sector0 also forces the active flag.
        if plan.legacy {
            install_single_mbr_code(snapshot, effective, partition, offset, part_size, log)?;
        }
        report(SinglePhase::PartitionFormat, 1, 2);
        let letter = format_single_partition(snapshot, effective, partition, offset, part_size, disk_size, log)
            .map_err(|e| format!("{e}\nThe drive has one partition but formatting did not finish. Run Single Write again."))?;
        report(SinglePhase::PartitionFormat, 2, 2);
        let mut letter = letter;
        let mut dest_root = PathBuf::from(format!("{letter}:\\"));
        assert_letter_write_ready(snapshot, &letter, partition, log)?;
        // Partition/format are brief and uninterruptible; a cancel
        // pressed during them lands here, before extraction.
        check_cancel(cancel)?;

        // ---- Extract ----
        let skip_rel = |rel: &str| -> bool {
            let lower = rel.replace('/', "\\").to_ascii_lowercase();
            if lower == SINGLE_MARKER.to_ascii_lowercase() {
                return true;
            }
            if split_jobs
                .iter()
                .any(|(rel, _)| lower == rel.replace('/', "\\").to_ascii_lowercase())
            {
                return true;
            }
            if modified_boot_wim.is_some() && lower == wim_rel.to_ascii_lowercase() {
                return true;
            }
            if bypass && !iso_has_unattend && lower == "autounattend.xml" {
                return true;
            }
            false
        };
        // Real denominator: every byte actually copied to the
        // drive (extracted files + split parts + prepared
        // boot.wim), so the % never jumps or stalls at a fake
        // value during the one big install image.
        let mut copy_total: u64 = files
            .iter()
            .filter(|(rel, _)| !skip_rel(rel))
            .map(|f| f.1)
            .sum();
        for (part, _) in &split_parts {
            copy_total += std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
        }
        if let Some(work_wim) = &modified_boot_wim {
            copy_total += std::fs::metadata(work_wim).map(|m| m.len()).unwrap_or(0);
        }
        let mut copied: u64 = 0;
        let mut last_log_pct: u64 = 0;
        report(SinglePhase::Extract, 0, copy_total);
        let extract = extract_tree_filtered(src_root, &dest_root, &skip_rel, cancel, &mut |bytes| {
            copied += bytes;
            report(SinglePhase::Extract, copied, copy_total);
            let pct = if copy_total > 0 { copied * 100 / copy_total } else { 100 };
            if pct >= last_log_pct + 10 {
                last_log_pct = pct;
                log_line(log, &format!("Extracting ISO files... {pct}%"));
            }
        });
        if let Err(e) = extract {
            if is_cancelled_error(&e) {
                return Err(e);
            }
            return Err(format!(
                "{e}\nExtraction did not finish; the drive is not bootable yet. Run Single Write again."
            ));
        }
        // Split install parts into sources.
        if !split_parts.is_empty() {
            for (part, dest_dir) in &split_parts {
                let sources = dest_root.join(dest_dir);
                std::fs::create_dir_all(&sources)
                    .map_err(|e| format!("Cannot create {}: {e}", sources.display()))?;
                let name = part.file_name().unwrap_or_default();
                check_cancel(cancel)?;
                copy_file_chunked(part, &sources.join(name), cancel, &mut |bytes| {
                    copied += bytes;
                    report(SinglePhase::Extract, copied, copy_total);
                })
                .map_err(|e| if is_cancelled_error(&e) { e } else { format!("Cannot write {}: {e}", name.to_string_lossy()) })?;
            }
            log_line(log, "Split install image written (install.swm parts).");
        }
        if let Some(work_wim) = &modified_boot_wim {
            let dest = dest_root.join(wim_rel);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
            }
            check_cancel(cancel)?;
            copy_file_chunked(work_wim, &dest, cancel, &mut |bytes| {
                copied += bytes;
                report(SinglePhase::Extract, copied, copy_total);
            })
            .map_err(|e| if is_cancelled_error(&e) { e } else { format!("Cannot write prepared boot.wim: {e}") })?;
        }
        if bypass && !iso_has_unattend {
            write_file(&dest_root.join("autounattend.xml"), single_bypass_unattend(if prefix == "x86\\" || (iso_boot.efi_ia32 && !iso_boot.efi_x64) { "x86" } else { "amd64" }).as_bytes(), log)?;
        }
        write_file(&dest_root.join(SINGLE_MARKER), single_marker_content(file_name).as_bytes(), log)?;

        // ---- Legacy boot code: native PBR, then prove
        // sector 0 + PBR by reading them back (fix5) ----
        // Run BEFORE write_drive_icon_files so SHChangeNotify does
        // not prompt Explorer to open the volume right before locking.
        check_cancel(cancel)?;
        report(SinglePhase::Finish, 0, 2);
        if plan.legacy {
            letter = install_single_pbr_and_verify(snapshot, effective, src_root, &letter, partition, offset, part_size, log)?;
            dest_root = PathBuf::from(format!("{letter}:\\"));
            if iso_boot.legacy_windows {
                enable_bcd_testsigning(&dest_root, log);
            }
        }
        write_drive_icon_files(&dest_root, log)?;

        // ---- Verify Single files only ----
        check_cancel(cancel)?;
        if effective.verify_after_write {
            for rel in single_verify_paths(plan, iso_boot, prefix, wim_rel) {
                let path = dest_root.join(&rel);
                let ok = std::fs::metadata(&path).map(|m| m.is_file() && m.len() > 0).unwrap_or(false);
                if !ok {
                    return Err(format!(
                        "Verification failed: {} missing or incomplete. Run Single Write again to rewrite the drive.",
                        path.display()
                    ));
                }
            }
            if iso_boot.is_setup {
                let install_ok = ["install.wim", "install.esd", "install.swm"]
                    .iter()
                    .any(|n| dest_root.join(format!("{prefix}sources\\{n}")).is_file());
                if !install_ok {
                    return Err(
                        "Verification failed: install image missing after extraction. Run Single Write again to rewrite the drive."
                            .into(),
                    );
                }
            }
            log_line(log, "Single drive verified (one partition, boot files present).");
        }
        report(SinglePhase::Finish, 2, 2);
        progress(100, 5); // Done
        log_line(
            log,
            &format!("Done. This drive now boots {file_name} directly ({letter}:, one partition)."),
        );
        Ok(())
    }

    fn collect_tree_rel(root: &Path, rel_dir: &str, out: &mut Vec<(String, u64)>) -> Result<(), String> {
        let entries = std::fs::read_dir(root)
            .map_err(|e| format!("Cannot read {}: {e}", root.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("Cannot read ISO contents: {e}"))?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let rel = if rel_dir.is_empty() { name } else { format!("{rel_dir}\\{name}") };
            let meta = std::fs::symlink_metadata(&path)
                .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
            if meta.file_type().is_symlink() {
                continue;
            } else if meta.is_dir() {
                collect_tree_rel(&path, &rel, out)?;
            } else if meta.is_file() {
                out.push((rel, meta.len()));
            }
        }
        Ok(())
    }

    fn dism_path() -> Option<PathBuf> {
        let sysdir = raw::system_directory()?;
        let dism = sysdir.join("Dism.exe");
        if dism.is_file() { Some(dism) } else { None }
    }

    /// DISM with cooperative cancellation: the child is polled
    /// and killed on cancel (DISM prep runs before the erase, so
    /// killing it cannot harm the drive; temp files are removed
    /// by the caller). Output is captured as before.
    /// Best-effort discard of a mounted WIM image after an error or
    /// user cancel (always uses an uncancelled call so it actually runs).
    fn unmount_wim_discard(dism: &Path, mount_dir: &Path, log: Log) {
        log_line(log, "Cleaning up mounted boot.wim (DISM /Unmount-Image /Discard)...");
        let fresh: CancelFlag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let _ = run_dism_cancel(
            dism,
            &fresh,
            &[
                "/Unmount-Image".into(),
                format!("/MountDir:{}", mount_dir.display()),
                "/Discard".into(),
            ],
            log,
        );
    }

    fn run_dism_cancel(dism: &Path, cancel: &CancelFlag, args: &[String], log: Log) -> Result<(), String> {
        use std::io::Read;
        check_cancel(cancel)?;
        log_line(log, &format!("DISM {}", args.first().cloned().unwrap_or_default()));
        let mut child = hidden_command(dism)
            .args(args)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("DISM failed to start: {e}. Nothing was changed on the drive."))?;
        let mut stdout = child.stdout.take();
        let mut stderr = child.stderr.take();
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = stdout.take() {
                let _ = pipe.read_to_end(&mut buf);
            }
            buf
        });
        let err_reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = stderr.take() {
                let _ = pipe.read_to_end(&mut buf);
            }
            buf
        });
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if cancel_requested(cancel) {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = reader.join();
                        let _ = err_reader.join();
                        return Err(CANCELLED_ERROR.into());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
                Err(e) => {
                    let _ = reader.join();
                    let _ = err_reader.join();
                    return Err(format!("DISM failed: {e}. Nothing was changed on the drive."));
                }
            }
        };
        let out = reader.join().unwrap_or_default();
        let err = err_reader.join().unwrap_or_default();
        if !status.success() {
            let mut detail = meaningful_error_text(&String::from_utf8_lossy(&out));
            if detail.is_empty() {
                detail = meaningful_error_text(&String::from_utf8_lossy(&err));
            }
            return Err(format!(
                "DISM {} failed (exit code {}). Nothing was changed on the drive.\n{detail}",
                args.first().cloned().unwrap_or_default(),
                status.code().unwrap_or(-1)
            ));
        }
        Ok(())
    }

    fn collect_split_parts(temp: &Path) -> Result<Vec<PathBuf>, String> {
        let mut parts: Vec<PathBuf> = Vec::new();
        for entry in std::fs::read_dir(temp).map_err(|e| format!("Cannot read DISM output: {e}"))? {
            let entry = entry.map_err(|e| format!("Cannot read DISM output: {e}"))?;
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with("install") && name.ends_with(".swm") {
                if entry.metadata().map(|m| m.len()).unwrap_or(0) > FAT32_MAX_FILE_BYTES {
                    return Err("DISM produced a split part over 4 GB. Nothing was changed on the drive.".into());
                }
                parts.push(entry.path());
            }
        }
        parts.sort();
        if parts.is_empty() || !parts.iter().any(|p| p.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case("install.swm")).unwrap_or(false)) {
            return Err("DISM did not produce install.swm. Nothing was changed on the drive.".into());
        }
        Ok(parts)
    }

    fn single_temp_dir() -> Result<PathBuf, String> {
        let sysdir = raw::system_directory()
            .ok_or("Windows system directory not found; operation stopped.")?;
        let temp_root = sysdir.parent().map(|w| w.join("Temp")).unwrap_or_else(|| sysdir.join("Temp"));
        for ancestor in temp_root.ancestors() {
            match std::fs::symlink_metadata(ancestor) {
                Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
                _ => {
                    return Err(
                        "System temp folder is not a plain directory; operation stopped.".into(),
                    );
                }
            }
            if ancestor.parent().is_none() {
                break;
            }
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = temp_root.join(format!("BootraSingle-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&dir).map_err(|e| format!("Cannot create temp folder: {e}"))?;
        Ok(dir)
    }

    /// Partition step for Single: clear/initialize and create the
    /// ONE partition, letterless and unformatted.
    fn partition_single_disk(
        snapshot: &DiskSnapshot,
        settings: &Settings,
        log: Log,
    ) -> Result<(i64, u64, u64), String> {
        let disk = assert_disk_identity(snapshot, log)?;
        log_line(
            log,
            &format!("Writing USB drive: {} - disk {}", disk.friendly_name, disk.number.unwrap_or(-1)),
        );
        let out = ps_helper_for_disk(
            snapshot,
            "PartitionDisk",
            &[
                ("BOOTRA_DISK_NUMBER", snapshot.number.to_string()),
                ("BOOTRA_PARTITION_STYLE", settings.partition_style.as_str().into()),
                ("BOOTRA_LAYOUT", "Single".into()),
            ],
            "Create one partition on the USB drive",
            log,
        )?;
        let value = parse_json(&out, "partition result")?;
        let partition = value.i64_field("Partition");
        let offset = value.i64_field("Offset");
        let size = value.i64_field("Size");
        if partition <= 0 || offset != 1_048_576 || size <= 0 {
            return Err(format!(
                "Partitioning reported an unexpected layout (partition {partition} at {offset}, size {size}); operation stopped. Run Single Write again."
            ));
        }
        log_line(log, "One partition created for the whole drive.");
        Ok((partition, offset as u64, size as u64))
    }

    /// Format the one Single partition FAT32 once and assign its
    /// letter. Over 32 GB Windows refuses FAT32,
    /// so the format sectors are written raw (pure generation in
    /// lib.rs) and only the letter assignment uses PowerShell.
    fn format_single_partition(
        snapshot: &DiskSnapshot,
        _settings: &Settings,
        partition: i64,
        offset: u64,
        part_size: u64,
        _disk_size: i64,
        log: Log,
    ) -> Result<String, String> {
        assert_disk_identity(snapshot, log)?;
        if part_size <= 32 * 1024 * 1024 * 1024 {
            let out = ps_helper_for_disk(
                snapshot,
                "FormatPartitions",
                &[
                    ("BOOTRA_DISK_NUMBER", snapshot.number.to_string()),
                    ("BOOTRA_LAYOUT", "Single".into()),
                    ("BOOTRA_PARTITION", partition.to_string()),
                    ("BOOTRA_DATA_LABEL", DATA_VOLUME_LABEL.into()),
                ],
                "Format the drive FAT32 (once)",
                log,
            )?;
            let letter = parse_json(&out, "format result")?.str_field("Letter");
            if letter.len() != 1 || !letter.chars().all(|c| c.is_ascii_alphabetic()) {
                return Err("Unexpected drive letter after formatting; operation stopped. Run Single Write again.".into());
            }
            assert_letter_belongs_to_disk(&letter, snapshot.number, Some(partition), log)?;
            log_line(log, &format!("Drive formatted FAT32 once: {letter}:"));
            return Ok(letter);
        }
        // Raw FAT32 format for large drives.
        let layout = fat32_layout(part_size)
            .ok_or("This drive is too large or too small for a FAT32 Single partition.")?;
        let volume_id = (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as u32)
            .unwrap_or(0xB007))
            ^ 0xB007_AA55;
        assert_disk_identity(snapshot, log)?;
        let drive = raw::open_physical_drive(snapshot.number)
            .map_err(|e| format!("FAT32 format: {e}"))?;
        // Zero both FATs and the root cluster, then write the
        // generated format sectors.
        let fat_bytes = layout.fat_sectors * 512;
        let zero = vec![0u8; 1024 * 1024];
        let zero_region = |start: u64, len: u64| -> Result<(), String> {
            let mut done = 0u64;
            while done < len {
                let chunk = ((len - done).min(zero.len() as u64)) as usize;
                raw::write_at(&drive, offset + start + done, &zero[..chunk])
                    .map_err(|e| format!("FAT32 format: {e}"))?;
                done += chunk as u64;
            }
            Ok(())
        };
        zero_region(layout.reserved_sectors * 512, fat_bytes * 2)?;
        zero_region(
            (layout.reserved_sectors + 2 * layout.fat_sectors) * 512,
            layout.sectors_per_cluster * 512,
        )?;
        for (rel_offset, bytes) in fat32_format_writes(&layout, DATA_VOLUME_LABEL, volume_id) {
            raw::write_at(&drive, offset + rel_offset, &bytes)
                .map_err(|e| format!("FAT32 format: {e}"))?;
        }
        drop(drive);
        let letter = assign_letter(snapshot, partition, "Assign drive letter to the Single partition", log)?;
        log_line(log, &format!("Drive formatted FAT32 once: {letter}:"));
        Ok(letter)
    }

    /// Legacy MBR code for Single, written right after
    /// partitioning and BEFORE formatting (fix5), while no
    /// formatted volume exists - the same order Multi uses.
    /// Writing sector 0 raw while the volume was mounted let
    /// Windows' cached sector 0 win on flush: fix4 said Done
    /// but the drive hung at a blinking cursor. single_sector0
    /// also forces the active flag on this partition.
    fn install_single_mbr_code(
        snapshot: &DiskSnapshot,
        settings: &Settings,
        partition: i64,
        offset: u64,
        part_size: u64,
        log: Log,
    ) -> Result<(), String> {
        assert_disk_identity(snapshot, log)?;
        let layout = raw::partition_layout_native(snapshot.number)?;
        if layout.len() != 1 || layout[0].1 != offset as i64 {
            return Err("Legacy boot write stopped: partition layout changed. Run Single Write again.".into());
        }
        let _ = partition;
        let drive = raw::open_physical_drive(snapshot.number)
            .map_err(|e| format!("Legacy boot write: {e}"))?;
        let sector0 = raw::read_sectors(&drive, 0, 1)
            .map_err(|e| format!("Legacy boot write, reading sector 0: {e}"))?;
        let new_sector0 = single_sector0(&sector0, settings.partition_style, offset, part_size);
        raw::write_sectors(&drive, 0, &new_sector0)
            .map_err(|e| format!("Legacy boot write, sector 0: {e}"))?;
        let check = raw::read_sectors(&drive, 0, 1)
            .map_err(|e| format!("Legacy boot write, verifying sector 0: {e}"))?;
        if !single_sector0_ok(&check, offset) {
            return Err("Legacy boot sector verification failed. Run Single Write again.".into());
        }
        log_line(log, "Legacy MBR boot code written and verified (active partition set).");
        Ok(())
    }

    /// After extraction: install our native FAT32 PBR (stage 1
    /// in the boot sector, stage 2 in reserved sectors 2..5;
    /// loads BOOTMGR via its FAT chain). No bootsect.exe: the
    /// ISO copy launched from the letterless volume-GUID mount
    /// failed with os error 87 on KiA's machine (fix8). Written
    /// with the letter removed so Windows' cached sectors cannot
    /// revert them, then sector 0 + PBR + stage 2 are read back
    /// and proven before the letter is restored.
    fn install_single_pbr_and_verify(
        snapshot: &DiskSnapshot,
        settings: &Settings,
        _src_root: &Path,
        letter: &str,
        partition: i64,
        offset: u64,
        part_size: u64,
        log: Log,
    ) -> Result<String, String> {
        assert_letter_write_ready(snapshot, letter, partition, log)?;
        log_line(log, "Installing Legacy boot sector (native)...");
        // Lock + dismount BEFORE removing the letter and hold the
        // handle through the raw write: Windows blocks raw sector
        // writes to a mounted volume with error 5 (fix8 report),
        // letter removal alone does not unmount it.
        // The letter stays assigned; lock+dismount alone makes
        // the raw write legal and prevents cached-sector revert.
        // (Removing the letter via Storage while dismounted can
        // itself fail, and is unnecessary.)
        let volume_lock = raw::lock_and_dismount_volume(letter)?;
        let _ = partition;
        let install = (|| -> Result<(), String> {
            assert_disk_identity(snapshot, log)?;
            let drive = raw::open_physical_drive(snapshot.number)
                .map_err(|e| format!("Legacy boot install: {e}"))?;
            let existing = raw::read_sectors(&drive, offset / 512, 1)
                .map_err(|e| format!("Legacy boot install, reading partition boot sector: {e}"))?;
            let rsvd_sectors = u16::from_le_bytes([existing[14], existing[15]]);
            if rsvd_sectors < 6 {
                return Err(format!(
                    "FAT32 reserved sector count is {rsvd_sectors} (need at least 6 for the Legacy boot loader). Run Single Write again."
                ));
            }
            let backup_sec = u16::from_le_bytes([existing[50], existing[51]]);
            let pbr = single_pbr_sector(&existing, offset);
            raw::write_sectors(&drive, offset / 512, &pbr)
                .map_err(|e| format!("Legacy boot install, writing partition boot sector: {e}"))?;
            raw::write_sectors(&drive, offset / 512 + 2, &single_pbr_stage2_sectors())
                .map_err(|e| format!("Legacy boot install, writing boot stage 2: {e}"))?;
            if backup_sec >= 6 && backup_sec < rsvd_sectors {
                raw::write_sectors(&drive, offset / 512 + backup_sec as u64, &pbr)
                    .map_err(|e| format!("Legacy boot install, updating backup boot sector: {e}"))?;
            }
            let check = raw::read_sectors(&drive, offset / 512, 1)
                .map_err(|e| format!("Legacy boot verify, reading partition boot sector: {e}"))?;
            if !pbr_is_bootmgr_loader(&check) {
                return Err("Verification failed: the partition boot sector is not the Bootra bootmgr loader, so Legacy boot would hang. Run Single Write again.".into());
            }
            if backup_sec >= 6 && backup_sec < rsvd_sectors {
                let backup_check = raw::read_sectors(&drive, offset / 512 + backup_sec as u64, 1)
                    .map_err(|e| format!("Legacy boot verify, reading backup boot sector: {e}"))?;
                if backup_check != pbr {
                    return Err("Verification failed: backup boot sector readback mismatch. Run Single Write again.".into());
                }
            }
            let stage2 = raw::read_sectors(&drive, offset / 512 + 2, 4)
                .map_err(|e| format!("Legacy boot verify, reading boot stage 2: {e}"))?;
            if stage2 != single_pbr_stage2_sectors() {
                return Err("Verification failed: boot stage 2 readback mismatch. Run Single Write again.".into());
            }
            let sector0 = raw::read_sectors(&drive, 0, 1)
                .map_err(|e| format!("Legacy boot verify, reading sector 0: {e}"))?;
            drop(drive);
            if !single_sector0_ok(&sector0, offset) {
                log_line(log, "Sector 0 was reverted by Windows; rewriting Legacy MBR code...");
                install_single_mbr_code(snapshot, settings, partition, offset, part_size, log)?;
            }
            Ok(())
        })();
        drop(volume_lock); // unlock: volume remounts on next access
        match install {
            Ok(()) => {
                log_line(log, "Legacy boot chain verified (MBR code, active partition, native bootmgr boot sector).");
                Ok(letter.to_string())
            }
            Err(e) => Err(e),
        }
    }

    /// Windows 7 PE: the test-signed xHCI driver only loads with
    /// testsigning on in the BCD bootmgr reads.
    fn enable_bcd_testsigning(dest_root: &Path, log: Log) {
        let Some(sysdir) = raw::system_directory() else { return };
        let bcdedit = sysdir.join("bcdedit.exe");
        for rel in ["boot\\BCD", "efi\\microsoft\\boot\\BCD"] {
            let store = dest_root.join(rel);
            if !store.is_file() {
                continue;
            }
            let out = hidden_command(&bcdedit)
                .args(["/store", &store.to_string_lossy(), "/set", "{default}", "testsigning", "on"])
                .output();
            match out {
                Ok(o) if o.status.success() => {
                    log_line(log, &format!("Test-signing enabled in {rel} (Windows 7 USB 3.0 driver)."));
                }
                Ok(o) => {
                    let detail = meaningful_error_text(&String::from_utf8_lossy(&o.stderr));
                    log_line(log, &format!(
                        "Warning: could not enable test-signing in {rel} (exit {}): {detail}; Windows 7 USB 3.0 support may not load.",
                        o.status.code().unwrap_or(-1)
                    ));
                }
                Err(e) => {
                    log_line(log, &format!("Warning: could not run bcdedit for {rel} ({e}); Windows 7 USB 3.0 support may not load."));
                }
            }
        }
    }


    /// Copy one file in 1 MiB chunks, reporting bytes as they
    /// land so Single progress moves smoothly even inside the
    /// one big install image. Returns bytes copied.
    fn copy_file_chunked(
        from: &Path,
        to: &Path,
        cancel: &CancelFlag,
        progress: &mut dyn FnMut(u64),
    ) -> Result<u64, String> {
        use std::io::{Read, Write};
        let mut src = std::fs::File::open(from)
            .map_err(|e| format!("Cannot read {}: {e}", from.display()))?;
        let mut dst = std::fs::File::create(to)
            .map_err(|e| format!("Cannot write {}: {e}", to.display()))?;
        let mut buf = vec![0u8; 4 * 1024 * 1024];
        let mut done: u64 = 0;
        loop {
            // Checked every 1 MiB chunk: cancel lands within a
            // fraction of a second even inside install.wim.
            // Flash safety (KiA: cancel must not damage the
            // drive): never stop mid-chunk or mid-format; on
            // cancel the partial file is flushed and synced and
            // both handles close before returning, so the FAT32
            // filesystem stays consistent and the drive is
            // immediately reusable/removable. The partial file
            // itself is rewritten from scratch on the next Write.
            if cancel_requested(cancel) {
                let _ = dst.flush();
                let _ = dst.sync_all();
                drop(dst);
                drop(src);
                return Err(CANCELLED_ERROR.into());
            }
            let n = src
                .read(&mut buf)
                .map_err(|e| format!("Cannot read {}: {e}", from.display()))?;
            if n == 0 {
                break;
            }
            dst.write_all(&buf[..n])
                .map_err(|e| format!("Cannot write {}: {e}", to.display()))?;
            done += n as u64;
            progress(n as u64);
        }
        dst.flush()
            .map_err(|e| format!("Cannot write {}: {e}", to.display()))?;
        // No per-file sync_all: 908 files x forced flush made a
        // 3.4 GB extraction take ~11 minutes on KiA's flash.
        // Windows write-back cache handles durability; the boot
        // chain is read back and proven after extraction, and
        // cancel still flushes+closes before returning.
        Ok(done)
    }

    /// Copy src tree onto dest root with progress by bytes.
    /// Skips Bootra-owned names at the root so extraction can never
    /// clobber the marker, drive icon or boot mirror.
    fn extract_tree_filtered(
        src: &Path,
        dest: &Path,
        skip: &dyn Fn(&str) -> bool,
        cancel: &CancelFlag,
        progress: &mut dyn FnMut(u64),
    ) -> Result<(), String> {
        fn inner(
            src: &Path,
            dest: &Path,
            rel_dir: &str,
            skip: &dyn Fn(&str) -> bool,
            cancel: &CancelFlag,
            progress: &mut dyn FnMut(u64),
        ) -> Result<(), String> {
            let entries = std::fs::read_dir(src)
                .map_err(|e| format!("Cannot read {}: {e}", src.display()))?;
            for entry in entries {
                check_cancel(cancel)?;
                let entry = entry.map_err(|e| format!("Cannot read ISO contents: {e}"))?;
                let name = entry.file_name();
                let name_s = name.to_string_lossy().to_string();
                let rel = if rel_dir.is_empty() {
                    name_s.clone()
                } else {
                    format!("{rel_dir}\\{name_s}")
                };
                if skip(&rel) {
                    continue;
                }
                let from = entry.path();
                let to = dest.join(&name);
                let meta = std::fs::symlink_metadata(&from)
                    .map_err(|e| format!("Cannot read {}: {e}", from.display()))?;
                if meta.file_type().is_symlink() {
                    continue;
                } else if meta.is_dir() {
                    std::fs::create_dir_all(&to)
                        .map_err(|e| format!("Cannot create {}: {e}", to.display()))?;
                    inner(&from, &to, &rel, skip, cancel, progress)?;
                } else if meta.is_file() {
                    let n = copy_file_chunked(&from, &to, cancel, progress)
                        .map_err(|e| if is_cancelled_error(&e) { e } else { format!("Cannot extract {}: {e}", from.display()) })?;
                    if n != meta.len() {
                        return Err(format!(
                            "Extraction incomplete for {} (size mismatch).",
                            from.display()
                        ));
                    }
                    // Files on a mounted ISO are read-only and
                    // fs::copy carries that over; extracted Setup
                    // files must be writable (Rufus clears it too).
                    if let Ok(mut perm) = std::fs::metadata(&to).map(|m| m.permissions()) {
                        if perm.readonly() {
                            perm.set_readonly(false);
                            let _ = std::fs::set_permissions(&to, perm);
                        }
                    }
                }
            }
            Ok(())
        }
        inner(src, dest, "", skip, cancel, progress)
    }

    fn prepare_inner(snapshot: &DiskSnapshot, settings: &Settings, cfg_override: Option<&str>, log: Log) -> Result<Letters, String> {
        preflight_powershell(log)?;
        let disk = assert_disk_identity(snapshot, log)?;
        let check = settings_valid(settings, disk.size);
        if !check.ok {
            return Err(check.errors.join("\n"));
        }
        let partitioned = partition_target_disk(snapshot, settings, log)?;
        if settings.boot_mode != BootMode::Uefi {
            write_legacy_boot(
                snapshot,
                settings,
                partitioned.first_offset_bytes,
                log,
            )
            .map_err(|e| {
                format!(
                    "{e}\nThe drive now has two unformatted partitions with no drive letter, so it may not appear in Explorer. Run Prepare again to finish it."
                )
            })?;
        }
        let letters = format_partitions(snapshot, &partitioned, log).map_err(|e| {
            format!(
                "{e}\nThe drive was partitioned but formatting did not finish. Run Prepare again."
            )
        })?;
        // Data marker first: if a later boot-file write fails, the
        // layout + marker are intact, so Update really can repair
        // the drive without formatting, as the error below says.
        let data_result = (|| -> Result<(), String> {
            assert_letter_write_ready(snapshot, &letters.data, letters.data_partition, log)?;
            write_data_partition_files(&letters.data, log)
        })();
        if let Err(e) = data_result {
            let _ = hide_boot_partition(snapshot, letters.boot_partition, log);
            return Err(format!(
                "{e}\nThe drive is formatted but its marker file could not be written, so Update cannot repair it yet. Run Prepare again."
            ));
        }
        let write_result = (|| -> Result<(), String> {
            assert_letter_write_ready(snapshot, &letters.boot, letters.boot_partition, log)?;
            write_boot_partition_files(&letters.boot, &letters.data, settings, cfg_override, log)?;
            if settings.verify_after_write {
                assert_letter_write_ready(snapshot, &letters.boot, letters.boot_partition, log)?;
                assert_letter_write_ready(snapshot, &letters.data, letters.data_partition, log)?;
                verify_boot_files(&letters.boot, &letters.data, settings, cfg_override, log)?;
                let data_root = PathBuf::from(format!("{}:\\", letters.data));
                if read_marker_code(&data_root.join(DATA_MARKER)) != MarkerCode::Fixed {
                    return Err(
                        "Verification failed: Bootra marker code missing or wrong".into(),
                    );
                }
                verify_drive_icon_files(&data_root)?;
            }
            // Lock the mirror only now that verification has
            // read it back successfully (fix13).
            lock_data_mirror(&letters.data, log);
            Ok(())
        })();
        if let Err(e) = write_result {
            // Leave one visible drive even on failure; the marker is
            // already in place, so Update can repair without format.
            let _ = hide_boot_partition(snapshot, letters.boot_partition, log);
            return Err(format!(
                "{e}\nThe drive is formatted but its boot files are incomplete. Run Update boot files to repair it (no format needed)."
            ));
        }
        hide_boot_partition(snapshot, letters.boot_partition, log).map_err(|e| {
            format!(
                "{e}\nThe drive is fully prepared, but the boot partition could not be hidden, so two drives may show in Explorer. Run Update boot files to hide it."
            )
        })?;
        Ok(letters)
    }

    /// Update, in update_steps() order: rewrite only the boot
    /// partition files, settings and legacy boot code on an already
    /// prepared Bootra drive (exact fixed code verified first by
    /// find_prepared, before any write; pre-code old drives are
    /// refused, no migration). Never formats, never repartitions;
    /// on the data partition it rewrites only the marker file
    /// (preserving the fixed code) and the drive-icon files
    /// (bootra.ico + autorun.inf): copied ISOs and user files
    /// stay untouched.
    /// The legacy core image is written for the drive's real partition
    /// style, read from Windows - never the GUI selection, which on a
    /// GPT drive could otherwise overwrite the GPT entries. For the
    /// legacy write both drive letters are removed first (no
    /// lock/dismount), then only the data letter is restored - also
    /// when the write fails, so the data drive never stays hidden.
    /// The boot partition stays letterless.
    pub fn update_boot_files(
        snapshot: &DiskSnapshot,
        settings: &Settings,
        log: Log,
    ) -> Result<(), String> {
        let _guard = operation_guard()?;
        preflight_powershell(log)?;
        let disk = assert_disk_identity(snapshot, log)?;
        // Update never changes partition style, so the MBR size cap
        // (a Prepare rule) must not block updating a large GPT drive
        // while MBR happens to be selected in the GUI.
        let mut check_settings = settings.clone();
        check_settings.partition_style = PartitionStyle::Gpt;
        let check = settings_valid(&check_settings, disk.size);
        if !check.ok {
            return Err(check.errors.join("\n"));
        }
        let actual_style = PartitionStyle::parse(&disk.partition_style).ok_or_else(|| {
            format!(
                "Cannot update: Windows reports partition style '{}' for this drive, so the boot code location cannot be determined safely. Nothing was changed.",
                disk.partition_style
            )
        })?;
        let layout = find_prepared(snapshot, log, true)?;
        if let Some(letter) = &layout.data_letter {
            if PathBuf::from(format!("{letter}:\\bootra\\BootraSingle.env")).is_file() {
                return Err("This is a Single-mode drive: it boots its extracted Windows directly. Multi Update would replace that with the Multi menu, so nothing was changed. To change it, write it again in the Single tab (or Prepare it in Multi, which erases it).".into());
            }
        }
        if !layout.data_first {
            log_line(log, "Note: this drive uses the old layout (boot partition first). Update keeps it working for Windows 8/10/11, but Windows 7 cannot see the data partition in this layout. To install Windows 7, run Prepare again (it erases the drive; copy your ISO files back afterwards).");
        }
        let plan = update_plan(settings, actual_style);
        if let Some(note) = &plan.style_note {
            log_line(log, note);
        }
        if let Some(note) = &plan.legacy_note {
            log_line(log, note);
        }
        // Legacy write uses the real style, whatever the GUI selected.
        let effective = Settings {
            partition_style: plan.effective_style,
            ..*settings
        };
        let boot_letter = match &layout.boot_letter {
            Some(letter) => letter.clone(),
            None => assign_letter(
                snapshot,
                layout.boot_partition,
                "Assign temporary drive letter to boot partition",
                log,
            )?,
        };
        if let Err(e) = assert_letter_belongs_to_disk(
            &boot_letter,
            snapshot.number,
            Some(layout.boot_partition),
            log,
        ) {
            let _ = hide_boot_partition(snapshot, layout.boot_partition, log);
            return Err(e);
        }
        let letters = Letters {
            boot: boot_letter,
            // find_prepared(restoring) guarantees a data letter.
            data: layout.data_letter.clone().ok_or_else(data_letter_missing_error)?,
            boot_partition: layout.boot_partition,
            data_partition: layout.data_partition,
        };
        let files_result = (|| -> Result<(), String> {
            // Code already verified by find_prepared above; rewrite
            // the marker + drive-icon files first (only data writes), so the
            // fixed code is preserved even if a later step fails.
            assert_letter_write_ready(snapshot, &letters.data, letters.data_partition, log)?;
            write_marker_file(&letters.data, log)?;
            assert_letter_write_ready(snapshot, &letters.boot, letters.boot_partition, log)?;
            write_boot_partition_files(&letters.boot, &letters.data, settings, None, log)?;
            // Migrate old labels (v0.4.2 and earlier); label only.
            if layout.boot_label != BOOT_VOLUME_LABEL {
                set_volume_label(
                    snapshot,
                    &letters.boot,
                    letters.boot_partition,
                    BOOT_VOLUME_LABEL,
                    log,
                )?;
            }
            if layout.data_label != DATA_VOLUME_LABEL {
                set_volume_label(
                    snapshot,
                    &letters.data,
                    letters.data_partition,
                    DATA_VOLUME_LABEL,
                    log,
                )?;
            }
            if settings.verify_after_write {
                assert_letter_write_ready(snapshot, &letters.boot, letters.boot_partition, log)?;
                verify_boot_files(&letters.boot, &letters.data, settings, None, log)?;
                let data_root = PathBuf::from(format!("{}:\\", letters.data));
                if read_marker_code(&data_root.join(DATA_MARKER)) != MarkerCode::Fixed {
                    return Err(
                        "Verification failed: Bootra marker code missing or wrong".into(),
                    );
                }
                verify_drive_icon_files(&data_root)?;
            }
            lock_data_mirror(&letters.data, log);
            Ok(())
        })();
        if let Err(e) = files_result {
            // Boot files failed: hide the boot partition again, report.
            // Only the marker + drive-icon files were written on data,
            // which keeps its letter; ISOs were not touched.
            let hidden = hide_boot_partition(snapshot, letters.boot_partition, log);
            return match hidden {
                Ok(()) => Err(e),
                Err(hide_err) => Err(format!("{e}\nAlso: {hide_err}")),
            };
        }
        if !plan.write_legacy_code {
            hide_boot_partition(snapshot, letters.boot_partition, log)?;
            log_line(
                log,
                "Done. Boot files updated; your ISO files were kept and nothing was formatted.",
            );
            return Ok(());
        }
        // Legacy: remove BOTH letters, write raw, restore only data.
        // Our own working directory must not sit on either volume.
        let saved_cwd = std::env::current_dir().ok();
        // Never env temp_dir: TEMP/TMP may point at the target USB.
        // Use the Windows directory, verified off the selected disk.
        let safe_cwd = raw::system_directory()
            .and_then(|d| d.parent().map(|p| p.to_path_buf()))
            .filter(|d| {
                let letter = d.to_string_lossy().chars().next().unwrap_or(' ');
                letter.is_ascii_alphabetic()
                    && ps_helper(
                        "LetterDisk",
                        &[("BOOTRA_LETTER", letter.to_string())],
                        "Verify safe working directory is outside the selected disk",
                        log,
                    )
                    .map(|out| {
                        out.trim().split(',').next().unwrap_or("").trim().parse::<i64>().ok()
                            != Some(snapshot.number)
                    })
                    .unwrap_or(false)
            });
        if safe_cwd
            .as_ref()
            .map(|d| std::env::set_current_dir(d).is_err())
            .unwrap_or(true)
        {
            // Hide the boot partition again (v0.7.7): returning
            // here without it left the temporary boot-partition
            // drive letter visible in Explorer.
            let _ = hide_boot_partition(snapshot, layout.boot_partition, log);
            return Err(
                "Boot files were updated, but the Legacy boot code was not rewritten (could not move the working directory off the USB drive). Your ISO files were not touched."
                    .into(),
            );
        }
        if let Err(e) = remove_letter(
            snapshot,
            letters.boot_partition,
            "Remove boot partition drive letter before Legacy boot write",
            log,
        ) {
            if let Some(cwd) = &saved_cwd {
                let _ = std::env::set_current_dir(cwd);
            }
            // Same letter-leak guard as the safe_cwd path above:
            // a failed letter removal may leave it assigned.
            let _ = hide_boot_partition(snapshot, layout.boot_partition, log);
            return Err(format!(
                "{e}\nBoot files were updated, but the Legacy boot code was not rewritten. Your ISO files were not touched."
            ));
        }
        let data_removed = remove_letter(
            snapshot,
            letters.data_partition,
            "Remove data partition drive letter before Legacy boot write",
            log,
        );
        let write_result = match data_removed {
            Ok(()) => write_legacy_boot(snapshot, &effective, layout.first_offset_bytes, log),
            Err(e) => Err(e),
        };
        let restored = assign_letter_preferred(
            snapshot,
            letters.data_partition,
            &letters.data,
            "Restore data partition drive letter",
            log,
        );
        if let Some(cwd) = &saved_cwd {
            let _ = std::env::set_current_dir(cwd);
        }
        match (write_result, restored) {
            (Ok(()), Ok(letter)) => {
                log_line(
                    log,
                    &format!(
                        "Done. Boot files updated; your ISO files were kept and nothing was formatted. BOOTRA drive is {letter}:."
                    ),
                );
                Ok(())
            }
            (Ok(()), Err(e)) => Err(format!(
                "Boot files updated, but the data drive letter could not be restored: {e}"
            )),
            (Err(e), Ok(letter)) => Err(format!(
                "{e}\nBoot files were updated and your ISO files were not touched. BOOTRA drive is {letter}:."
            )),
            (Err(e), Err(restore_err)) => Err(format!(
                "{e}\nAlso: data drive letter could not be restored: {restore_err}"
            )),
        }
    }
}
pub use imp::{device_status, list_usb_disks, prepare, prepare_single, probe_bootra, relaunch_self, update_boot_files};
