//! Pure-logic tests for copy-ISO mode Bootra.
use bootra::json::{self, Value};
use bootra::sha256::sha256_hex;
use bootra::*;
use std::path::Path;

fn disk(
    bus: &str,
    boot: bool,
    system: bool,
    number: Option<i64>,
    size: i64,
    uid: &str,
    serial: &str,
) -> DiskInfo {
    DiskInfo {
        number,
        unique_id: uid.into(),
        serial_number: serial.into(),
        size,
        bus_type: bus.into(),
        friendly_name: "Test USB".into(),
        is_boot: boot,
        is_system: system,
        partition_style: "MBR".into(),
    }
}

#[test]
fn sha256_vectors() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn json_round_trip() {
    let v = json::obj(vec![
        ("Number", Value::Num(3.0)),
        ("BusType", Value::Str("USB".into())),
        ("IsBoot", Value::Bool(false)),
    ]);
    let p = json::parse(&v.to_string_pretty()).unwrap();
    assert_eq!(p.i64_field("Number"), 3);
    assert_eq!(p.str_field("BusType"), "USB");
    assert!(!p.bool_field("IsBoot"));
    assert_eq!(DiskInfo::from_json(&p).number, Some(3));
}

#[test]
fn disk_safety_rules() {
    assert!(
        disk_safety(&disk(
            "USB",
            false,
            false,
            Some(2),
            16_000_000_000,
            "uid",
            "ser"
        ))
        .ok
    );
    assert!(!disk_safety(&disk("SATA", false, false, Some(0), 1, "u", "s")).ok);
    assert!(!disk_safety(&disk("USB", true, false, Some(2), 1, "u", "s")).ok);
    assert!(!disk_safety(&disk("USB", false, true, Some(2), 1, "u", "s")).ok);
    assert!(!disk_safety(&disk("USB", false, false, None, 1, "u", "s")).ok);
    assert!(!disk_safety(&disk("USB", false, false, Some(2), 0, "u", "s")).ok);
}

#[test]
fn disk_identity_rules() {
    let d = disk(
        "USB",
        false,
        false,
        Some(2),
        16_000_000_000,
        "uid-1",
        "ser-1",
    );
    let snap = disk_snapshot(&d);
    assert!(disk_identity_match(&snap, &d).ok);
    let mut o = d.clone();
    o.number = Some(3);
    assert!(!disk_identity_match(&snap, &o).ok);
    let mut o = d.clone();
    o.size += 1;
    assert!(!disk_identity_match(&snap, &o).ok);
    let mut o = d.clone();
    o.unique_id = "uid-2".into();
    assert!(!disk_identity_match(&snap, &o).ok);
    let mut o = d.clone();
    o.serial_number = "ser-2".into();
    assert!(!disk_identity_match(&snap, &o).ok);
    let anon = disk("USB", false, false, Some(2), 16_000_000_000, "", "");
    assert!(!disk_identity_match(&disk_snapshot(&anon), &anon).ok);
    // Snapshot ids are trimmed (whitespace-only becomes empty) and
    // comparison stays case-sensitive.
    let padded = disk("USB", false, false, Some(2), 16_000_000_000, "  uid-1 ", "\tser-1\n");
    let snap = disk_snapshot(&padded);
    assert_eq!(snap.unique_id, "uid-1");
    assert_eq!(snap.serial_number, "ser-1");
    assert!(disk_identity_match(&snap, &padded).ok);
    let blank = disk("USB", false, false, Some(2), 16_000_000_000, "   ", " ");
    let snap = disk_snapshot(&blank);
    assert_eq!(snap.unique_id, "");
    assert_eq!(snap.serial_number, "");
    assert!(!disk_identity_match(&snap, &blank).ok);
    let mut o = d.clone();
    o.unique_id = "UID-1".into();
    o.serial_number = "SER-1".into();
    assert!(!disk_identity_match(&disk_snapshot(&d), &o).ok);
}

#[test]
fn settings_validation_rules() {
    let s = Settings::default();
    assert!(settings_valid(&s, 16_000_000_000).ok);
    assert!(!settings_valid(&s, 1_000_000_000).ok);
    let mut b = s.clone();
    b.timeout_sec = 121;
    assert!(!settings_valid(&b, 16_000_000_000).ok);
    let mut b = s.clone();
    b.timeout_sec = -1;
    assert!(!settings_valid(&b, 16_000_000_000).ok);
    let mut g = s.clone();
    g.partition_style = PartitionStyle::Gpt;
    g.boot_mode = BootMode::Legacy;
    assert!(settings_valid(&g, 16_000_000_000).ok);
    // MBR cannot address >2 TB: refused before any erase; GPT fine.
    assert!(!settings_valid(&s, 4_000_000_000_000).ok);
    assert!(settings_valid(&g, 4_000_000_000_000).ok);
}

#[test]
fn defaults_are_safe() {
    let s = Settings::default();
    assert!(!s.win11_bypass);
    assert!(s.verify_after_write);
    assert_eq!(s.timeout_sec, 10);
    assert_eq!(s.partition_style, PartitionStyle::Mbr);
    assert_eq!(s.boot_mode, BootMode::Both);
    assert_eq!(APP_VERSION, "0.7.9");
}

