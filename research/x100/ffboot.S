@ X100 (fw 2.11) SD-card loader, ffboot.bin
@
@ The boot ROM loads this file raw at address 0 and enters it at offset 0,
@ so the exception vectors below are live while it runs. It copies itself to
@ SRAM 0xfff00800, loads all of ffuser.bin to 0x40000000 with the ROM file API,
@ then enters the pre-start routine at 0x2c800 in the loaded image. That
@ routine builds the flash mirror and jumps to the firmware reset handler at
@ 0x20000 (see x100_card.py).
@
@ Requirements this loader meets (each was needed on the X100):
@  - IRQs masked first.
@  - I-cache invalidated (ICIALLU) after the copy to SRAM, before jumping to it.
@  - Keeps the ROM's stack pointer. Setting sp = 0xfff01ff8 makes ROM open()
@    data-abort (PC 0x80001690, DFAR 0xfff01fdc).
@  - Never reads 0xfff00000 (no "*(*(fs)) + 0x20 == size" check).
@  - Reads in chunks of at most 0x8000 with the ROM's u16 count.
@
@ Status lamp: a fault or a failed ROM call ends in "report", which blinks the
@ green lamp forever (long on, A blinks, B blinks). It never writes storage.
@   A=9 B=6   ROM open() failed (A=10: a read failed or came back short)
@   B=1 undefined instruction, 2 prefetch abort, 4 IRQ, 5 SWI/FIQ
@   data abort: two groups of 8 blinks, nibbles of the abort PC and DFAR
@   A=13 B=7  code reached the trap word written at 0x3f000
@ This lamp code is not needed to boot; it is kept so the bytes match the
@ loader that booted the camera.
@
@ Build (free LLVM tools):
@   clang --target=armv7a-none-eabi -c ffboot.S -o ffboot.o
@   ld.lld -Ttext=0 --oformat=binary ffboot.o -o ffboot.bin
@ ffboot.bin: 1056 bytes, sha256 in x100_card.py (FFBOOT_SHA256).

	.syntax unified
	.arm
	.text
	.global _start

	.equ ROM_OPEN,   0x80001a74   @ r0 = name -> 0 on success
	.equ ROM_READ,   0x80001b38   @ (dest, len <= 0x8000, &u16 count) -> 0
	.equ SRAM,       0xfff00800
	.equ GPIO,       0xfff893c0   @ lamp block: hi16 mask, lo16 value
	.equ LOAD,       0x40000000   @ uncached alias of DRAM 0
	.equ USER_SIZE,  0x02f1db68   @ length of ffuser.bin
	.equ PRESTART,   0x2c800

_start:
	b	reset                 @ 0x00 reset
	b	vec_undef             @ 0x04 undefined
	b	vec_5                 @ 0x08 swi
	b	vec_prefetch          @ 0x0c prefetch abort
	b	vec_dabort            @ 0x10 data abort
	b	vec_5                 @ 0x14 reserved
	b	vec_irq               @ 0x18 irq
	b	vec_5                 @ 0x1c fiq
vec_undef:
	mov	r4, #1
	b	report
vec_prefetch:
	mov	r4, #2
	b	report
vec_dabort:
	b	abort_dump
	b	report
vec_irq:
	mov	r4, #4
	b	report
vec_5:
	mov	r4, #5

@ report: blink "long, A, B" forever. A = r9 (or status word if set), B = r4.
report:
	cpsid	aif
report_go:
	b	report_loop
	@ unused older blink sequence, kept for byte identity
	mov	r3, #0x3c00000
	bl	delay
	bl	lamp_off
	mov	r3, #0xa00000
	bl	delay
	mov	r5, r4
1:	bl	lamp_on
	mov	r3, #0xa00000
	bl	delay
	bl	lamp_off
	mov	r3, #0xa00000
	bl	delay
	subs	r5, r5, #1
	bne	1b
	mov	r3, #0x1400000
	bl	delay
	b	report_go

