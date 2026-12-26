# Bootra

**Two modes: Multi and Single. One portable app.**

**Multi** prepares a flash drive for booting once. After that you simply copy
your `.iso` files onto the drive in Explorer. At boot, a menu lists the ISO
files on the drive and boots the one you pick.

**Single** works like Rufus: select one ISO inside the app and Bootra writes
it to the drive as a single partition - the ISO's files are extracted onto
the drive and it boots that Windows directly, with no menu. The two tabs
are fully independent; each keeps its own drive selection and settings. Each ISO is inspected by its contents at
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

## How to use (Multi)

1. Run `Bootra.exe` (portable, no installer; it asks for administrator
   rights, which formatting a USB drive requires).
2. Select the USB drive and click **Start**. A confirmation
   dialog shows the drive and asks if you are sure you want to format it;
   everything on the drive is erased.
3. Copy your Windows install or WinPE recovery ISO files onto the
   **BOOTRA** drive - the root folder or any folder on it (nested
   up to five folders deep); the boot menu finds them all.
4. Boot the PC from the USB drive and pick an ISO in the menu.

## How to use (Single)

1. Open the **Single** tab and click **Select ISO**.
2. Select the USB drive and click **Write**. Everything on the drive is
   erased; the drive becomes one FAT32 partition (an install image over
   4 GB is split automatically so it fits).
3. Boot the PC from the USB drive; Windows Setup starts directly.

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
- Any failed step stops the operation; the live log inside the app shows
  exactly what happened and can be copied with one click.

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

v0.8.0 adds the Single mode tab. Multi proven on hardware: Windows 7 and Windows 10 boot in both UEFI and Legacy mode (Lenovo G580). Secure Boot must be off. Test on a spare flash drive first. On startup Bootra asks before checking GitHub for a newer version and can download and install it in-app. Full matrix: COMPATIBILITY.md.

---

Built by KiA Ashkan, with the help of Muse.