#[test]
fn grub_config_scans_isos_and_boots_wimboot() {
    let cfg = grub_cfg_content(&Settings::default());
    for needle in ["set timeout=10","*.iso","*.ISO","*.Iso","/sources/boot.wim",
  "/x64/sources/boot.wim","/x86/sources/boot.wim","loopback loop",
  // Legacy BIOS: 16-bit loader + newc names + drive swap (v0.4.5 fix
  // for "couldn't find suitable memory target" with plain linux/initrd).
  "if [ \"$grub_platform\" = \"pc\" ]",
  "linux16 ($bootdev)/bootra/wimboot gui quiet",
  "initrd16 newc:boot.wim:($loopdev)$wim_path newc:winpeshl.ini:($bootdev)/bootra/winpeshl.ini newc:Bootra.ini:($bootdev)/bootra/Bootra.ini newc:BootraMount64.exe:($bootdev)/bootra/BootraMount64.exe newc:BootraMount32.exe:($bootdev)/bootra/BootraMount32.exe",
  "drivemap -s hd0 hd1",
  "if [ \"$bootdisk\" = \"hd0\" ]; then",
  "newc:Bootra.env:($bootdev)/boot/grub/grubenv",
  "BCD-win7",
  "legacywin",
  "partstyle",
  "bootra_ok",
  // UEFI x64 and ia32: LoadFile2 initrd with newc names.
  "elif [ \"$grub_cpu\" = \"i386\" ]",
  "linux ($bootdev)/bootra/wimboot.i386 gui quiet",
  "linux ($bootdev)/bootra/wimboot gui quiet",
  "initrd newc:boot.wim:($loopdev)$wim_path newc:winpeshl.ini:($bootdev)/bootra/winpeshl.ini newc:Bootra.ini:($bootdev)/bootra/Bootra.ini newc:BootraMount64.exe:($bootdev)/bootra/BootraMount64.exe newc:BootraMount32.exe:($bootdev)/bootra/BootraMount32.exe",
  "save_env -f ($bootdev)/boot/grub/grubenv iso_path","No ISO found",
  // Clean loading screen plus patched GRUB progress bar: the
  // module ignores the underlying .iso file (whole-ISO percentage)
  // and reports boot.wim against its own size to 100% (v0.4.9).
  "set enable_progress_indicator=1","  Bootra","  $iso_name",
  // v0.7.3: text console only - some firmware (HP mini PC)
  // shows GRUB's graphical terminal as a black screen.
  "terminal_output console","set gfxmode=text","set gfxpayload=text",
  "  Loading Windows Setup...","Reading boot.wim into RAM"]{
  assert!(cfg.contains(needle),"missing {needle}");}
    // The broken v0.4.4 form must never come back.
    assert!(!cfg.contains("initrd (loop)"));
    // v0.5.7/v0.5.9 EFI regression: no bare $root-relative
    // kernel/initrd paths (root can be the whole disk under
    // shim/EFI, which has no filesystem); bootdev is never
    // trusted from $root/$prefix - it is always re-derived by
    // file search at config load and inside the entry, verified
    // with test -f, and every file about to be loaded is
    // verified and named on failure.
    assert!(!cfg.contains("linux /bootra/"));
    assert!(!cfg.contains("linux16 /bootra/"));
    assert!(!cfg.contains("newc:winpeshl.ini:/bootra/"));
    assert!(!cfg.contains("set bootdev=$root"));
    assert!(!cfg.contains("($root)/bootra/grub.cfg"));
    assert_eq!(
        cfg.matches("search --no-floppy --file /bootra/grub.cfg --set=bootdev")
            .count(),
        3
    );
    // legacywin must be computed AFTER kind is final (dual-arch
    // x64/x86 setup detection), or Win7 dual ISOs miss BCD-win7.
    assert!(
        cfg.find("/x86/sources/install.swm").unwrap()
            < cfg.find("set legacywin=0").unwrap()
    );
    // v0.6.4: no `return` in menuentries (does not reliably stop
    // execution there; loading screen printed after a fatal error
    // on real hardware), fresh datadev re-derivation at entry time,
    // one loopback retry, diagnostics on failure, ARM64 explanation.
    assert!(!cfg.contains("\n                return\n"));
    assert!(!cfg.contains("set iso_full=\"$2\""));
    for needle in ["set bootra_ok=1","set bootra_ok=0",
      "search --no-floppy --file /BootraCopyMode.txt --set=datadev",
      "iso=$iso_full datadev=$datadev bootdev=$bootdev",
      "ARM64 - not supported"]{
      assert!(cfg.contains(needle),"missing {needle}");}
    assert!(cfg.contains("if [ ! -f ($bootdev)/bootra/grub.cfg ]; then"));
    assert!(cfg.contains("set prefix=($bootdev)/bootra"));
    assert!(cfg.contains("if [ ! -f ($bootdev)/bootra/wimboot ]; then"));
    assert!(cfg.contains("if [ ! -f ($loopdev)$wim_path ]; then"));
    assert!(cfg.contains("ERROR: boot.wim is not readable inside the ISO."));
    assert!(!cfg.contains("Loading boot.wim into RAM - this can take"));
    // v0.5.8 generic auto-detection by ISO contents (no per-app
    // list): install media (setup.exe / install image) gets the
    // injected helper; other WinPE/recovery media boots boot.wim
    // alone so its own shell launches; no-boot.wim ISOs are listed
    // as not bootable with an explanation instead of vanishing.
    for needle in ["/boot/boot.wim",
      "set kind=\"winpe\"",
      "if [ -e (loop)/setup.exe ]; then set kind=\"setup\"; fi",
      "if [ -e (loop)/sources/setup.exe ]; then set kind=\"setup\"; fi",
      "if [ -e (loop)/sources/install.wim ]; then set kind=\"setup\"; fi",
      "if [ -e (loop)/sources/install.esd ]; then set kind=\"setup\"; fi",
      "if [ -e (loop)/sources/install.swm ]; then set kind=\"setup\"; fi",
      "if [ -e (loop)/x64/sources/install.wim ]; then set kind=\"setup\"; fi",
      "if [ -e (loop)/x86/sources/install.wim ]; then set kind=\"setup\"; fi",
      "menuentry \"$label\" \"$isofile\" \"$plain\" \"$wim\" \"$kind\"",
      "set kind=\"$5\"",
      "  Loading WinPE...",
      // WinPE branch: boot.wim only, no winpeshl/helper override,
      // on Legacy and both UEFI arches; initrd stays last.
      "initrd16 newc:boot.wim:($loopdev)$wim_path\n",
      "initrd newc:boot.wim:($loopdev)$wim_path\n",
      "(not bootable)","This ISO cannot be booted.",
      "driver-pack ISO"]{
      assert!(cfg.contains(needle),"missing {needle}");}
    // The helper injection exists only in the setup branch: exactly
    // three injected initrd lines (Legacy, UEFI ia32, UEFI x64).
    assert_eq!(cfg.matches("newc:winpeshl.ini:").count(), 3);
    assert_eq!(cfg.matches("newc:BootraMount64.exe:").count(), 3);
    assert!(!cfg.contains("/iso \"\""));
    // v0.6.7: ISOs are found in ANY folder, nested five deep, not
    // just root or a literal /ISO folder . Root patterns come first; each
    // depth/case pattern is distinct so nothing lists twice.
    assert!(!cfg.contains("for dir in"));
    for needle in ["($datadev)/*.iso", "($datadev)/*/*.iso",
      "($datadev)/*/*/*.ISO", "($datadev)/*/*/*/*.Iso",
      "($datadev)/*/*/*/*/*.iso", "($datadev)/*/*/*/*/*/*.iso",
      "($datadev)/*/*/*/*/*/*.IsO",
      "'$RECYCLE.BIN'", "System Volume Information",
      "set where=", "[$plain]", "set unsafe_name=0"] {
      assert!(cfg.contains(needle), "missing {needle}");
    }
    assert!(!cfg.contains("($datadev)/*/*/*/*/*/*/*.iso"));
    assert_eq!(cfg.matches("($datadev)/").count(), 48);
    let root_pos = cfg.find("($datadev)/*.iso").unwrap();
    let deep_pos = cfg.find("($datadev)/*/*/*/*/*/*.iso").unwrap();
    assert!(root_pos < deep_pos);
    assert!(cfg.contains(DATA_MARKER));
    assert!(!cfg.contains("insmod"));
    let mut s = Settings::default();
    s.timeout_sec = 3;
    assert!(grub_cfg_content(&s).contains("set timeout=3"));
}

#[test]
fn grubenv_block_shape() {
    let b = grubenv_content();
    assert_eq!(b.len(), 1024);
    assert!(b.starts_with(b"# GRUB Environment Block\niso_path=\n"));
    assert!(b[40..].iter().all(|x| *x == b'#'));
}

#[test]
fn winpe_start_is_gui_helper_no_console() {
    // v0.5.0: winpeshl launches the GUI helper directly (both
    // architectures); no cmd script, no console window ever.
    let ini = winpeshl_ini_content();
    assert!(ini.contains("BootraMount64.exe, --start"));
    assert!(ini.contains("BootraMount32.exe, --start"));
    assert!(!ini.contains("BootraStart.cmd"));
    assert!(!ini.contains("cmd"));
    let cfg = start_config_content(&Settings::default());
    assert_eq!(cfg, "[Bootra]\r\nwin11_bypass=0\r\n");
    let mut s = Settings::default();
    s.win11_bypass = true;
    assert_eq!(start_config_content(&s), "[Bootra]\r\nwin11_bypass=1\r\n");
    let grub = grub_cfg_content(&Settings::default());
    assert!(!grub.contains("BootraStart.cmd"));
    // Helper source: core-only (no std, so no Win8+/10+ std imports
    // and it launches in Win7 PE), GUI entry point, dialog prompt,
    // wpeutil power, dynamic virtdisk load, and none of the old
    // console show/hide or cmd /k behaviour.
    let helper = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("helper/BootraMount.rs"),
    )
    .unwrap();
    for needle in [
        "#![cfg_attr(windows, no_std)]",
        "#![cfg_attr(windows, no_main)]",
        "WinMainCRTStartup",
        "LoadLibraryW",
        "Restart the computer?",
        "\"&Restart\"",
        "\"Shut &down\"",
        "Start Setup again",
        "wpeutil",
        "setuphost.exe",
        "CREATE_NO_WINDOW",
        // v0.6.0 Windows 7 PE: partition search must not rely on
        // drive letters (hidden boot partition may get none in
        // Win7 PE), must wait bounded for USB enumeration, assign
        // a letter where possible, embed ImDisk so the mount
        // fallback is independent of the boot partition, and name
        // the failing stage in dialogs.
        "FindFirstVolumeW",
        "FindNextVolumeW",
        "FindVolumeClose",
        "SetVolumeMountPointW",
        "for_each_volume_root",
        "assign_letter_if_needed",
        "include_bytes!(\"../assets/imdisk64.sys\")",
        "include_bytes!(\"../assets/imdisk32.sys\")",
        "Stage: find Bootra data partition.",
        "Bootra.env",
        "load_xhci_driver",
        "drvload.exe",
        "volumes_diagnostic",
        "include_bytes!(\"../assets/xhci98-64.sys\")",
        "include_bytes!(\"../assets/xhci98-32.sys\")",
        "Stage: mount ISO.",
        "Stage: verify mounted ISO.",
        // v0.6.2: sc.exe/shutdown.exe do not exist in Windows 7
        // install PE; ImDisk service via SCM API, power fallback
        // via ExitWindowsEx, xHCI staged into offline image too.
        "OpenSCManagerW",
        "CreateServiceW",
        "StartServiceW",
        "ensure_imdisk_service",
        "ExitWindowsEx",
        "Microsoft-Windows-PnpCustomizationsNonWinPE",
        "offlineServicing",
        // v0.6.7: fallback ISO scan is recursive (any folder,
        // five deep), skipping Windows system folders.
        "scan_isos_dir",
        "depth >= 5",
        "\"$RECYCLE.BIN\"",
        "\"System Volume Information\"",
    ] {
        assert!(helper.contains(needle), "missing {needle}");
    }
    for banned in [
        "--show-console",
        "--hide-console",
        "cmd /k",
        "GetConsoleWindow",
        // Not present in Windows 7 install PE (v0.6.1 hardware:
        // sc.exe error 2, ImDisk exit 4). Comments may mention
        // them; quoted program names must not return.
        "\"sc.exe\"",
        "\"shutdown.exe\"",
        "\"reg.exe\"",
        "\"net.exe\"",
        "\"diskpart.exe\"",
        "\"powershell.exe\"",
    ] {
        assert!(!helper.contains(banned), "banned {banned} present");
    }
}