reset:
	mrs	r11, cpsr             @ ROM's mode bits, restored before ROM calls
	cpsid	aif                   @ mask IRQ/FIQ/aborts first
	@ lamp GPIO setup (two pins)
	movw	r0, #0x93d8
	movt	r0, #0xfff8
	ldr	r2, [r0]
	movw	r1, #3
	movt	r1, #0
	bic	r2, r2, r1
	str	r2, [r0]
	movw	r0, #0x93cc
	movt	r0, #0xfff8
	movw	r1, #0
	movt	r1, #3
	str	r1, [r0]
	movw	r0, #0x93c8
	movt	r0, #0xfff8
	movw	r1, #1
	movt	r1, #1
	str	r1, [r0]
	movw	r0, #0x93c0
	movt	r0, #0xfff8
	movw	r1, #1
	movt	r1, #1
	str	r1, [r0]
	movw	r0, #0x93c4
	movt	r0, #0xfff8
	movw	r1, #1
	movt	r1, #1
	str	r1, [r0]
	movw	r0, #0x93d8
	movt	r0, #0xfff8
	ldr	r2, [r0]
	movw	r1, #0x30
	movt	r1, #0
	bic	r2, r2, r1
	str	r2, [r0]
	movw	r0, #0x93cc
	movt	r0, #0xfff8
	movw	r1, #0
	movt	r1, #0x30
	str	r1, [r0]
	movw	r0, #0x93c8
	movt	r0, #0xfff8
	movw	r1, #4
	movt	r1, #4
	str	r1, [r0]
	movw	r0, #0x93c0
	movt	r0, #0xfff8
	movw	r1, #0
	movt	r1, #4
	str	r1, [r0]
	movw	r0, #0x93c4
	movt	r0, #0xfff8
	movw	r1, #4
	movt	r1, #4
	str	r1, [r0]

	@ copy the whole loader (0x420 bytes) from 0 to SRAM 0xfff00800
	movw	r6, #(SRAM & 0xffff)
	movt	r6, #(SRAM >> 16)
	mov	r9, #5
	mov	r0, #0
	mov	r1, r6
	movw	r2, #0x420
1:	ldr	r3, [r0], #4
	str	r3, [r1], #4
	subs	r2, r2, #4
	bne	1b
	dsb	sy
	mov	r0, #0
	mcr	p15, 0, r0, c7, c5, 0  @ ICIALLU
	dsb	sy
	isb	sy
	add	r0, r6, #(sram_entry - _start)
	add	r0, r0, #0
	bx	r0

