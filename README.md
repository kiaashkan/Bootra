# Bootra

**Prepare a USB drive. Copy ISO files onto it. Boot and install.**

Bootra prepares a flash drive for booting once. After that you simply copy
your `.iso` files onto the drive in Explorer - there is no ISO
selection inside the app. At boot, a menu lists the ISO files on the drive
and boots the one you pick. Each ISO is inspected by its contents at
boot-menu time and routed automatically - there is no per-app support
list to maintain:

- **Windows install ISO** (carries `setup.exe` and/or an install image
  `sources/install.wim|esd|swm`): starts Windows Setup, with the ISO
  mounted for it.
- **Generic WinPE/recovery ISO** (a `boot.wim` but no Windows Setup -
  partition, backup, recovery and similar tools): boots its own WinPE
  shell unmodified, exactly as the tool expects.
- **Non-bootable ISO** (no `boot.wim`, e.g. a data or driver-pack ISO):
  listed as "(not bootable)"; selecting it explains why and returns to
  the menu.

Windows 10 ISO boot to Setup is proven on real hardware (UEFI and
Legacy BIOS). Windows 7 is handled architecturally (see below) but
its end-to-end hardware retest is still pending - see Status and
COMPATIBILITY.md for the full matrix.

## How to use

1. Run `Bootra.exe` (portable, no installer; it asks for administrator
   rights, which formatting a USB drive requires).
2. Select the USB drive and click **Start**. A confirmation
   dialog shows the drive and asks if you are sure you want to format it;
   everything on the drive is erased.
3. Copy your Windows install or WinPE recovery ISO files onto the
   **BOOTRA** drive - the root folder or any folder on it (nested
   up to five folders deep); the boot menu finds them all.
4. Boot the PC from the USB drive and pick an ISO in the menu.

**Secure Boot must be off in the PC BIOS.** The boot menu is GRUB, which
Microsoft does not sign; with Secure Boot on, most PCs will refuse it.
Turning Secure Boot off is the supported path. The drive also carries
shim/MokManager (64-bit UEFI only), but the bundled MokManager
(`mmx64.efi`) is not signed, so MOK key enrollment under Secure Boot
cannot be relied on and is not a supported alternative.

## Updating without formatting

To change boot settings (menu timeout, Windows 11 bypass, boot mode) or
refresh the boot files on a drive Bootra already prepared, select the
drive, choose the settings, and click
**Update**. Update rewrites the
hidden boot partition, the Legacy boot code, the marker file
(preserving its fixed code) and the drive-icon files; your ISO
files and other files are kept
and nothing is formatted.

Partition style (MBR/GPT) cannot change during an update; that needs
**Start**, which erases the drive. The Update button is
enabled only when the selected drive carries Bootra's fixed code:
Prepare writes one constant code (the same on every drive and every
version) into the `BootraCopyMode.txt` marker, and selecting a drive
checks its partition layout and that exact code read-only. If the
code is not seen - plain, Ventoy, Rufus, blank, or a drive prepared
by an older Bootra version before the code existed - Update stays
disabled; run Prepare again (erases the drive) to give it the code.
There is no legacy migration.

## Settings

- Partition style: MBR or GPT (Prepare only; Update keeps the drive's style)
- Boot mode: UEFI + Legacy, UEFI only, or Legacy only
- Boot menu timeout in seconds (0 = wait for your choice, max 120)
- Optional Windows 11 TPM / Secure Boot / RAM / CPU / Storage check bypass (off by default). Note: Windows 11 24H2 and later also require a CPU with SSE4.2/POPCNT; that cannot be bypassed.
- Verify drive after writing (on by default)

The drive gets a large NTFS partition first (label BOOTRA, for your ISO
files) and a small hidden FAT32 boot partition second (50 MB, no drive
letter), so Explorer shows one drive only. Data-first is required for
Windows 7, which mounts only the first partition of removable USB
media. ISO files over 4 GB are fine; nothing is extracted or split.
Drives prepared by older versions have no fixed code, so Update
stays disabled for them; run Prepare again (erases the drive) -
which also migrates the old boot-first layout that Windows 7 cannot
use.

## Safety

Formatting the wrong disk is the one unforgivable mistake for a tool like
this, so Bootra is built around preventing it:

- Only USB-bus disks are listed. Internal and system disks never appear.
- Immediately before formatting, the target disk's identity (number, size,
  serial) is re-checked against your selection; any mismatch aborts.
- Formatting requires confirming a dialog that shows the disk model, size
  and serial and warns that everything will be erased.
- Legacy boot code is written only to the identity-verified USB disk,
  preserving its partition table.
- Any failed step stops the operation and is recorded in `Bootra.log`.

## Notes

- In Windows Setup's PE there is no command window: a small GUI helper
  mounts the ISO and starts Setup, and when Setup closes it asks
  whether to restart or shut down (or start Setup again). Errors
  are shown in a dialog with the same choice.