#[test]
fn legacy_boot_patching() {
    let boot_img = vec![0xAAu8; 512];
    let mut existing = vec![0u8; 512];
    for i in 440..512 {
        existing[i] = (i % 251) as u8;
    }
    let p = patch_boot_img(&boot_img, &existing, 34);
    assert_eq!(&p[0x5c..0x60], &34u32.to_le_bytes());
    assert_eq!(&p[440..510], &existing[440..510]);
    assert_eq!(p[510], 0x55);
    assert_eq!(p[511], 0xAA);
    let core = vec![0u8; 205_431];
    assert_eq!(core_sector_count(core.len()), 402);
    let p = patch_core_img(&core, 1);
    assert_eq!(p.len(), 402 * 512);
    assert_eq!(u64::from_le_bytes(p[500..508].try_into().unwrap()), 2);
    assert_eq!(u16::from_le_bytes(p[508..510].try_into().unwrap()), 401);
    let p = patch_core_img(&core, PartitionStyle::Gpt.core_lba());
    assert_eq!(u64::from_le_bytes(p[500..508].try_into().unwrap()), 35);
    // Core must fit before the first partition's real offset (1 MiB here).
    assert!(core_fits_before(core.len(), PartitionStyle::Mbr, 1048576));
    assert!(core_fits_before(core.len(), PartitionStyle::Gpt, 1048576));
    assert!(!core_fits_before(2_000_000, PartitionStyle::Mbr, 1048576));
    assert!(!core_fits_before(
        core.len(),
        PartitionStyle::Mbr,
        100 * 512
    ));
    assert!(!core_fits_before(core.len(), PartitionStyle::Mbr, 0));
    assert!(!core_fits_before(core.len(), PartitionStyle::Mbr, 1048577));
    assert_eq!(PartitionStyle::Mbr.core_lba(), 1);
    assert_eq!(PartitionStyle::Gpt.core_lba(), 34);
}

#[test]
fn licenses_and_marker_text() {
    let t = licenses_text();
    for needle in [
        "GRUB",
        "wimboot",
        "shim",
        "ImDisk",
        "Secure Boot must be off",
    ] {
        assert!(t.contains(needle));
    }
    assert!(t.contains("LICENSES folder"));
    assert!(!t.contains("published with its"));
    assert!(!t.contains("source is published"));
    assert!(data_marker_content()
        .contains("Copy your Windows or WinPE recovery ISO files"));
    // v0.5.3: no ISO folder is created; ISOs go in the root.
    assert!(data_marker_content().contains("root folder"));
    // Fixed code: same constant in every marker Prepare/Update writes.
    assert!(data_marker_content().contains(BOOTRA_FIXED_CODE));
    assert_eq!(
        classify_marker_content(&data_marker_content()),
        MarkerCode::Fixed
    );
    assert!(!data_marker_content().contains("ISO folder"));
    // Drive icon: autorun.inf is icon/label only, nothing auto-runs.
    assert_eq!(
        autorun_inf_content(),
        "[autorun]\r\nIcon=bootra.ico,0\r\nLabel=Bootra\r\n"
    );
    assert!(!autorun_inf_content().contains("open"));
    assert!(!autorun_inf_content().contains("action"));
    assert_eq!(DRIVE_ICON_FILE, "bootra.ico");
    assert_eq!(AUTORUN_FILE, "autorun.inf");
    // Embedded icon asset is the transparent .ico (reserved 0,
    // type 1, 7 sizes 16..256, PNG entries with alpha).
    let ico: &[u8] = include_bytes!("../assets/bootra.ico");
    assert!(ico.len() > 1000 && ico[..4] == [0, 0, 1, 0]);
    assert_eq!(u16::from_le_bytes([ico[4], ico[5]]), 7);
    let mut widths = Vec::new();
    for i in 0..7usize {
        let e = &ico[6 + i * 16..6 + (i + 1) * 16];
        widths.push(if e[0] == 0 { 256 } else { e[0] as u32 });
        let size = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
        let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
        let png = &ico[off..off + size];
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        // IHDR colour type 6 = RGBA (transparent background).
        assert_eq!(png[25], 6);
    }
    assert_eq!(widths, vec![16, 24, 32, 48, 64, 128, 256]);
    // Header logo: premultiplied BGRA with real transparency.
    let bgra: &[u8] = include_bytes!("../assets/bootra-logo.bgra");
    assert_eq!(bgra.len(), 256 * 256 * 4);
    assert_eq!(bgra[3], 0, "corner must be transparent");
    assert!(bgra.chunks(4).any(|px| px[3] == 255));
    assert!(bgra.chunks(4).any(|px| px[3] > 0 && px[3] < 255));
    // Header draws it alpha-blended, never the white-background BMP.
    let gui = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui.rs"),
    )
    .unwrap();
    assert!(gui.contains("AlphaBlend") && gui.contains("bootra-logo.bgra"));
    assert!(!gui.contains("bootra-logo.bmp"));
}

#[test]
fn meaningful_error_text_picks_message() {
    let stderr="Initialize-Disk : The disk has already been initialized.\nAt C:\\Temp\\BootraHelper-1-FormatDisk.ps1:179 char:9\n+ Initialize-Disk ...\n+ ~~~~~\n    + CategoryInfo : NotSpecified\n    + FullyQualifiedErrorId : StorageWMI 41001,Initialize-Disk\n";
    assert_eq!(
        meaningful_error_text(stderr),
        "Initialize-Disk : The disk has already been initialized."
    );
    assert_eq!(meaningful_error_text(""), "");
    assert_eq!(meaningful_error_text("a\nb\nc\nd\n"), "a\nb\nc");
}

#[test]
fn sanitize_display_id_strips_garbage() {
    assert_eq!(sanitize_display_id("WD-WCC4N123456"), "WD-WCC4N123456");
    assert_eq!(sanitize_display_id("\u{1}B"), "B");
    assert_eq!(sanitize_display_id("  ABC\u{fffd}\u{0} DEF  "), "ABC DEF");
    assert_eq!(sanitize_display_id(""), "unknown");
}

#[test]
fn shipped_text_is_english_only() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = vec![
        root.join("src/lib.rs"),
        root.join("src/engine.rs"),
        root.join("src/gui.rs"),
        root.join("src/main.rs"),
        root.join("src/json.rs"),
        root.join("src/sha256.rs"),
        root.join("helper/BootraMount.rs"),
        root.join("../README.md"),
    ];
    files.retain(|f| f.exists());
    assert!(files.len() >= 6);
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for ch in text.chars() {
            let cp = ch as u32;
            assert!(
                !(0x0600..=0x06FF).contains(&cp),
                "non-English U+{cp:04X} in {}",
                file.display()
            );
        }
    }
}

fn part(n: i64, letter: &str, label: &str, fs: &str, size: i64) -> PartitionInfo {
    PartitionInfo {
        partition_number: n,
        drive_letter: letter.into(),
        label: label.into(),
        file_system: fs.into(),
        size,
        // Non-overlapping offsets for either layout order.
        offset: 1048576 + (n - 1) * 15_000_000_000,
        access_path: String::new(),
    }
}

