    .code16
    .org 0x7C5A
    # ---- Stage 1: bytes 90..510 of PBR (jumped to from offset 0) ----
    # Loaded at 0000:7C00 by our MBR code; DL = boot drive,
    # DS:SI -> partition entry. BPB occupies bytes 0..89.
stage1:
    cli
    xorw %ax, %ax
    movw %ax, %ss
    movw $0x7C00, %sp
    movw %ax, %ds
    movw %ax, %es
    sti
    movb %dl, drive
    # DAP at 0500: read 4 sectors (stage2) from partition+2 to 7E00
    movw $0x0500, %si
    movb $16, (%si)
    movb $0, 1(%si)
    movw $4, 2(%si)
    movw $0x7E00, 4(%si)
    movw $0, 6(%si)
    movl 0x7C1C, %eax
    addl $2, %eax
    movl %eax, 8(%si)
    movl $0, 12(%si)
    movb drive, %dl
    movb $0x42, %ah
    int $0x13
    jc hang
    jmp stage2
hang:
    hlt
    jmp hang
drive: .byte 0x80
    .org 0x7E00
    # ---- Stage 2: loaded at 7E00 (file offset 512) ----
    # Variables (absolute addresses: org base is 7C00 at runtime,
    # assembler org 0, so add 0x7C00 via BP-relative? No: we set
    # DS=0 and use labels + 0x7C00 through .equ trick below.)
stage2:
    movw $0x7C00, %bp
    # fat_start = hidden + reserved
    movl 0x7C1C, %eax
    movzwl 14(%bp), %ecx
    addl %ecx, %eax
    movl %eax, fat_start
    # data_start = fat_start + nfats * fatsz32
    movzbl 16(%bp), %ecx
    movl 36(%bp), %edx
    imull %ecx, %edx
    addl %eax, %edx
    movl %edx, data_start
    # search root dir chain for BOOTMGR
    movl 44(%bp), %eax
    movl %eax, cur_clus
search_clus:
    movl cur_clus, %eax
    call clus_to_lba
    movzbl 13(%bp), %ecx       # sectors per cluster
    movw $0x1000, %bx          # buffer seg 1000:0000
search_sec:
    pushl %ecx
    pushl %eax
    movw %bx, %es
    xorw %bx, %bx
    call read_lba              # eax=LBA, es:bx=buf, 1 sector
    pop %eax
    incl %eax
    xorw %di, %di
search_entry:
    cmpb $0, %es:(%di)
    je notfound
    cmpb $0xE5, %es:(%di)
    je next_entry
    movb %es:11(%di), %al
    andb $0x0F, %al
    cmpb $0x0F, %al            # LFN entry
    je next_entry
    pushw %di
    movw $bootmgr_name, %si
    movw $11, %cx
    repe cmpsb                 # ds:si vs es:di
    popw %di
    je found
next_entry:
    addw $32, %di
    cmpw $512, %di
    jb search_entry
    pop %ecx
    loop search_sec
    # next root cluster
    movl cur_clus, %eax
    call next_clus
    cmpl $0x0FFFFFF8, %eax
    jae notfound
    movl %eax, cur_clus
    jmp search_clus
found:
    popl %eax
    popl %ecx                  # discard saved counters
    movzwl %es:20(%di), %eax
    shll $16, %eax
    movzwl %es:26(%di), %ecx
    orl %ecx, %eax
    movl %eax, cur_clus
    movw $0x2000, load_seg
load_clus:
    movl cur_clus, %eax
    call clus_to_lba
    movzbl 13(%bp), %ecx
load_sec:
    pushl %ecx
    pushl %eax
    movw load_seg, %es
    xorw %bx, %bx
    call read_lba
    pop %eax
    incl %eax
    addw $32, load_seg         # 512 bytes = 32 paragraphs
    pop %ecx
    loop load_sec
    movl cur_clus, %eax
    call next_clus
    cmpl $0x0FFFFFF8, %eax
    jae boot
    movl %eax, cur_clus
    jmp load_clus
boot:
    movb drive, %dl
    ljmp $0x2000, $0x0000
notfound:
    movw $err_msg, %si
print:
    lodsb
    testb %al, %al
    jz hang2
    movb $0x0E, %ah
    int $0x10
    jmp print
hang2:
    hlt
    jmp hang2

# eax=cluster -> eax=LBA of first sector
clus_to_lba:
    subl $2, %eax
    movzbl 13(%bp), %ecx
    imull %ecx, %eax
    addl data_start, %eax
    ret

# eax=cluster -> eax=next cluster (FAT read into 0600)
next_clus:
    shll $2, %eax              # byte offset in FAT
    movl %eax, %ecx
    shrl $9, %eax
    addl fat_start, %eax
    pushl %ecx
    xorw %bx, %bx
    movw %bx, %es
    movw $0x0600, %bx
    call read_lba
    pop %ecx
    andl $511, %ecx
    movw %cx, %bx
    movl 0x0600(%bx), %eax
    andl $0x0FFFFFFF, %eax
    ret

# eax=LBA, es:bx=buffer; reads 1 sector via EDD; hangs on error
read_lba:
    pushw %si
    pushw %dx
    movw $0x0500, %si
    movb $16, (%si)
    movb $0, 1(%si)
    movw $1, 2(%si)
    movw %bx, 4(%si)
    movw %es, %dx
    movw %dx, 6(%si)
    movl %eax, 8(%si)
    movl $0, 12(%si)
    movb drive, %dl
    movb $0x42, %ah
    int $0x13
    jc hang2
    popw %dx
    popw %si
    ret

bootmgr_name: .ascii "BOOTMGR    "
err_msg: .asciz "BOOTMGR missing\r\n"
fat_start: .long 0
data_start: .long 0
cur_clus: .long 0
load_seg: .word 0
