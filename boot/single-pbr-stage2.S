# Bootra Single PBR stage 2 (org 0x7E00, partition sectors 2..5).
# Prints '2', walks FAT32 root chain, loads BOOTMGR via FAT chain
# to 2000:0000 (bounded by file size and INT 12h low memory),
# prints '3', jumps. Errors print text and halt.
# BPB read from PBR at 0x7C00.
# Assemble: as --32 -o s2.o single-pbr-stage2.S
#           ld -m elf_i386 -Ttext=0x7e00 --oformat binary -o s2.bin s2.o
    .code16
    .globl _start
_start:
    cld
    movb $'2',%al
    call print
    movw $0x7c00,%bp
    movl 0x7c1c,%eax
    movzwl 14(%bp),%ecx
    addl %ecx,%eax
    movl %eax,fat_lba
    movzbl 16(%bp),%ecx
    movl 36(%bp),%edx
    imull %ecx,%edx
    addl %eax,%edx
    movl %edx,data_lba
    movl 44(%bp),%eax
    andl $0x0fffffff,%eax
    movl %eax,cluster
root_cluster:
    movl cluster,%eax
    call cluster_lba
    movzbl 13(%bp),%ecx
root_sector:
    pushl %ecx
    pushl %eax
    movw $0x1000,%bx
    movw %bx,%es
    xorw %bx,%bx
    call read_sector
    popl %eax
    incl %eax
    xorw %di,%di
root_entry:
    cmpb $0,%es:(%di)
    je missing
    cmpb $0xe5,%es:(%di)
    je next_entry
    movb %es:11(%di),%al
    movb %al,%ah
    andb $0x0f,%ah
    cmpb $0x0f,%ah
    je next_entry
    testb $0x18,%al
    jnz next_entry
    pushw %di
    movw $name,%si
    movw $11,%cx
    repe cmpsb %es:(%di),%ds:(%si)
    popw %di
    je found
next_entry:
    addw $32,%di
    cmpw $512,%di
    jb root_entry
    popl %ecx
    loop root_sector
    movl cluster,%eax
    call next_cluster
    cmpl $0x0ffffff8,%eax
    jae missing
    movl %eax,cluster
    jmp root_cluster
found:
    popl %eax
    popl %ecx
    movl %es:28(%di),%eax
    testl %eax,%eax
    jz missing
    addl $511,%eax
    jnc size_ok
    jmp too_big
size_ok:
    shrl $9,%eax
    movl %eax,sectors_left
    movzwl %es:20(%di),%eax
    shll $16,%eax
    movzwl %es:26(%di),%ecx
    orl %ecx,%eax
    andl $0x0fffffff,%eax
    cmpl $2,%eax
    jb missing
    movl %eax,cluster
    # Check conventional memory limit via INT 12h (KiB below EBDA).
    int $0x12
    movzwl %ax,%eax
    shll $6,%eax
    cmpl $0x2000,%eax
    jbe too_big
    subl $0x2000,%eax
    shrl $5,%eax
    cmpl %eax,sectors_left
    ja too_big
    movw $0x2000,load_seg
load_cluster:
    movl cluster,%eax
    call cluster_lba
    movzbl 13(%bp),%ecx
load_sector:
    cmpl $0,sectors_left
    je done
    pushl %ecx
    pushl %eax
    movw load_seg,%es
    xorw %bx,%bx
    call read_sector
    popl %eax
    incl %eax
    addw $0x20,load_seg
    decl sectors_left
    popl %ecx
    loop load_sector
    cmpl $0,sectors_left
    je done
    movl cluster,%eax
    call next_cluster
    cmpl $0x0ffffff8,%eax
    jae done
    movl %eax,cluster
    jmp load_cluster
done:
    movb $'3',%al
    call print
    movb 0xf902,%dl
    ljmp $0x2000,$0
too_big:
    movw $msg_big,%si
    jmp print_msg
missing:
    movw $msg,%si
print_msg:
msg_loop:
    lodsb
    testb %al,%al
    jz hang
    call print
    jmp msg_loop
hang:
    hlt
    jmp hang
print:
    pushw %bx
    movb $0x0e,%ah
    xorw %bx,%bx
    int $0x10
    popw %bx
    ret
cluster_lba:
    subl $2,%eax
    movzbl 13(%bp),%ecx
    imull %ecx,%eax
    addl data_lba,%eax
    ret
next_cluster:
    shll $2,%eax
    movl %eax,%ecx
    shrl $9,%eax
    addl fat_lba,%eax
    pushl %ecx
    xorw %bx,%bx
    movw %bx,%es
    movw $0x600,%bx
    call read_sector
    popl %ecx
    andl $0x1ff,%ecx
    movw %cx,%bx
    movl 0x600(%bx),%eax
    andl $0x0fffffff,%eax
    ret
read_sector:
    pushw %si
    pushw %dx
    movw $0x500,%si
    movb $16,(%si)
    movb $0,1(%si)
    movw $1,2(%si)
    movw %bx,4(%si)
    movw %es,%dx
    movw %dx,6(%si)
    movl %eax,8(%si)
    movl $0,12(%si)
    movb 0xf902,%dl
    movb $0x42,%ah
    int $0x13
    jc read_err
    popw %dx
    popw %si
    ret
read_err:
    movb $'E',%al
    call print
    movb $'2',%al
    call print
    jmp hang
name: .ascii "BOOTMGR    "
msg: .asciz "BOOTMGR missing\r\n"
msg_big: .asciz "BOOTMGR too big\r\n"
.align 4
fat_lba: .long 0
data_lba: .long 0
cluster: .long 0
sectors_left: .long 0
load_seg: .word 0