#[test]
fn prepared_layout_hidden_boot_partition() {
    // New layout: hidden letterless boot partition first, visible BOOTRA data.
    assert_eq!(DATA_VOLUME_LABEL, "BOOTRA");
    assert_ne!(BOOT_VOLUME_LABEL, "BOOTRA");
    let parts = vec![
        part(1, "", BOOT_VOLUME_LABEL, "FAT32", 256 * 1024 * 1024),
        part(2, "G", DATA_VOLUME_LABEL, "NTFS", 14_600_000_000),
    ];
    let l = classify_prepared(&parts).unwrap();
    assert_eq!(l.boot_partition, 1);
    assert_eq!(l.boot_letter, None);
    assert_eq!(l.boot_offset_bytes, 1048576);
    assert_eq!(l.data_partition, 2);
    assert_eq!(l.data_letter.as_deref(), Some("G"));
    assert_eq!(l.boot_label, BOOT_VOLUME_LABEL);
    assert_eq!(l.data_label, DATA_VOLUME_LABEL);
    // Old v0.4.2 layout: both letters, BOOTRA boot + BOOTDATA data.
    let parts = vec![
        part(1, "E", "BOOTRA", "FAT32", 256 * 1024 * 1024),
        part(2, "G", "BOOTDATA", "NTFS", 14_600_000_000),
    ];
    let l = classify_prepared(&parts).unwrap();
    assert_eq!(l.boot_letter.as_deref(), Some("E"));
    assert_eq!(l.data_letter.as_deref(), Some("G"));
    assert_eq!(l.boot_label, "BOOTRA");
    assert_eq!(l.data_label, "BOOTDATA");
    // Letterless-partition JSON shape from the helper (empty DriveLetter).
    let v=json::parse("{\"PartitionNumber\":1,\"DriveLetter\":\"\",\"Label\":\"BOOTRABOOT\",\"FileSystem\":\"FAT32\",\"Size\":268435456}").unwrap();
    let p = PartitionInfo::from_json(&v);
    assert_eq!(p.drive_letter, "");
    assert_eq!(p.label, BOOT_VOLUME_LABEL);
    // Letterless data partition (letter lost): still a prepared
    // layout, with data_letter None for Update to restore.
    let l = classify_prepared(&[
        part(1, "", BOOT_VOLUME_LABEL, "FAT32", 256 * 1024 * 1024),
        part(2, "", DATA_VOLUME_LABEL, "NTFS", 14_600_000_000),
    ])
    .unwrap();
    assert_eq!(l.boot_letter, None);
    assert_eq!(l.data_letter, None);
    assert_eq!(l.data_partition, 2);
    // v0.6.1 layout: data first, boot second (Windows 7 mounts
    // only the first removable partition).
    let l = classify_prepared(&[
        part(1, "G", DATA_VOLUME_LABEL, "NTFS", 14_600_000_000),
        part(2, "", BOOT_VOLUME_LABEL, "FAT32", 256 * 1024 * 1024),
    ])
    .unwrap();
    assert!(l.data_first);
    assert_eq!(l.data_partition, 1);
    assert_eq!(l.boot_partition, 2);
    assert_eq!(l.first_offset_bytes, 1048576);
    // Old layout is recognized but flagged not data-first.
    assert!(!classify_prepared(&parts).unwrap().data_first);
    // Rejections: duplicate boot partitions, wrong filesystems,
    // oversized boot partition, unrelated labels, single partition.
    assert!(classify_prepared(&[
        part(1, "", BOOT_VOLUME_LABEL, "FAT32", 256 * 1024 * 1024),
        part(2, "", BOOT_VOLUME_LABEL, "FAT32", 256 * 1024 * 1024),
        part(3, "G", DATA_VOLUME_LABEL, "NTFS", 14_600_000_000)
    ])
    .is_none());
    assert!(classify_prepared(&[
        part(1, "", BOOT_VOLUME_LABEL, "NTFS", 256 * 1024 * 1024),
        part(2, "G", DATA_VOLUME_LABEL, "NTFS", 14_600_000_000)
    ])
    .is_none());
    assert!(classify_prepared(&[
        part(1, "", BOOT_VOLUME_LABEL, "FAT32", 2_000_000_000),
        part(2, "G", DATA_VOLUME_LABEL, "NTFS", 14_600_000_000)
    ])
    .is_none());
    assert!(classify_prepared(&[
        part(1, "", "OTHER", "FAT32", 256 * 1024 * 1024),
        part(2, "G", "DATA", "NTFS", 14_600_000_000)
    ])
    .is_none());
    assert!(
        classify_prepared(&[part(1, "G", DATA_VOLUME_LABEL, "NTFS", 14_600_000_000)]).is_none()
    );
    assert!(classify_prepared(&[]).is_none());
}

#[test]
fn boot_partition_50mb_new_and_256mb_old_both_recognized() {
    // v0.7.2 Prepare creates a 50 MiB boot partition ; drives prepared by older versions have 256 MB and
    // must stay recognized so Update keeps working on them.
    assert_eq!(BOOT_PARTITION_MB, 50);
    for boot_mb in [50i64, 256] {
        let l = classify_prepared(&[
            part(1, "G", DATA_VOLUME_LABEL, "NTFS", 14_600_000_000),
            part(2, "", BOOT_VOLUME_LABEL, "FAT32", boot_mb * 1024 * 1024),
        ])
        .unwrap_or_else(|| panic!("{boot_mb} MB boot partition not recognized"));
        assert!(l.data_first);
        assert_eq!(l.boot_partition, 2);
    }
}

#[test]
fn prepare_update_ordering_never_locks_volumes() {
    // Prepare: legacy raw write happens after partitioning without letters
    // and BEFORE formatting/assigning letters, so no mounted volume exists.
    let s = Settings::default();
    assert_eq!(
        prepare_steps(&s),
        vec![
            PrepareStep::PartitionWithoutLetters,
            PrepareStep::WriteLegacyBootCode,
            PrepareStep::FormatAndAssignLetters,
            PrepareStep::WriteBootFiles,
            PrepareStep::Verify,
            PrepareStep::HideBootPartition
        ]
    );
    // UEFI-only: no legacy step at all.
    let mut u = s.clone();
    u.boot_mode = BootMode::Uefi;
    assert!(!prepare_steps(&u).contains(&PrepareStep::WriteLegacyBootCode));
    assert!(!update_steps(&u).contains(&UpdateStep::WriteLegacyBootCode));
    assert_eq!(
        update_steps(&u).last(),
        Some(&UpdateStep::HideBootPartition)
    );
    // Verify off: no verify step.
    let mut v = s.clone();
    v.verify_after_write = false;
    assert!(!prepare_steps(&v).contains(&PrepareStep::Verify));
    assert!(!update_steps(&v).contains(&UpdateStep::Verify));
    // Update: both letters removed before the raw write, only the data
    // letter restored after; boot partition is never re-lettered at the end.
    assert_eq!(
        update_steps(&s),
        vec![
            UpdateStep::AssignBootLetter,
            UpdateStep::WriteBootFiles,
            UpdateStep::Verify,
            UpdateStep::RemoveBothLetters,
            UpdateStep::WriteLegacyBootCode,
            UpdateStep::RestoreDataLetter
        ]
    );
    let steps = update_steps(&s);
    let pos = |x: UpdateStep| steps.iter().position(|y| *y == x).unwrap();
    assert!(pos(UpdateStep::RemoveBothLetters) < pos(UpdateStep::WriteLegacyBootCode));
    assert!(pos(UpdateStep::WriteLegacyBootCode) < pos(UpdateStep::RestoreDataLetter));
}

#[test]
fn update_plan_uses_real_partition_style() {
    // The legacy core image location depends on the real style; the GUI
    // selection must never override it (MBR offset on a GPT disk would
    // overwrite the GPT partition entries). A mismatch is reported.
    let mut s = Settings::default(); // GUI says MBR
    let plan = update_plan(&s, PartitionStyle::Gpt);
    assert_eq!(plan.effective_style, PartitionStyle::Gpt);
    assert_eq!(plan.effective_style.core_lba(), 34);
    let note = plan.style_note.unwrap();
    assert!(note.contains("stays GPT") && note.contains("not applied") && note.contains("Prepare"));
    s.partition_style = PartitionStyle::Gpt;
    let plan = update_plan(&s, PartitionStyle::Gpt);
    assert!(plan.style_note.is_none());
    assert!(plan.write_legacy_code);
    assert!(plan.write_uefi_files);
    assert!(!plan.remove_uefi_files);
    assert!(plan.legacy_note.is_none());
    assert_eq!(PartitionStyle::parse("MBR"), Some(PartitionStyle::Mbr));
    assert_eq!(PartitionStyle::parse("gpt"), Some(PartitionStyle::Gpt));
    assert_eq!(PartitionStyle::parse("RAW"), None);
    assert_eq!(PartitionStyle::parse(""), None);
}

#[test]
fn update_plan_boot_mode_changes_are_honest() {
    let mut s = Settings::default();
    s.boot_mode = BootMode::Legacy;
    let plan = update_plan(&s, PartitionStyle::Mbr);
    assert!(!plan.write_uefi_files);
    assert!(plan.remove_uefi_files);
    assert!(plan.write_legacy_code);
    s.boot_mode = BootMode::Uefi;
    let plan = update_plan(&s, PartitionStyle::Mbr);
    assert!(plan.write_uefi_files);
    assert!(!plan.remove_uefi_files);
    assert!(!plan.write_legacy_code);
    assert!(plan.legacy_note.unwrap().contains("left unchanged"));
    assert_eq!(EFI_BOOT_FILES.len(), 4);
    assert!(EFI_BOOT_FILES.iter().all(|f| f.starts_with("EFI")));
}

#[test]
fn update_refusal_errors_are_clear() {
    let e = not_bootra_drive_error();
    assert!(
        e.contains("not a Bootra drive")
            && e.contains("never formats")
            && e.contains("Prepare")
            && e.contains("erases")
    );
    let e = marker_missing_error();
    assert!(
        e.contains(DATA_MARKER)
            && e.contains("without changing the boot files")
            && e.contains("run Update again")
            && !e.contains("erases")
    );
    // Letterless-but-intact layout: Update restores the letter; the
    // error must not direct the user to erase the drive.
    let e = data_letter_missing_error();
    assert!(
        e.contains("no drive letter")
            && e.contains("Update")
            && !e.contains("erases")
            && !e.contains("Prepare")
    );
}