- Generic WinPE/recovery ISOs boot with their own shell untouched;
  Bootra injects nothing into them. The ISO file itself is not
  mounted in that mode, so a tool that expects extra files elsewhere
  in its ISO (outside `boot.wim`) will not see them - self-contained
  WinPE tools work, tools with external program folders may open
  with those programs missing. Linux ISOs are not supported.

- Do not rename the `BootraCopyMode.txt` marker or the `bootra` folder on
  the boot partition; the boot menu finds the drive by them.
- Windows 7: any USB port works by design (x64; the 32-bit
  xHCI package is incomplete upstream - its INF also references
  xhcihlpr.sys, which is not bundled - so Win7 x86 on a USB 3.0
  port is unproven). Windows 7 PE has no
  USB 3.0 (xHCI) driver, so the helper loads a bundled generic
  xHCI driver (xHCI98, GPL) before looking for the drive, stages
  it into the installed Windows, and - on 64-bit, where that
  driver is test-signed - enables test-signing mode in the
  installed system so USB 3.0 keeps working (you can turn it off
  with `bcdedit /set testsigning off` after installing a signed
  vendor driver). The helper needs only the data partition; the
  selected ISO identity is passed inside WinPE. Windows 7 UEFI
  boot requires CSM enabled in firmware (Microsoft requirement;
  pure-UEFI firmware cannot boot Windows 7 - use Legacy mode).
  Windows 7 Setup cannot see NVMe target disks without
  slipstreamed updates (KB2990941/KB3087873) in the ISO.
- Booting an ISO loads its `boot.wim` into RAM; 2 GB RAM or more is
  recommended.

## Bundled components and licenses

Bootra writes these open-source components to the USB boot partition:

- GRUB 2.12 (boot menu) - GNU GPL v3 or later. The Legacy image embeds
  linux16 with its initrd address cap raised from 0x37FFFFFF to
  0x7FFFFFFF so large boot.wim files can load on PCs whose memory map
  is fragmented below 896 MiB. All images embed a patched progress
  module (source in `grub/progress.c`) that draws a filling bar with
  the correct boot.wim loading percentage and speed; the stock module
  measured against the whole ISO size and topped out near 10%.
  The x86_64-efi module is built with -mcmodel=large like stock
  GRUB (all R_X86_64_64 relocations); v0.4.9 omitted it and real
  firmware that loaded GRUB high failed with "relocation out of
  range".
