#!/bin/bash
# Rebuilds the patched GRUB progress module for all three targets
# and the GRUB images embedding it. Expects a GRUB 2.12 source tree
# ($S), stock module dirs ($D, Debian grub-*-bin layout), shim
# include dirs, and grub-mkimage; see NOTES.md.
#
# CRITICAL (v0.5.0 fix): x86_64-efi must use -mcmodel=large, like
# stock GRUB. The v0.4.9 build omitted it, producing R_X86_64_32 /
# R_X86_64_32S absolute relocations; when shim/firmware loaded GRUB
# high in memory, GRUB's module relocator failed with
# "relocation out of range" on real hardware (QEMU loaded it low
# and passed). With -mcmodel=large every relocation is R_X86_64_64,
# matching the stock module. Verify after building:
#   readelf -r progress.mod | grep R_X86_64   # only R_X86_64_64
set -e
B=${B:-~/build-tmp/bootra049}
S=${S:-$B/grub-2.12}
D=${D:-~/build-tmp/bootra048/root/usr/lib/grub}
SRC=$(dirname "$0")/progress.c
common="-O2 -ffreestanding -fno-builtin -fno-stack-protector -fno-pie -fcf-protection=none -fno-asynchronous-unwind-tables -Wall -Wextra -I$S/include"
gcc $common '-DGRUB_FILE="progress.c"' -m64 -mcmodel=large -mno-red-zone -mno-mmx -mno-sse -mno-sse2 -DGRUB_MACHINE=1 -DGRUB_MACHINE_EFI=1 -I$B/shim-x64 -I$D/x86_64-efi -c $SRC -o $B/mods/x86_64-efi/progress.o
gcc $common '-DGRUB_FILE="progress.c"' -m32 -march=i386 -mno-mmx -mno-sse -DGRUB_MACHINE=1 -DGRUB_MACHINE_EFI=1 -I$B/shim-i386 -I$D/i386-efi -c $SRC -o $B/mods/i386-efi/progress.o
gcc $common '-DGRUB_FILE="progress.c"' -m32 -march=i386 -mrtd -mregparm=3 -mno-mmx -mno-sse -DGRUB_MACHINE=1 -DGRUB_MACHINE_PCBIOS=1 -I$B/shim-pc -I$D/i386-pc -c $SRC -o $B/mods/i386-pc/progress.o
for d in x86_64-efi i386-efi i386-pc; do
  objcopy --add-section .modname=$B/modname.bin --add-section .moddeps=$B/moddeps.bin $B/mods/$d/progress.o $B/mods/$d/progress.mod
  cp $B/mods/$d/progress.mod $B/moddirs/$d/progress.mod
done
export LD_LIBRARY_PATH=${LD_LIBRARY_PATH:-~/build-tmp/bootra048/stub}
MK=${MK:-~/build-tmp/bootra048/root/usr/bin/grub-mkimage}
EMB=${EMB:-$(dirname "$0")/embed.cfg}
test -f "$EMB" || { echo "embed.cfg not found: $EMB" >&2; exit 1; }
EFI="terminal priority_queue datetime bufio boot net gettext extcmd crypto normal configfile search_label search_fs_uuid search_fs_file search regexp loopback disk loadenv echo sleep test true mmap acpi halt reboot fshelp fat ntfs ntfscomp iso9660 udf part_msdos part_gpt minicmd ls cat probe read video relocator linux efinet chain video_fb efi_gop video_cirrus video_bochs efi_uga all_video progress"
PC="terminal priority_queue datetime bufio boot net gettext extcmd crypto verifiers normal configfile search_label search_fs_uuid search_fs_file search regexp loopback disk loadenv echo sleep test true mmap acpi halt relocator reboot fshelp fat ntfs ntfscomp iso9660 udf part_msdos part_gpt minicmd ls cat probe read video video_fb vbe linux linux16 drivemap biosdisk chain pci video_cirrus video_bochs vga all_video progress"
$MK -O x86_64-efi -d $B/moddirs/x86_64-efi -o $B/out/grubx64.efi -p /bootra -c $EMB $EFI
$MK -O i386-efi -d $B/moddirs/i386-efi -o $B/out/grubia32.efi -p /bootra -c $EMB $EFI
$MK -O i386-pc -d $B/moddirs/i386-pc -o $B/out/core.img -p /bootra -c $EMB $PC
cp $B/out/core.img $B/out/grubx64.efi $B/out/grubia32.efi "$(dirname "$0")/../rust/assets/"
ls -l $B/out/