#[test]
fn audit_v047_logic_fixes() {
    // Timeout 0 means "wait for my choice" (-1), not GRUB's boot-immediately 0.
    let mut s = Settings::default();
    s.timeout_sec = 0;
    assert!(grub_cfg_content(&s).contains("set timeout=-1"));
    // Volume labels match case-insensitively (NTFS preserves user case).
    let parts = vec![
        part(1, "", "bootraboot", "FAT32", 256 * 1024 * 1024),
        part(2, "G", "Bootra", "NTFS", 14_600_000_000),
    ];
    assert!(classify_prepared(&parts).is_some());
    // JSON: invalid surrogate pair is an error, not a panic/wrap; deep nesting capped.
    assert!(json::parse("\"\\ud800\\u0041\"").is_err());
    assert!(json::parse(&"[".repeat(200)).is_err());
    assert_eq!(
        json::parse("\"\\ud83d\\ude00\"").unwrap().as_str(),
        Some("\u{1f600}")
    );
}

#[test]
fn audit_v047_grub_and_layout_guards() {
    // Boot errors stop the menu entry instead of falling through.
    let cfg = grub_cfg_content(&Settings::default());
    assert!(cfg.contains("if ! loopback loop"));
    assert!(cfg.contains("linux16 ($bootdev)/bootra/wimboot gui quiet"));
    assert!(cfg.contains("initrd16 newc:boot.wim"));
    assert!(!cfg.contains("configfile /bootra/grub.cfg\n                return"));
    assert!(cfg.contains("${partstyle}1") && cfg.contains("${partstyle}2"));
    // Ambiguous layout (two data candidates) is refused, not guessed.
    let parts = vec![
        part(1, "", "BOOTRABOOT", "FAT32", 256 * 1024 * 1024),
        part(2, "G", "BOOTRA", "NTFS", 14_600_000_000),
        part(3, "H", "BOOTRA", "NTFS", 1_000_000_000),
    ];
    assert!(classify_prepared(&parts).is_none());
}

#[test]
fn no_visible_console_children() {
    // v0.6.3: during Update ~16 cmd windows flashed in a row, one
    // per bcdedit call. Bootra is GUI-subsystem (no console), so a
    // plainly spawned console child gets a new visible window.
    // Every child must go through engine::hidden_command
    // (CREATE_NO_WINDOW + null stdin): exactly one Command::new in
    // the whole GUI/engine source, inside that helper.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut total = 0;
    for file in ["src/engine.rs", "src/gui.rs", "src/main.rs", "src/lib.rs"] {
        let text = std::fs::read_to_string(root.join(file)).unwrap();
        total += text.matches("Command::new").count();
        for banned in ["WinExec", "CreateProcess"] {
            assert!(!text.contains(banned), "{banned} in {file}");
        }
        // ShellExecuteW is allowed only in gui.rs open_url, which
        // refuses anything but https://github.com/ URLs (browser
        // link, never a console child).
        if file != "src/gui.rs" {
            assert!(!text.contains("ShellExecute"), "ShellExecute in {file}");
        }
    }
    assert_eq!(total, 1, "only hidden_command may spawn processes");
    let engine = std::fs::read_to_string(root.join("src/engine.rs")).unwrap();
    assert!(engine.contains("fn hidden_command"));
    assert!(engine.contains(".creation_flags(CREATE_NO_WINDOW)"));
    assert!(engine.contains("hidden_command(&ps_path)"));
    assert!(engine.contains("hidden_command(&bcdedit)"));
    let gui = std::fs::read_to_string(root.join("src/gui.rs")).unwrap();
    // Declaration + the one call in open_url.
    assert_eq!(gui.matches("ShellExecuteW(").count(), 2);
    assert!(gui.contains("starts_with(\"https://github.com/\")"));
}

#[test]
fn full_settings_matrix_prepare_update_transitions() {
    // Every selectable cell: boot mode x partition style x
    // timeout x bypass x verify, for Prepare and for Update, plus
    // every boot-mode transition via Update. Each cell must either
    // boot by construction or fail with a clear message; no cell
    // may silently differ (the UEFI-only failure of 2026-12-10).
    let modes = [BootMode::Both, BootMode::Uefi, BootMode::Legacy];
    let styles = [PartitionStyle::Mbr, PartitionStyle::Gpt];
    for mode in modes {
        for style in styles {
            for timeout in [0i64, 1, 10, 120] {
                for bypass in [false, true] {
                    for verify in [false, true] {
                        let s = Settings {
                            boot_mode: mode,
                            partition_style: style,
                            timeout_sec: timeout,
                            win11_bypass: bypass,
                            verify_after_write: verify,
                        };
                        assert!(settings_valid(&s, 16 * 1024 * 1024 * 1024).ok);
                        // Prepare ordering per cell.
                        let steps = prepare_steps(&s);
                        assert_eq!(
                            steps.contains(&PrepareStep::WriteLegacyBootCode),
                            mode != BootMode::Uefi,
                            "prepare legacy step {mode:?}"
                        );
                        assert_eq!(steps.contains(&PrepareStep::Verify), verify);
                        assert_eq!(steps.first(), Some(&PrepareStep::PartitionWithoutLetters));
                        assert_eq!(steps.last(), Some(&PrepareStep::HideBootPartition));
                        // Update ordering per cell.
                        let usteps = update_steps(&s);
                        assert_eq!(
                            usteps.contains(&UpdateStep::WriteLegacyBootCode),
                            mode != BootMode::Uefi
                        );
                        assert_eq!(usteps.contains(&UpdateStep::Verify), verify);
                        if mode == BootMode::Uefi {
                            assert_eq!(usteps.last(), Some(&UpdateStep::HideBootPartition));
                        } else {
                            assert_eq!(usteps.last(), Some(&UpdateStep::RestoreDataLetter));
                        }
                        // grub.cfg depends ONLY on timeout: boot mode,
                        // style, bypass and verify can never change
                        // the boot menu (UEFI-only regression guard).
                        let mut reference = s.clone();
                        reference.boot_mode = BootMode::Both;
                        reference.partition_style = PartitionStyle::Mbr;
                        reference.win11_bypass = false;
                        reference.verify_after_write = true;
                        assert_eq!(grub_cfg_content(&s), grub_cfg_content(&reference));
                        let want_timeout = if timeout == 0 { -1 } else { timeout };
                        assert!(grub_cfg_content(&s)
                            .contains(&format!("set timeout={want_timeout}\n")));
                        // Bypass reaches Bootra.ini and nothing else.
                        assert_eq!(
                            start_config_content(&s),
                            format!("[Bootra]\r\nwin11_bypass={}\r\n", bypass as u8)
                        );
                        // Update plan against BOTH real styles
                        // (matching and mismatched GUI selection).
                        for actual in styles {
                            let plan = update_plan(&s, actual);
                            assert_eq!(plan.effective_style, actual);
                            assert_eq!(plan.write_uefi_files, mode != BootMode::Legacy);
                            assert_eq!(plan.remove_uefi_files, mode == BootMode::Legacy);
                            assert_eq!(plan.write_legacy_code, mode != BootMode::Uefi);
                            assert_eq!(plan.style_note.is_some(), style != actual);
                            assert_eq!(plan.legacy_note.is_some(), mode == BootMode::Uefi);
                        }
                    }
                }
            }
        }
    }
    // Invalid timeouts are refused before anything destructive.
    for timeout in [-1i64, 121] {
        let mut s = Settings::default();
        s.timeout_sec = timeout;
        assert!(!settings_valid(&s, 16 * 1024 * 1024 * 1024).ok);
    }
    // Boot-mode transitions via Update: simulate the EFI-file /
    // legacy-code set. Legacy code can never be un-written (UEFI-
    // only keeps it, with a logged note); EFI files are removed
    // exactly in Legacy-only and (re)written otherwise.
    for from in modes {
        for to in modes {
            let mut efi = from != BootMode::Legacy;
            let mut legacy = from != BootMode::Uefi;
            let mut s = Settings::default();
            s.boot_mode = to;
            let plan = update_plan(&s, PartitionStyle::Mbr);
            if plan.write_uefi_files {
                efi = true;
            }
            if plan.remove_uefi_files {
                efi = false;
            }
            if plan.write_legacy_code {
                legacy = true;
            }
            assert_eq!(efi, to != BootMode::Legacy, "efi files {from:?}->{to:?}");
            assert_eq!(
                legacy,
                from != BootMode::Uefi || to != BootMode::Uefi,
                "legacy code {from:?}->{to:?}"
            );
            // The resulting drive always has at least one boot path.
            assert!(efi || legacy, "no boot path {from:?}->{to:?}");
        }
    }
    // Engine source guards for the matrix cells that only exist on
    // Windows: GPT boot partition gets the real ESP type; EFI files
    // written iff not Legacy-only; removed iff Legacy-only.
    let engine = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/engine.rs"),
    )
    .unwrap();
    assert!(engine.contains("c12a7328-f81f-11d2-ba4b-00a0c93ec93b"));
    assert!(engine.contains("if settings.boot_mode != BootMode::Legacy"));
    assert!(engine.contains("if settings.boot_mode == BootMode::Legacy"));
    assert!(engine.contains("if settings.boot_mode != BootMode::Uefi"));
}

