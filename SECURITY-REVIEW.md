# Bootra Security and Reliability Review

| # | Severity | File | Lines | Vulnerability | Confidence |
|---|----------|------|-------|---------------|------------|
| 1 | 🟠 HIGH | `rust/src/lib.rs` | 40-48, 537-547 | `BOOTRA_FIXED_CODE` is the literal placeholder `BOOTRA-CODE-REPLACE-WITH-YOUR-OWN`, so the Update identity gate is predictable and any matching marker can enable Update on a foreign disk. A foreign disk could receive boot-file writes, though Prepare/format is not invoked. Replace the placeholder with a stable opaque release constant and update tests so the bad-marker case is distinct; ideally add a cryptographically random per-install code, but retain compatibility if older drives must remain updateable. | 9/10 |
| 2 | 🟠 HIGH | `rust/src/engine.rs` | 1616-1655, 2195-2225 | The raw Legacy write rechecks disk identity and partition style but does not re-read the partition layout or verify the real first-partition offset immediately before writing. If partitions are changed or the layout changes concurrently, the core write can target a sector that is now inside a volume and potentially damage data or overwrite partition metadata. Re-read and validate the partition table and first offset under the operation, and abort if it differs from the layout already proven safe. | 8/10 |
| 3 | 🟡 MEDIUM | `rust/src/engine.rs` | 2195-2235 | Update moves the process working directory to `std::env::temp_dir()` before removing drive letters, but `TEMP`/`TMP` may point onto the USB. That can leave a file handle or working-directory reference on a target volume, causing letter removal or restoration to fail and leaving the boot partition hidden or the data partition state inconsistent. Use a guaranteed system/temp location outside the selected disk or verify the current directory and temp directory do not belong to the target disk before letter removal. | 8/10 |
| 4 | 🟡 MEDIUM | `rust/src/lib.rs` | 843-931, 1137 | GRUB menu entries interpolate ISO filenames and folder paths directly into quoted `menuentry` arguments and shell variables. Filenames containing quotes, `$`, backslashes, or control characters can break the generated GRUB configuration, cause the wrong entry arguments to be parsed, or prevent the menu from loading. Escape all GRUB/variable metacharacters or reject unsafe filenames and surface a clear per-file diagnostic. | 8/10 |
| 5 | 🟡 MEDIUM | `rust/helper/BootraMount.rs` | 433-480, 2390-2470 | Fixed-capacity WinPE buffers silently truncate when a path exceeds roughly 1024 UTF-16 units. A deeply nested or long ISO path can be shortened before `CreateFileW`/mounting, potentially causing the wrong file to be tested or a valid ISO to be reported missing. Use a sufficiently bounded 32K-plus path model, detect overflow explicitly, and fail with a clear “path too long” message instead of silently truncating. | 7/10 |
| 6 | ⚪ LOW | `rust/tests/logic.rs` | 1214-1223 | The `fixed_code_gate_no_legacy_migration` test is failing in the baseline: the first “bad” marker is identical to `BOOTRA_FIXED_CODE`, so the test contradicts the implementation and cannot serve as a regression check. Make the bad marker differ from the real constant and keep the fixed-code gate test distinct from the intentional placeholder value. | 10/10 |

## Why these are the important findings

- The Update gate and raw Legacy write are the only findings with a direct disk-safety impact. The marker constant weakens drive identification, and the raw-sector path needs an immediate layout recheck.
- The GRUB and WinPE path findings are boot-reliability issues: unusual ISO names or long paths can break or misidentify boot entries.
- The working-directory issue can leave a partially prepared/updated drive in an inconsistent Explorer state.

## Areas reviewed and no issue found

- The SHA-256 implementation passed the standard vectors.
- JSON parsing and pure disk-layout helpers are structurally constrained and have focused tests.
- Disk safety rejects non-USB, boot, system, unknown-number, and invalid-size disks.
- The Prepare and Update paths re-check disk identity and drive-letter ownership immediately before most writes.
- The helper uses fixed Win32 APIs and does not invoke shell commands for runtime disk operations.

## Validation

`cargo test --quiet --test logic` ran 30 tests: 28 passed, 1 failed, and 1 was ignored. The failure is `fixed_code_gate_no_legacy_migration` in `rust/tests/logic.rs:1223`, described above.
