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
# Every cmdlet below is module-qualified (Storage\..., Utility\...)
# and the parent passes a fixed system-only PSModulePath, so a
# planted module can never shadow a disk cmdlet (v0.7.6).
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
            $serOk = ("$($d.SerialNumber)".Trim() -ceq $env:BOOTRA_EXPECT_SERIAL.Trim())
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
        $disks = @(Storage\Get-Disk | Microsoft.PowerShell.Utility\Where-Object { $_.BusType -eq 'USB' } |
            Microsoft.PowerShell.Utility\Select-Object Number, UniqueId, SerialNumber, Size, BusType, FriendlyName, IsBoot, IsSystem, PartitionStyle)
        Microsoft.PowerShell.Utility\ConvertTo-Json -InputObject @($disks) -Depth 3
    }
    'GetDisk' {
        $disk = Storage\Get-Disk -Number ([int]$env:BOOTRA_DISK_NUMBER)
        $disk | Microsoft.PowerShell.Utility\Select-Object Number, UniqueId, SerialNumber, Size, BusType, FriendlyName, IsBoot, IsSystem, PartitionStyle |
            Microsoft.PowerShell.Utility\ConvertTo-Json -Depth 3
    }
    'PartitionDisk' {
        $number = [int]$env:BOOTRA_DISK_NUMBER
        $requestedStyle = $env:BOOTRA_PARTITION_STYLE
        function Ensure-DiskOnlineWritable {
            param([int]$DiskNumber, $Disk)
            $changed = $false
            try {
                if ($Disk.IsOffline) {
                    Storage\Set-Disk -Number $DiskNumber -IsOffline $false
                    $changed = $true
                }
                if ($Disk.IsReadOnly) {
                    Storage\Set-Disk -Number $DiskNumber -IsReadOnly $false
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
            Storage\Clear-Disk -Number $number -RemoveData -RemoveOEM -Confirm:$false
            $deadline = (Microsoft.PowerShell.Utility\Get-Date).AddSeconds(30)
            $stablePolls = 0
            while ((Microsoft.PowerShell.Utility\Get-Date) -lt $deadline -and -not $initialized) {
                try {
                    $disk = Ensure-DiskOnlineWritable -DiskNumber $number -Disk (Get-SafeUsbDisk -DiskNumber $number)
                } catch {
                    if ($_.Exception.Message -like 'Refusing to touch*' -or
                        $_.Exception.Message -like 'USB drive is offline*') {
                        throw
                    }
                    # Disk may briefly disappear or not be ready after clearing.
                    Start-Sleep -Milliseconds 500
                    continue
                }
                $lastStyle = "$($disk.PartitionStyle)"
                $lastPartitionCount = Get-DiskPartitionCount -DiskNumber $number
                if ($lastStyle -eq 'RAW' -and $lastPartitionCount -eq 0) {
                    try {
                        Storage\Initialize-Disk -Number $number -PartitionStyle $requestedStyle | Microsoft.PowerShell.Utility\Out-Null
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
                    Start-Sleep -Milliseconds 500
                }
            }
        }
        if (-not $initialized) {
            throw "USB drive could not be prepared for formatting: after clearing, partition style is '$lastStyle' with $lastPartitionCount partition(s) remaining (expected RAW, or '$requestedStyle' with no partitions). Unplug and reconnect the drive, then try again."
        }
        $disk = Ensure-DiskOnlineWritable -DiskNumber $number -Disk (Get-SafeUsbDisk -DiskNumber $number)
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
            Storage\Set-Partition -DiskNumber $number -PartitionNumber $bootPart.PartitionNumber -IsActive $true
        }
        # Windows must not have auto-assigned letters; remove any it did
        # and verify both partitions are letterless before returning.
        foreach ($created in @($bootPart, $dataPart)) {
            $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $created.PartitionNumber
            $letter = "$($part.DriveLetter)"
            if ($letter -match '^[A-Za-z]$') {
                Storage\Remove-PartitionAccessPath -DiskNumber $number -PartitionNumber $part.PartitionNumber -AccessPath "$letter`:\"
                $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $created.PartitionNumber
                if ("$($part.DriveLetter)" -match '^[A-Za-z]$') {
                    throw "Drive letter $($part.DriveLetter): could not be removed from new partition $($part.PartitionNumber)"
                }
            }
        }
        $bootPart = Storage\Get-Partition -DiskNumber $number -PartitionNumber $bootPart.PartitionNumber
        $dataPart = Storage\Get-Partition -DiskNumber $number -PartitionNumber $dataPart.PartitionNumber
        [PSCustomObject]@{ BootPartition = $bootPart.PartitionNumber; DataPartition = $dataPart.PartitionNumber; BootOffset = [int64]$bootPart.Offset; DataOffset = [int64]$dataPart.Offset } | Microsoft.PowerShell.Utility\ConvertTo-Json
    }
    'FormatPartitions' {
        # Format the two letterless partitions created by PartitionDisk
        # (after the legacy boot code was written), then assign letters.
        # Storage\Format-Volume -Partition formats a new volume on an existing
        # partition without needing a drive letter (Microsoft docs; the
        # Windows To Go procedure uses exactly this order).
        $number = [int]$env:BOOTRA_DISK_NUMBER
        Get-SafeUsbDisk -DiskNumber $number | Microsoft.PowerShell.Utility\Out-Null
        $bootPart = Storage\Get-Partition -DiskNumber $number -PartitionNumber ([int]$env:BOOTRA_BOOT_PARTITION)
        $dataPart = Storage\Get-Partition -DiskNumber $number -PartitionNumber ([int]$env:BOOTRA_DATA_PARTITION)
        # Boot partition is 50 MiB (v0.7.2): pin a 512-byte
        # allocation unit so the FAT32 cluster count stays above
        # the 65525-cluster FAT32 minimum (~100k clusters here).
        Storage\Format-Volume -Partition $bootPart -FileSystem FAT32 -AllocationUnitSize 512 -NewFileSystemLabel $env:BOOTRA_BOOT_LABEL -Confirm:$false | Microsoft.PowerShell.Utility\Out-Null
        Storage\Format-Volume -Partition $dataPart -FileSystem NTFS -NewFileSystemLabel $env:BOOTRA_DATA_LABEL -Confirm:$false | Microsoft.PowerShell.Utility\Out-Null
        function Get-AssignedLetter {
            param([int]$PartitionNumber)
            $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $PartitionNumber
            $letter = "$($part.DriveLetter)"
            if ($letter -notmatch '^[A-Za-z]$') {
                Add-PartitionAccessPath -DiskNumber $number -PartitionNumber $PartitionNumber -AssignDriveLetter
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
        [PSCustomObject]@{ BootLetter = $bootLetter; DataLetter = $dataLetter } | Microsoft.PowerShell.Utility\ConvertTo-Json
    }
    'Partitions' {
        # All partitions, including the hidden letterless boot partition.
        $number = [int]$env:BOOTRA_DISK_NUMBER
        Get-SafeUsbDisk -DiskNumber $number | Microsoft.PowerShell.Utility\Out-Null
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
            $result += [PSCustomObject]@{
                DriveLetter = $letter
                AccessPath = $accessPath
                DiskNumber = $part.DiskNumber
                PartitionNumber = $part.PartitionNumber
                Label = if ($volume) { "$($volume.FileSystemLabel)" } else { "" }
                FileSystem = if ($volume) { "$($volume.FileSystem)" } else { "" }
                Size = [int64]$part.Size
                Offset = [int64]$part.Offset
            }
        }
        Microsoft.PowerShell.Utility\ConvertTo-Json -InputObject @($result) -Depth 3
    }
    'AssignLetter' {
        # Temporarily give the hidden boot partition a drive letter (update).
        $number = [int]$env:BOOTRA_DISK_NUMBER
        $partition = [int]$env:BOOTRA_PARTITION_NUMBER
        Get-SafeUsbDisk -DiskNumber $number | Microsoft.PowerShell.Utility\Out-Null
        $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $partition
        $letter = "$($part.DriveLetter)"
        if ($letter -notmatch '^[A-Za-z]$') {
            $preferred = "$env:BOOTRA_PREFERRED_LETTER"
            $assigned = $false
            if ($preferred -match '^[A-Za-z]$') {
                try {
                    Add-PartitionAccessPath -DiskNumber $number -PartitionNumber $partition -AccessPath "$preferred`:\" -ErrorAction Stop
                    $assigned = $true
                } catch { $assigned = $false }
            }
            if (-not $assigned) {
                Add-PartitionAccessPath -DiskNumber $number -PartitionNumber $partition -AssignDriveLetter
            }
            $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $partition
            $letter = "$($part.DriveLetter)"
        }
        if ($letter -notmatch '^[A-Za-z]$') {
            throw "Could not assign a drive letter to partition $partition"
        }
        Microsoft.PowerShell.Utility\Write-Output $letter
    }
    'RemoveLetter' {
        # Hide a partition from Explorer by removing its drive letter.
        $number = [int]$env:BOOTRA_DISK_NUMBER
        $partition = [int]$env:BOOTRA_PARTITION_NUMBER
        Get-SafeUsbDisk -DiskNumber $number | Microsoft.PowerShell.Utility\Out-Null
        $part = Storage\Get-Partition -DiskNumber $number -PartitionNumber $partition
        # Remove only the drive-letter access path. Folder mount
        # points the user created are theirs and stay untouched.
        foreach ($accessPath in @($part.AccessPaths)) {
            if ("$accessPath" -match '^[A-Za-z]:\\$') {
                Storage\Remove-PartitionAccessPath -DiskNumber $number -PartitionNumber $partition -AccessPath "$accessPath"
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
        Get-SafeUsbDisk -DiskNumber $number | Microsoft.PowerShell.Utility\Out-Null
        $part = Storage\Get-Partition -DriveLetter $env:BOOTRA_LETTER
        if ($part.DiskNumber -ne $number) {
            throw "Drive $($env:BOOTRA_LETTER): does not belong to the selected disk"
        }
        if ($env:BOOTRA_PARTITION_NUMBER -and $part.PartitionNumber -ne [int]$env:BOOTRA_PARTITION_NUMBER) {
            throw "Drive $($env:BOOTRA_LETTER): is not the expected partition"
        }
        Storage\Set-Volume -DriveLetter $env:BOOTRA_LETTER -NewFileSystemLabel $env:BOOTRA_LABEL
        $volume = Storage\Get-Volume -DriveLetter $env:BOOTRA_LETTER
        if ("$($volume.FileSystemLabel)" -ne $env:BOOTRA_LABEL) {
            throw "Volume label did not change to $($env:BOOTRA_LABEL)"
        }
    }
    'LetterDisk' {
        $part = Storage\Get-Partition -DriveLetter $env:BOOTRA_LETTER
        Microsoft.PowerShell.Utility\Write-Output "$($part.DiskNumber),$($part.PartitionNumber)"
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
        let out = ps_helper("ListDisks", &[], "List USB disks", log)?;
        let disks: Vec<DiskInfo> = json_array(&out, "disk list")?
            .iter()
            .map(DiskInfo::from_json)
            .filter(|d| {
                disk_safety(d).ok
                    && (!d.unique_id.trim().is_empty() || !d.serial_number.trim().is_empty())
            })
            .collect();
        Ok(disks)
    }

    fn get_disk(number: i64, log: Log) -> Result<DiskInfo, String> {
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
        let current = get_disk(snapshot.number, log)?;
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
        log: Log,
    ) -> Result<(), String> {
        let boot_root = PathBuf::from(format!("{boot_letter}:\\"));
        let data_root = PathBuf::from(format!("{data_letter}:\\"));
        if settings.boot_mode != BootMode::Legacy {
            // shim as the fallback loader; it chainloads grubx64.efi and
            // offers MOK enrollment. With Secure Boot off it just works.
            write_file(&rel(&boot_root, "EFI\\Boot\\bootx64.efi"), SHIM_X64, log)?;
            write_file(&rel(&boot_root, "EFI\\Boot\\grubx64.efi"), GRUB_X64, log)?;
            write_file(&rel(&boot_root, "EFI\\Boot\\mmx64.efi"), MM_X64, log)?;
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
            write_file(
                &rel(root, "bootra\\grub.cfg"),
                grub_cfg_content(settings).as_bytes(),
                log,
            )?;
        }
        // Keep the data-partition mirror out of the user's way:
        // hidden+system folders, like the drive-icon files.
        for folder in ["bootra", "boot"] {
            let path = data_root.join(folder);
            if path.is_dir() {
                set_file_attributes(&path, 0x2 | 0x4)?;
                lock_data_folder(&path, log);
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
        }
        Ok(())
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
        let read_layout = || -> Result<Vec<(i64, i64, i64)>, String> {
            let out = ps_helper_for_disk(
                snapshot,
                "Partitions",
                &[("BOOTRA_DISK_NUMBER", snapshot.number.to_string())],
                "Re-read partitions before Legacy boot write",
                log,
            )?;
            let mut layout: Vec<(i64, i64, i64)> = json_array(&out, "partition layout")?
                .iter()
                .map(PartitionInfo::from_json)
                .map(|p| (p.partition_number, p.offset, p.size))
                .collect();
            layout.sort();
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
        NotBootra,
        MarkerMissing,
        WrongCode,
        DataLetterMissing,
        Other(String),
    }

    impl FindPreparedError {
        fn message(&self) -> String {
            match self {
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
            Ok(_) => BootraProbe::Prepared,
            Err(FindPreparedError::DataLetterMissing) => {
                BootraProbe::PreparedDataLetterMissing
            }
            Err(FindPreparedError::MarkerMissing) => BootraProbe::MarkerMissing,
            Err(FindPreparedError::WrongCode) => BootraProbe::WrongCode,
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
    fn verify_boot_files(
        boot_letter: &str,
        data_letter: &str,
        settings: &Settings,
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
            checks.push((rel(&boot_root, "EFI\\Boot\\bootx64.efi"), SHIM_X64.to_vec()));
            checks.push((rel(&boot_root, "EFI\\Boot\\grubx64.efi"), GRUB_X64.to_vec()));
            checks.push((
                rel(&boot_root, "EFI\\Boot\\bootia32.efi"),
                GRUB_IA32.to_vec(),
            ));
            checks.push((rel(&boot_root, "EFI\\Boot\\mmx64.efi"), MM_X64.to_vec()));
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
        }
        for (path, expected) in checks {
            // Full content compare, not just size: same-size
            // corruption or a swapped file must fail verification.
            let actual = std::fs::read(&path).unwrap_or_default();
            // Direct byte compare (v0.7.7): hashing both sides
            // copied and SHA-256'd ~14 MB of embedded constants
            // on every verify for no benefit - `expected` is
            // already in memory, equality is the exact check.
            if actual != expected {
                return Err(format!(
                    "Verification failed: {} missing or incomplete",
                    path.display()
                ));
            }
        }
        let cfg = std::fs::read_to_string(rel(&boot_root, "bootra\\grub.cfg"))
            .map_err(|e| format!("Verification failed: cannot read grub.cfg: {e}"))?;
        if cfg != grub_cfg_content(settings) {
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
            ("bootra\\grub.cfg", grub_cfg_content(settings).into_bytes()),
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
            let actual = std::fs::read(&path).unwrap_or_default();
            if actual != expected {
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
            write_boot_partition_files(&letters.boot, &letters.data, settings, log)?;
            if settings.verify_after_write {
                assert_letter_write_ready(snapshot, &letters.boot, letters.boot_partition, log)?;
                assert_letter_write_ready(snapshot, &letters.data, letters.data_partition, log)?;
                verify_boot_files(&letters.boot, &letters.data, settings, log)?;
                let data_root = PathBuf::from(format!("{}:\\", letters.data));
                if read_marker_code(&data_root.join(DATA_MARKER)) != MarkerCode::Fixed {
                    return Err(
                        "Verification failed: Bootra marker code missing or wrong".into(),
                    );
                }
                verify_drive_icon_files(&data_root)?;
            }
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
        log_line(
            log,
            &format!(
                "Done. Copy your Windows ISO files onto the BOOTRA drive ({}:, root folder).",
                letters.data
            ),
        );
        log_line(log, "Secure Boot must be off in the PC BIOS.");
        Ok(())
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
            write_boot_partition_files(&letters.boot, &letters.data, settings, log)?;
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
                verify_boot_files(&letters.boot, &letters.data, settings, log)?;
                let data_root = PathBuf::from(format!("{}:\\", letters.data));
                if read_marker_code(&data_root.join(DATA_MARKER)) != MarkerCode::Fixed {
                    return Err(
                        "Verification failed: Bootra marker code missing or wrong".into(),
                    );
                }
                verify_drive_icon_files(&data_root)?;
            }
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
pub use imp::{device_status, list_usb_disks, prepare, probe_bootra, relaunch_self, update_boot_files};