#[test]
#[ignore]
fn dump_grub_cfg_for_qemu() {
    // BOOTRA_DUMP_CFG=/path cargo test dump_grub_cfg_for_qemu -- --ignored
    if let Ok(path) = std::env::var("BOOTRA_DUMP_CFG") {
        std::fs::write(path, grub_cfg_content(&Settings::default())).unwrap();
    }
}

#[test]
fn update_button_only_for_bootra_prepared_drive() {
    // v0.6.5 : Update must be enabled ONLY when the selected
    // flash was previously prepared by Bootra. Any other flash
    // (plain, Ventoy, Rufus, RAW) has nothing to update.
    let boot = part(2, "", BOOT_VOLUME_LABEL, "FAT32", 256 * 1024 * 1024);
    let data = part(1, "G", DATA_VOLUME_LABEL, "NTFS", 14_600_000_000);
    // Current data-first layout + marker: prepared.
    assert_eq!(
        classify_probe(&[data.clone(), boot.clone()], Some(MarkerCode::Fixed)),
        BootraProbe::Prepared
    );
    // Old boot-first layout (incl. v0.4.2 labels) + marker: prepared.
    assert_eq!(
        classify_probe(
            &[
                part(1, "E", "BOOTRA", "FAT32", 256 * 1024 * 1024),
                part(2, "G", "BOOTDATA", "NTFS", 14_600_000_000)
            ],
            Some(MarkerCode::Fixed)
        ),
        BootraProbe::Prepared
    );
    assert_eq!(
        classify_probe(
            &[
                part(1, "", BOOT_VOLUME_LABEL, "FAT32", 256 * 1024 * 1024),
                part(2, "G", DATA_VOLUME_LABEL, "NTFS", 14_600_000_000)
            ],
            Some(MarkerCode::Fixed)
        ),
        BootraProbe::Prepared
    );
    // Layout but marker missing: disabled (Update would stop).
    assert_eq!(
        classify_probe(&[data.clone(), boot.clone()], Some(MarkerCode::Missing)),
        BootraProbe::MarkerMissing
    );
    // Layout, data letter lost and code not seen: disabled.
    // Code seen via volume GUID path: prepared.
    let mut letterless = data.clone();
    letterless.drive_letter = String::new();
    assert_eq!(
        classify_probe(&[letterless.clone(), boot.clone()], None),
        BootraProbe::PreparedDataLetterMissing
    );
    assert_eq!(
        classify_probe(&[letterless, boot.clone()], Some(MarkerCode::Fixed)),
        BootraProbe::Prepared
    );
    // Wrong / pre-code marker: disabled, no legacy migration.
    assert_eq!(
        classify_probe(&[data.clone(), boot.clone()], Some(MarkerCode::Wrong)),
        BootraProbe::WrongCode
    );
    // Lettered data partition but marker unchecked: fail closed.
    assert_eq!(
        classify_probe(&[data.clone(), boot.clone()], None),
        BootraProbe::Unavailable
    );
    // Plain single-partition flash, even with a stray marker file
    // name reported: not Bootra.
    assert_eq!(
        classify_probe(
            &[part(1, "G", "MYFLASH", "FAT32", 14_600_000_000)],
            Some(MarkerCode::Fixed)
        ),
        BootraProbe::NotBootra
    );
    // Ventoy layout: large exFAT "Ventoy" + small FAT "VTOYEFI".
    assert_eq!(
        classify_probe(
            &[
                part(1, "G", "Ventoy", "exFAT", 14_600_000_000),
                part(2, "", "VTOYEFI", "FAT", 33_554_432)
            ],
            Some(MarkerCode::Missing)
        ),
        BootraProbe::NotBootra
    );
    // Rufus Windows drive: NTFS data + small FAT UEFI_NTFS.
    assert_eq!(
        classify_probe(
            &[
                part(1, "G", "CCCOMA_X64FRE", "NTFS", 14_600_000_000),
                part(2, "", "UEFI_NTFS", "FAT", 1_048_576)
            ],
            Some(MarkerCode::Missing)
        ),
        BootraProbe::NotBootra
    );
    // RAW / blank: no partitions at all.
    assert_eq!(classify_probe(&[], None), BootraProbe::NotBootra);
    // Ambiguous duplicates are refused, never guessed.
    assert_eq!(
        classify_probe(
            &[
                data.clone(),
                boot.clone(),
                part(3, "H", DATA_VOLUME_LABEL, "NTFS", 1_000_000_000)
            ],
            Some(MarkerCode::Fixed)
        ),
        BootraProbe::NotBootra
    );
    // Bootra labels but wrong filesystems/sizes: not Bootra.
    assert_eq!(
        classify_probe(
            &[
                part(1, "G", DATA_VOLUME_LABEL, "exFAT", 14_600_000_000),
                part(2, "", BOOT_VOLUME_LABEL, "FAT32", 256 * 1024 * 1024)
            ],
            Some(MarkerCode::Fixed)
        ),
        BootraProbe::NotBootra
    );
    assert!(BootraProbe::Prepared.allows_update());
    for probe in [
        BootraProbe::PreparedDataLetterMissing,
        BootraProbe::MarkerMissing,
        BootraProbe::WrongCode,
        BootraProbe::NotBootra,
        BootraProbe::Unavailable,
    ] {
        assert!(!probe.allows_update());
    }
    assert!(status_text_for_probe(BootraProbe::Prepared).contains("prepared"));
    assert!(status_text_for_probe(BootraProbe::NotBootra).contains("not prepared"));
}

#[test]
fn update_button_state_matrix() {
    // Enabled only in the one good cell: fresh list, selection,
    // not busy/refreshing, probe proved a Bootra drive.
    assert!(update_button_enabled(
        false,
        false,
        false,
        true,
        Some(BootraProbe::Prepared)
    ));
    assert!(!update_button_enabled(
        false,
        false,
        false,
        true,
        Some(BootraProbe::PreparedDataLetterMissing)
    ));
    assert!(!update_button_enabled(
        false,
        false,
        false,
        true,
        Some(BootraProbe::WrongCode)
    ));
    // Probing / no probe yet for this selection: disabled.
    assert!(!update_button_enabled(false, false, false, true, None));
    // Non-Bootra / marker missing / check failed: disabled.
    for probe in [
        BootraProbe::NotBootra,
        BootraProbe::MarkerMissing,
        BootraProbe::Unavailable,
    ] {
        assert!(!update_button_enabled(
            false,
            false,
            false,
            true,
            Some(probe)
        ));
    }
    // Busy, refreshing, stale list, or no selection: disabled
    // even for a proven Bootra drive.
    assert!(!update_button_enabled(
        true,
        false,
        false,
        true,
        Some(BootraProbe::Prepared)
    ));
    assert!(!update_button_enabled(
        false,
        true,
        false,
        true,
        Some(BootraProbe::Prepared)
    ));
    assert!(!update_button_enabled(
        false,
        false,
        true,
        true,
        Some(BootraProbe::Prepared)
    ));
    assert!(!update_button_enabled(
        false,
        false,
        false,
        false,
        Some(BootraProbe::Prepared)
    ));
    // Prepare stays available for any selected flash drive (it is
    // how a drive becomes a Bootra drive), same busy/stale rules.
    assert!(prepare_button_enabled(false, false, false, true));
    assert!(!prepare_button_enabled(true, false, false, true));
    assert!(!prepare_button_enabled(false, true, false, true));
    assert!(!prepare_button_enabled(false, false, true, true));
    assert!(!prepare_button_enabled(false, false, false, false));
}

#[test]
fn stale_probe_result_never_enables_wrong_disk() {
    let a = disk_snapshot(&disk(
        "USB",
        false,
        false,
        Some(2),
        16_000_000_000,
        "uid-a",
        "ser-a",
    ));
    let b = disk_snapshot(&disk(
        "USB",
        false,
        false,
        Some(3),
        32_000_000_000,
        "uid-b",
        "ser-b",
    ));
    // Same generation, same disk: applies.
    assert!(probe_result_applies(7, 7, &a, Some(&a)));
    // Selection switched to another drive mid-probe: dropped,
    // even if the generation somehow still matched.
    assert!(!probe_result_applies(7, 7, &a, Some(&b)));
    // Newer probe/refresh/selection change: dropped.
    assert!(!probe_result_applies(7, 8, &a, Some(&a)));
    // Drive unplugged / selection lost: dropped.
    assert!(!probe_result_applies(7, 7, &a, None));
    // Same number reused by a different physical drive: dropped.
    let mut reused = a.clone();
    reused.unique_id = "uid-other".into();
    reused.serial_number = "ser-other".into();
    assert!(!probe_result_applies(7, 7, &a, Some(&reused)));
}

