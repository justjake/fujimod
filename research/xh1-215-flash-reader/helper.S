.syntax unified
.arm
.global flash_reader
.type flash_reader, %function
flash_reader:
    push {r4, lr}
    add  r4, pc, #0x34           @ r4 = 0x700040: request {1, source, size, destination}
    ldm  r4, {r0, r1, r2, r3}
    mov  r0, r3                  @ flash_read_wait(dest, src, size, 1)
    mov  r3, #1
    ldr  r12, literal
    blx  r12
    str  r0, [r4, #20]           @ result+4: status
    ldm  r4, {r1, r2, r3, r12}   @ reload the request words
    strd r2, [r4, #28]           @ result+12..16: source, size
    str  r12, [r4, #36]          @ result+20: destination
    ldr  r0, [r4, #24]           @ result+8: call counter
    add  r0, r0, #1
    str  r0, [r4, #24]
    mov  r0, #0
    pop  {r4, pc}
@ 0x40: request (written by the host before every call)
    .space 16
@ 0x50: result {ok, status, calls, source, size, destination}
    .word 1
    .word 0
    .word 0
    .word 0
    .word 0
    .word 0
literal:
    .word 0xc7ef48
.size flash_reader, .-flash_reader