sram_entry:                           @ now running from 0xfff00800
	mov	r9, #9
	str	r9, [r6, #(status - _start)]
	msr	cpsr_c, r11           @ ROM mode bits back for the ROM calls
	movw	r0, #0x35c          @ = name - _start (checked below)
	add	r0, r0, r6
	movw	r3, #(ROM_OPEN & 0xffff)
	movt	r3, #(ROM_OPEN >> 16)
	blx	r3                    @ open("ffuser.bin"); sp is still the ROM's
	cmp	r0, #0
	bne	rom_failed
	sub	sp, sp, #8            @ u16 count lives at [sp]
	mov	r4, #0                @ bytes loaded
	movw	r7, #(USER_SIZE & 0xffff)
	movt	r7, #(USER_SIZE >> 16)
	sub	r6, pc, #(. + 8 - _start)
	mov	r0, #10
	str	r0, [r6, #(status - _start)]
	bl	lamp_off
read_loop:
	rsb	r5, r4, r7
	cmp	r5, #0x8000
	movhs	r5, #0x8000
	mov	r0, #0
	strh	r0, [sp]
	add	r0, r4, #LOAD
	mov	r1, r5
	mov	r2, sp
	movw	r3, #(ROM_READ & 0xffff)
	movt	r3, #(ROM_READ >> 16)
	blx	r3                    @ read(LOAD + r4, r5, &count)
	cmp	r0, #0
	bne	rom_failed
	ldrh	r0, [sp]
	cmp	r0, r5
	bne	rom_failed
	add	r4, r4, r5
	nop
	nop
	cmp	r4, r7
	blo	read_loop

	sub	r6, pc, #(. + 8 - _start)
	mrc	p15, 0, r0, c1, c0, 0  @ save SCTLR for the trap path
	str	r0, [r6, #(saved_sctlr - _start)]
	@ diagnostic trap at 0x3f000: "ldr pc, [pc, #-4]; .word trap"
	movw	r1, #0xf000
	movt	r1, #0x4003
	movw	r0, #0xf004
	movt	r0, #0xe51f
	str	r0, [r1]
	add	r0, r6, #(trap - _start)
	str	r0, [r1, #4]
	bl	lamp_off
	mov	r0, #0
	mcr	p15, 0, r0, c7, c5, 0  @ ICIALLU before running loaded code
	dsb	sy
	isb	sy
	mov	r0, #PRESTART         @ flash mirror, then firmware at 0x20000
	bx	r0

trap:
	sub	r6, pc, #(. + 8 - _start)
	ldr	r0, [r6, #(saved_sctlr - _start)]
	mcr	p15, 0, r0, c1, c0, 0
	isb	sy
	mov	r0, #13
	str	r0, [r6, #(status - _start)]
	mov	r4, #7
	b	report
saved_sctlr:
	.word	0
rom_failed:
	mov	r4, #6
	b	report
	.word	0, 0, 0

@ abort_dump: blink nibbles of the abort address and DFAR (data abort vector)
abort_dump:
	sub	r6, lr, #8
	mrc	p15, 0, r7, c6, c0, 0  @ DFAR
	mov	r8, #2
2:	bl	lamp_on
	mov	r3, #0x1400000
	bl	delay
	bl	lamp_off
	mov	r3, #0xf00000
	bl	delay
	mov	r9, #8
	b	dump_nibbles

lamp_on:
	movw	r1, #(GPIO & 0xffff)
	movt	r1, #(GPIO >> 16)
	movw	r2, #1
	movt	r2, #1
	str	r2, [r1, #8]
	str	r2, [r1, #4]
	str	r2, [r1]
	movw	r2, #4
	movt	r2, #4
	str	r2, [r1, #8]
	mov	r3, #0x40000
	str	r3, [r1]
	str	r2, [r1, #4]
	bx	lr
lamp_off:
	movw	r1, #(GPIO & 0xffff)
	movt	r1, #(GPIO >> 16)
	mov	r2, #0x50000
	str	r2, [r1, #8]
	str	r2, [r1, #4]
	str	r2, [r1]
	bx	lr
delay:
	subs	r3, r3, #1
	bne	delay
	bx	lr
name:
	.asciz	"ffuser.bin"
	.byte	0
report_loop:
	ldr	r0, status
	nop
	cmp	r0, #0
	movne	r9, r0
1:	bl	lamp_on
	mov	r3, #0x1400000
	bl	delay
	bl	lamp_off
	mov	r3, #0xf00000
	bl	delay
	mov	r0, r9
	bl	blink
	mov	r0, r4
	bl	blink
	mov	r3, #0xf00000
	bl	delay
	b	1b
blink:                                @ r0 short blinks, then a gap
	mov	r10, lr
	movs	r5, r0
	beq	3f
4:	bl	lamp_on
	mov	r3, #0x500000
	bl	delay
	bl	lamp_off
	mov	r3, #0x500000
	bl	delay
	subs	r5, r5, #1
	bne	4b
3:	mov	r3, #0xf00000
	bl	delay
	bx	r10
status:
	.word	0
dump_nibbles:
	ror	r6, r6, #28
	and	r0, r6, #15
	add	r0, r0, #1
	bl	blink
	subs	r9, r9, #1
	bne	dump_nibbles
	eor	r6, r6, r7            @ swap r6/r7
	eor	r7, r6, r7
	eor	r6, r6, r7
	subs	r8, r8, #1
	bne	2b
	mov	r3, #0x2800000
	bl	delay
	b	abort_dump + 8

	.if (name - _start) != 0x35c
	.error "name moved"
	.endif
	.if (. - _start) != 0x420
	.error "size changed"
	.endif