#[test]
fn fixed_code_gate_no_legacy_migration() {
    // Exact fixed code line only.
    let good = format!("Bootra 0.6.6 copy-ISO drive.\r\nBootra code: {BOOTRA_FIXED_CODE}\r\n");
    assert_eq!(classify_marker_content(&good), MarkerCode::Fixed);
    // Wrong code, altered code, code as substring only: wrong.
    // The plain wrong-code case must differ from the real constant.
    assert_ne!("BOOTRA-CODE-0000", BOOTRA_FIXED_CODE);
    for bad in [
        "Bootra code: BOOTRA-CODE-0000\r\n".to_string(),
        format!("Bootra code: {BOOTRA_FIXED_CODE}X\r\n"),
        format!("x{BOOTRA_FIXED_CODE}\r\n"),
        format!("Bootra code:{BOOTRA_FIXED_CODE}\r\n"),
        String::new(),
        "hello\r\n".to_string(),
    ] {
        assert_eq!(classify_marker_content(&bad), MarkerCode::Wrong, "{bad:?}");
    }
    // Pre-code legacy marker (<=0.6.5): NO migration, disabled.
    let legacy = "Bootra 0.6.2 copy-ISO drive.\r\nCopy your Windows or WinPE recovery ISO files onto this drive\r\n";
    assert_eq!(classify_marker_content(legacy), MarkerCode::Wrong);
    // Prepare and Update both write the marker with the code:
    // engine source guard (Windows-only paths).
    let engine = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/engine.rs"),
    )
    .unwrap();
    assert!(engine.contains("fn write_data_partition_files"));
    assert!(engine.contains("fn write_marker_file"));
    assert!(engine.contains("write_marker_file(&letters.data, log)?"));
    // Code verified in find_prepared before Update writes.
    let find = engine.find("boot_config_fingerprint_ok").unwrap();
    let update = engine.rfind("pub fn update_boot_files").unwrap();
    assert!(find < update);
    assert!(engine[update..].contains("let layout = find_prepared(snapshot, log, true)?;"));
    // Volume GUID path validation: only plain \\?\Volume{guid}\
    assert!(valid_volume_access_path(
        r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\"
    )
    .is_some());
    for bad in [
        r"C:\",
        r"\\?\Volume{..}\",
        r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\evil\",
        r"\\evil\share\",
    ] {
        assert!(valid_volume_access_path(bad).is_none(), "{bad}");
    }
    // Wrong-code error is clear and promises nothing written.
    let e = wrong_code_error();
    assert!(e.contains("without changing anything") && e.contains(DATA_MARKER));
}

#[test]
fn classify_rejects_extra_tiny_and_overlapping_partitions() {
    // A third partition anywhere: refused, so the legacy core can
    // never be written over it.
    assert!(classify_prepared(&[
        part(1, "G", DATA_VOLUME_LABEL, "NTFS", 14_600_000_000),
        part(2, "", BOOT_VOLUME_LABEL, "FAT32", 50 * 1024 * 1024),
        part(3, "H", "EXTRA", "NTFS", 1_000_000_000),
    ]).is_none());
    // Boot partition too small to hold the boot files.
    assert!(classify_prepared(&[
        part(1, "G", DATA_VOLUME_LABEL, "NTFS", 14_600_000_000),
        part(2, "", BOOT_VOLUME_LABEL, "FAT32", 1024 * 1024),
    ]).is_none());
    // Overlapping offsets.
    let mut a = part(1, "G", DATA_VOLUME_LABEL, "NTFS", 14_600_000_000);
    let mut b = part(2, "", BOOT_VOLUME_LABEL, "FAT32", 50 * 1024 * 1024);
    a.offset = 1048576; b.offset = 2097152;
    assert!(classify_prepared(&[a, b]).is_none());
    // Malformed multi-char drive letter is not a letter.
    let v = json::parse("{\"PartitionNumber\":1,\"DriveLetter\":\"ABC\",\"Label\":\"BOOTRA\",\"FileSystem\":\"NTFS\",\"Size\":14600000000}").unwrap();
    assert_eq!(PartitionInfo::from_json(&v).drive_letter, "");
}

