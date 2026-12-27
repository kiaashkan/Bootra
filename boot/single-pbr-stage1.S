# Bootra Single PBR stage 1 (org 0x7C5A, PBR offset 90).
# Prints '1', loads stage 2 (partition sectors 2..5) to 0x7E00.
# Error: prints 'E1' and halts. Assemble: as --32, ld -Ttext=0x7c5a.
    .code16
    .globl _start
_start:
    cli
    xorw %ax,%ax
    movw %ax,%ss
    movw $0x7c00,%sp
    movw %ax,%ds
    movw %ax,%es
    sti
    movb %dl,0xf902
    movb $'1',%al
    call print
    movw $0x500,%si
    movb $16,(%si)
    movb $0,1(%si)
    movw $4,2(%si)
    movw $0x7e00,4(%si)
    movw $0,6(%si)
    movl 0x7c1c,%eax
    addl $2,%eax
    movl %eax,8(%si)
    movl $0,12(%si)
    movb 0xf902,%dl
    movb $0x42,%ah
    int $0x13
    jc err
    jmp 0x7e00
err:
    movb $'E',%al
    call print
    movb $'1',%al
    call print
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