- wimboot 2.9.0 (boots `boot.wim`), with the EFI LoadFile2 initrd
  patch (ipxe/wimboot PR #49) so GRUB can pass `boot.wim` to it
  under UEFI - GNU GPL v2
- shim 16.1 + MokManager (bundled for the Secure Boot chain, but the
  bundled `mmx64.efi` is unsigned, so MOK enrollment under Secure
  Boot is not a supported path - turn Secure Boot off) - BSD 2-Clause
- ImDisk 2.1.2 (ISO mount driver for the Windows 7 PE path, where
  there is no native ISO mount) - GNU GPL v2
- xHCI98 3.6.0.0 generic USB 3.0 host controller driver (embedded
  in the WinPE helper; loaded only in old WinPE without an inbox
  USB 3.0 driver) - GNU GPL v2 or later

Full license texts are in the `LICENSES/` folder of the source
repository, with Bootra's GRUB modifications documented there. No Microsoft files are bundled; the Windows boot files come from
your own ISO at boot time.

## Status

v0.7.4 - full audit fixes: Update refuses layouts with extra/tiny/
overlapping partitions, elevated writes refuse junctions/symlinks,
MBR on drives over 2 TB is refused before erasing, the data-partition
mirror is fully hash-verified (not just grub.cfg/wimboot/grubenv),
Legacy drivemap swaps only when the USB drive is hd0, removing a
drive letter no longer deletes user folder mount points, the WinPE
helper suppresses critical-error dialogs and stages the Windows 7
USB 3.0 driver even on "Try again", and selection is not preserved
across a refresh for drives with no serial/unique ID. The HP mini PC
Legacy fix from v0.7.3 is still unproven on that hardware.
v0.7.3 - HP mini PC Legacy fix: on an HP mini PC the Legacy
boot stopped at a black screen with a blinking cursor (same
failure as Ventoy there). The boot partition sits at the end
of the disk (data partition first, for Windows 7), and some
BIOSes cannot read that far in Legacy mode, so GRUB hung
searching for its config there. Prepare/Update now also write
the boot files into a hidden bootra folder on the data
partition (start of disk); GRUB searches partitions in order
and loads from there, so Legacy never has to read the last
partition. The boot menu also forces a plain text console
(terminal_output console, gfxmode/gfxpayload=text) instead of
a graphics mode some firmware shows as black. Update suffices
on an existing Bootra drive - ISOs are kept, nothing is
formatted. Secure Boot must still be off, and on HP machines
Legacy Support must be enabled in BIOS setup for Legacy boot.
v0.7.2 - smaller boot partition: Start now creates a 50 MB
hidden FAT32 boot partition instead of 256 MB (boot files use
only about 2.6 MB; 50 MB is a valid FAT32 volume with the
512-byte allocation unit Bootra pins when formatting). Drives
prepared by older versions keep their 256 MB boot partition and
still update normally - Update never repartitions. To shrink an
existing drive's boot partition, run Start again (erases the
drive, copy your ISOs back afterwards).
v0.7.1 - transparent logo everywhere: the exe/window/modal icon
and the drive icon written by Prepare/Update are the new
transparent multi-size .ico (16-256px, alpha), and the GUI
header logo is alpha-blended from the transparent artwork
instead of a white-background bitmap, so it sits correctly on
any background. Button labels are shorter: **Start**
and **Update** (keep ISOs - no format), with a short update
confirmation. Boot modes and partition styles are unchanged:
every MBR/GPT x UEFI/Legacy/Both combination stays selectable.
v0.7.0 - drive-icon fix: autorun.inf now uses the canonical
Icon=bootra.ico,0 / Label=Bootra form and bootra.ico is rebuilt
in the standard layout (BMP entries below 256px, PNG only at
256px) after Explorer kept the default drive icon with v0.6.9.
Prepare/Update also notify Explorer (SHChangeNotify) so the
logo appears without unplugging the drive. The busy progress
timer now repaints only the progress track instead of the whole
window, fixing the flicker/shaking during a format.
v0.6.9 - black + gold theme matching the new Bootra logo: accent
gold (#E8A020, hover/pressed #C47F0A, selection tint #FDF3E0)
replaces indigo everywhere in the GUI; the primary button now has
black text on gold. The logo is shown in the header beside the
title and embedded as the exe/window icon (multi-size .ico).
Prepare and Update also write the logo to the drive itself
(bootra.ico + autorun.inf with icon/label only, both
hidden+system) so Explorer shows it as the drive icon.
Layout, settings and boot behaviour unchanged.
v0.6.8 - new accent color: deep indigo (#4338CA, hover/pressed
#3730A3) replaces the old teal everywhere in the GUI (primary
button, switches, focus rings, dropdown selection, progress);
danger red for the format confirmation is unchanged. Layout and
function unchanged.
v0.6.7 - ISO files are detected in any folder: the boot menu (and
the WinPE helper's fallback scan) search the root and every folder
nested up to five levels deep, any folder name, any .iso extension
case, names with spaces; deleted/system folders ($RECYCLE.BIN,
System Volume Information) are skipped, and menu entries show the
folder path. Before, only the root and a literal ISO folder were
scanned, so an ISO inside any other folder never appeared.
v0.6.6 - fixed-code gate: Prepare writes one constant code into the
marker file (same every drive/version); Update is enabled only when
that exact code is seen on the selected drive (strict layout too,
letterless data read via volume GUID path, engine re-verifies before
any write, Update rewrites the marker preserving the code). No
legacy migration: pre-code drives stay disabled until re-Prepared.
v0.6.5 - the Update button is enabled only for a drive Bootra
prepared earlier: selecting a drive runs a read-only probe (strict
partition layout + marker file, no writes, no drive-letter changes)
and Update stays greyed out for plain/Ventoy/Rufus/blank drives,
while probing, and whenever the list is stale. v0.6.4 - every
mode/setting combination audited (Prepare/Update x
UEFI-only/Legacy-only/Both x MBR/GPT x timeout/bypass/verify, and
all boot-mode transitions): the boot menu config now depends only
on the timeout, the menu entry re-derives the data device at entry
time and rebuilds the ISO path (captured device names are never
trusted), a failed stage can no longer fall through to the loading
screen, GPT drives get a real ESP partition type, and ARM64-only
ISOs are explained instead of failing inside wimboot. v0.6.3 - no
more flashing cmd windows during Prepare/Update:
every child process (PowerShell helper, the ~16 bcdedit calls that
generate the Windows 7 testsigning BCD) now starts hidden via one
hidden_command path (CREATE_NO_WINDOW); previously bcdedit lacked
the flag and each call opened a visible console. v0.6.2 - ImDisk service created/started via the Service Control
Manager API (sc.exe does not exist in Windows 7 install PE; that
left the ISO mount driver unregistered, imdisk.exe exit 4), power
fallback via ExitWindowsEx instead of shutdown.exe, USB 3.0 driver
also staged into the offline image (offlineServicing) so it
survives Setup reboots. v0.6.1 - data partition first (Windows 7 removable-media limit),
helper needs no boot partition (selected ISO passed inside WinPE,
scan fallback, volume diagnostic in error dialogs), bundled generic
USB 3.0 driver for Windows 7 PE on any port with testsigning BCD
generated by the host's bcdedit, driver staged into the installed
Windows. Logic tests pass (`cargo test` in `rust/`); both helpers'
imports verified Windows-7-only. Proven on hardware so far:
Prepare/Update, menu/ISO scan, Windows 7 and Windows 10 boot in
both Legacy and UEFI on a Lenovo G580 (v0.6.2, data-first layout).
Pending hardware retest: v0.6.7 ISO-in-folder detection, v0.6.6 fixed-code gate, v0.6.4 UEFI-only update path, Windows 11,
recovery ISOs, GPT prepare.
Full matrix: COMPATIBILITY.md. Test on a spare flash drive first.