#[test]
fn elevated_children_get_clean_system_environment() {
    // v0.7.6 (audit High): elevated powershell.exe must not
    // inherit PSModulePath/PATH/TEMP from the launching
    // environment. child_env is a fixed allowlist derived only
    // from the real system directory.
    let env = child_env(r"C:\Windows\System32");
    let get = |k: &str| {
        env.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(get("SystemRoot"), Some(r"C:\Windows"));
    assert_eq!(get("SystemDrive"), Some("C:"));
    assert_eq!(
        get("PSModulePath"),
        Some(r"C:\Windows\System32\WindowsPowerShell\v1.0\Modules")
    );
    assert_eq!(
        get("PATH"),
        Some(r"C:\Windows\System32;C:\Windows\System32\Wbem;C:\Windows\System32\WindowsPowerShell\v1.0")
    );
    assert_eq!(get("TEMP"), Some(r"C:\Windows\Temp"));
    assert_eq!(get("TMP"), Some(r"C:\Windows\Temp"));
    // Nothing user-controlled can appear: every value is under
    // the system directory / Windows root.
    for (key, value) in &env {
        assert!(
            value.starts_with(r"C:\Windows") || value == "C:" || value == "Windows_NT"
                || value.starts_with(".COM"),
            "{key}={value} escapes the system directory"
        );
    }
    // Trailing slash and a non-C: system drive still derive right.
    let env = child_env(r"D:\WinNT\System32\");
    assert!(env.iter().any(|(k, v)| k == "SystemRoot" && v == r"D:\WinNT"));
    assert!(env.iter().any(|(k, v)| k == "SystemDrive" && v == "D:"));

    // Engine wiring: env cleared in the one spawn helper, the
    // helper script no longer goes to temp_dir() (inherited
    // TEMP), and every PowerShell cmdlet is module-qualified.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let engine = std::fs::read_to_string(root.join("src/engine.rs")).unwrap();
    assert!(engine.contains("cmd.env_clear()"));
    assert!(engine.contains("child_env(&sysdir.to_string_lossy())"));
    assert!(!engine.contains("std::env::temp_dir()"));
    for qualified in [
        r"Storage\Get-Disk",
        r"Storage\Clear-Disk",
        r"Storage\Format-Volume",
        r"Microsoft.PowerShell.Utility\ConvertTo-Json",
    ] {
        assert!(engine.contains(qualified), "missing {qualified}");
    }
    for bare in [" Get-Disk ", " Get-Disk -", " Clear-Disk ", " Format-Volume ", " ConvertTo-Json"] {
        assert!(!engine.contains(bare), "unqualified cmdlet {bare:?} returned");
    }
}

#[test]
fn grub_probes_boot_disk_first_and_imdisk_is_embedded_only() {
    // v0.7.6 (audit High): hd0-first probing let a planted
    // marker+config on the internal disk hijack the boot when
    // the USB drive was hd1. The probe derives the boot disk
    // from cmdpath/root/prefix/cmddevice and tries it first.
    let probe = grub_bootdev_probe();
    for needle in [
        r#"for src in "$cmdpath" "$root" "$prefix" "$cmddevice""#,
        "set bootdisk=",
        "for pass in 1 2",
        r#"if [ "$devdisk" != "$bootdisk" ]"#,
    ] {
        assert!(probe.contains(needle), "probe missing {needle}");
    }
    let cfg = grub_cfg_content(&Settings::default());
    // Top level + both menuentry re-derivations use the probe.
    assert_eq!(cfg.matches("set bootdisk=").count(), 3);
    assert_eq!(cfg.matches("for pass in 1 2").count(), 3);
    // embed.cfg carries the identical probe (it is baked into
    // the GRUB images, so drift would reopen the hijack).
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let embed = std::fs::read_to_string(root.join("../grub/embed.cfg")).unwrap();
    assert!(embed.contains(&probe), "embed.cfg probe drifted from lib.rs");
    assert!(embed.contains("configfile ($bootdev)/bootra/grub.cfg"));

    // ImDisk: helper installs only its embedded copies (no
    // CopyFileW from the USB at all), and the engine no longer
    // writes driver files to either USB partition.
    let helper = std::fs::read_to_string(root.join("helper/BootraMount.rs")).unwrap();
    assert!(!helper.contains("CopyFileW"), "helper must not copy driver files from USB");
    assert!(helper.contains("fn mount_iso_imdisk(iso: &WBuf)"));
    let engine = std::fs::read_to_string(root.join("src/engine.rs")).unwrap();
    assert!(!engine.contains("IMDISK_SYS_64"), "engine must not embed/write imdisk files");
    assert!(engine.contains("embedded in helper since v0.7.6"));
    // Data-partition mirror folders are ACL-locked.
    assert!(engine.contains("lock_data_folder(&path, log)"));
    let args = icacls_lock_args(r"E:\bootra");
    assert_eq!(args[0], r"E:\bootra");
    assert!(args.iter().any(|a| a == "/inheritance:r"));
    assert!(args.iter().any(|a| a == "*S-1-5-32-544:(OI)(CI)F"));
    assert!(args.iter().any(|a| a == "*S-1-5-32-545:(OI)(CI)RX"));
    assert!(!args.iter().any(|a| a.contains("Everyone") || a.ends_with(":F") && a.contains("545")));
}

#[test]
fn v077_audit_high_fixes() {
    // Non-security audit (2026-12-23), Bootra High findings 1, 2,
    // 5 and 6 (3 is the deliberate public-source placeholder for
    // the fixed code; 4, stale helper binaries, is covered by
    // rebuilding the helpers - see build-helper.py).
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let gui = std::fs::read_to_string(root.join("src/gui.rs")).unwrap();
    let engine = std::fs::read_to_string(root.join("src/engine.rs")).unwrap();
    let helper = std::fs::read_to_string(root.join("helper/BootraMount.rs")).unwrap();
    let readme = std::fs::read_to_string(root.join("../README.md")).unwrap();

    // 1. Windows 10 1607+ DPI functions must not be statically
    // imported (Bootra.exe would not load on 8.1 / early 10);
    // they are resolved with GetProcAddress + pre-1607 fallbacks,
    // and the host minimum is stated in the README.
    for name in ["GetDpiForSystem", "GetDpiForWindow", "AdjustWindowRectExForDpi"] {
        assert!(
            !gui.contains(&format!("\n    fn {name}")),
            "{name} is statically imported again"
        );
        assert!(gui.contains(&format!("user32_proc(b\"{name}")), "{name} not resolved dynamically");
    }
    assert!(gui.contains("GetProcAddress(module, name.as_ptr())"));
    assert!(gui.contains("GetDeviceCaps(dc, 88)"), "system-DPI fallback missing");
    assert!(gui.contains("AdjustWindowRectEx(rect, style, menu, ex_style)"));
    assert!(readme.contains("Host requirement: Windows 8.1 or later"));

    // 2. notify_parent must post, not send: a synchronous
    // WM_COMMAND re-enters the control while its &mut state is
    // live in the caller (aliasing UB).
    let start = gui.find("fn notify_parent").unwrap();
    let end = gui[start..].find("fn state_of").unwrap() + start;
    let notify = &gui[start..end];
    assert!(notify.contains("PostMessageW("), "notify_parent must post");
    assert!(!notify.contains("SendMessageW("), "notify_parent must not send");

    // 5. The xHCI driver is staged into the installed Windows
    // only when drvload actually loaded it; the result must
    // never be discarded again (the incomplete 32-bit package
    // references xhcihlpr.sys, which is not bundled).
    assert!(!helper.contains("let _ = load_xhci_driver()"));
    assert!(helper.contains("*xhci_loaded = load_xhci_driver()"));
    assert!(helper.contains("if *xhci_loaded {\n                unattend = write_driver_unattend();"));

    // 6. A failed working-directory move in Update's Legacy
    // rewrite hides the boot partition again instead of leaking
    // its temporary drive letter.
    let start = engine.find("if safe_cwd").unwrap();
    let end = engine[start..].find("let data_removed").unwrap() + start;
    let block = &engine[start..end];
    assert!(
        block.matches("hide_boot_partition(snapshot, layout.boot_partition, log)").count() >= 2,
        "safe_cwd / remove-letter failure paths must hide the boot partition"
    );

    // Performance (High/Medium): verification compares bytes
    // directly instead of hashing both sides.
    assert!(engine.contains("if actual != expected {"));
    assert!(!engine.contains("sha256(&expected)"));
}

#[test]
fn update_check_version_compare_and_parse() {
    assert!(version_is_newer("0.7.9", "0.7.8"));
    assert!(version_is_newer("v0.8.0", "0.7.8"));
    assert!(version_is_newer("1.0", "0.7.8"));
    assert!(!version_is_newer("0.7.8", "0.7.8"));
    assert!(!version_is_newer("0.7.7", "0.7.8"));
    assert!(!version_is_newer("junk", "0.7.8"));
    assert!(!version_is_newer("0.7.9-beta", "0.7.8"));
    let body = r#"{"tag_name":"v0.8.0","html_url":"https://github.com/kiaashkan/Bootra/releases/tag/v0.8.0","assets":[{"name":"bootra-source.tar.gz","browser_download_url":"https://github.com/kiaashkan/Bootra/releases/download/v0.8.0/src.tar.gz"},{"name":"Bootra-v0.8.0.exe","browser_download_url":"https://github.com/kiaashkan/Bootra/releases/download/v0.8.0/Bootra-v0.8.0.exe"}]}"#;
    let info = parse_latest_release(body).unwrap();
    assert_eq!(info.version, "0.8.0");
    assert!(info.url.ends_with("Bootra-v0.8.0.exe"));
    // No exe asset (or a foreign one): nothing safe to download.
    assert!(parse_latest_release(r#"{"tag_name":"v0.8.0","html_url":"https://evil.example/x","assets":[]}"#).is_none());
    assert!(parse_latest_release(r#"{"tag_name":"v0.8.0","assets":[{"name":"Bootra.exe","browser_download_url":"https://evil.example/Bootra.exe"}]}"#).is_none());
    // User-approved check outcomes: newer / up to date / failed.
    assert!(matches!(
        classify_latest_release(Some(body), "0.7.9"),
        UpdateCheckOutcome::Newer(_)
    ));
    assert_eq!(
        classify_latest_release(Some(body), "0.8.0"),
        UpdateCheckOutcome::UpToDate
    );
    assert_eq!(
        classify_latest_release(Some(body), "0.9.0"),
        UpdateCheckOutcome::UpToDate
    );
    assert_eq!(classify_latest_release(None, "0.7.9"), UpdateCheckOutcome::Failed);
    assert_eq!(
        classify_latest_release(Some("not json"), "0.7.9"),
        UpdateCheckOutcome::Failed
    );
    assert!(parse_latest_release("{}").is_none());
    assert!(parse_latest_release("not json").is_none());
    assert!(licenses_text().contains(GITHUB_URL));
    assert!(licenses_text().contains("Built by KiA Ashkan, with the help of Muse"));
    // About stays compact: short description, creator credit, project
    // link; the component/license wall lives on GitHub, not here.
    let about = about_text();
    assert!(about.contains(&format!("Bootra v{APP_VERSION}")));
    assert!(about.contains("copy your Windows ISO files"));
    assert!(about.contains("Created by KiA Ashkan, with Muse"));
    assert!(about.contains("github.com/kiaashkan/Bootra"));
    assert!(!about.contains("GRUB"));
    assert!(about.lines().count() <= 10);
}


#[test]
fn self_update_verify_and_replace_with_rollback() {
    // Size + digest from the GitHub API are parsed and enforced.
    let mut data = vec![0u8; 1_100_000];
    data[0] = b'M';
    data[1] = b'Z';
    let digest = sha256_hex(&data);
    let body = format!(
        r#"{{"tag_name":"v0.8.0","assets":[{{"name":"Bootra-v0.8.0.exe","browser_download_url":"https://github.com/kiaashkan/Bootra/releases/download/v0.8.0/Bootra-v0.8.0.exe","size":{},"digest":"sha256:{}"}}]}}"#,
        data.len(),
        digest
    );
    let info = parse_latest_release(&body).unwrap();
    assert_eq!(info.size, data.len() as u64);
    assert_eq!(info.sha256.as_deref(), Some(digest.as_str()));
    assert!(verify_download(&info, &data).is_ok());
    assert!(verify_download(&info, &data[..data.len() - 1]).is_err());
    let mut corrupt = data.clone();
    corrupt[100] ^= 0xFF;
    assert!(verify_download(&info, &corrupt).is_err());
    assert!(verify_download(&info, b"MZ tiny").is_err());

    // Replace: current -> .old, download -> current; cleanup works.
    let dir = std::env::temp_dir().join(format!("bootra-selfupdate-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let current = dir.join("Bootra.exe");
    let downloaded = new_exe_path(&current);
    std::fs::write(&current, b"old").unwrap();
    std::fs::write(&downloaded, b"new").unwrap();
    let old = replace_exe(&current, &downloaded).unwrap();
    assert_eq!(std::fs::read(&current).unwrap(), b"new");
    assert_eq!(std::fs::read(&old).unwrap(), b"old");
    cleanup_old_exe(&current);
    assert!(!old.exists());

    // Rollback: download missing -> old exe restored, error shown.
    let missing = dir.join("Bootra.exe.new");
    assert!(replace_exe(&current, &missing).is_err());
    assert_eq!(std::fs::read(&current).unwrap(), b"new");
    let _ = std::fs::remove_dir_all(&dir);
}
