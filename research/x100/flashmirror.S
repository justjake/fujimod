@ X100 (fw 2.11) flash mirror: pre-start copy and flash-read hook.
@
@ The firmware reads its installed data (16 KiB pages) through the app
@ function at 0x7aef10 (r0 = first page, r1 = page count, r2 = dest; returns
@ 0). On the card, FujiMod appends that data after the RAM image in
@ ffuser.bin, at file offset 0xed5900, 0x2048268 bytes, so after the loader
@ runs it sits at 0x40ed5900.
@
@ Stage 1 of the firmware zeroes 0x1800-0x3fff (its stacks), and the ROM file
@ API never returns once the firmware runs, so the card's reader cannot live at
@ 0x2000 or read the card at runtime. Instead:
@  - prestart (0x2c800, called by ffboot.bin) copies the data to 0x4b000000,
@    pads it with 0xff to 0x204c000 bytes, stores a word sum per page at
@    0x4affc000, then enters the firmware reset handler at 0x20000.
@  - flash_read (replaces the body of 0x7aef10) copies pages from the mirror,
@    after checking the page range and each page's sum.
@ The mirror is uncached DRAM above everything the firmware uses and stays
@ valid at runtime.
@
@ Build: clang --target=armv7a-none-eabi -c flashmirror.S -o flashmirror.o
@ x100_card.py carries the same words; test_x100_card.py checks they match.

	.syntax unified
	.arm

	.equ MIRROR, 0x4b000000
	.equ PAGES,  0x813            @ 0x204c000 / 0x4000

	.section .prestart, "ax"      @ linked at 0x2c800
	.global prestart
prestart:
	movw	r0, #0x5900           @ src = 0x40ed5900
	movt	r0, #0x40ed
	mov	r1, #MIRROR
	movw	r2, #0x8268           @ 0x2048268 bytes
	movt	r2, #0x204
1:	ldr	r3, [r0], #4
	str	r3, [r1], #4
	subs	r2, r2, #4
	bne	1b
	mvn	r3, #0                @ pad with 0xff up to 0x4d04c000
	movw	r2, #0xc000
	movt	r2, #0x4d04
2:	str	r3, [r1], #4
	cmp	r1, r2
	blo	2b
	mov	r6, #MIRROR           @ per-page word sums at 0x4affc000
	sub	r7, r6, #0x4000
	mov	r0, #0
3:	add	r3, r6, r0, lsl #14
	mov	r4, #0
	mov	r5, #0x1000
4:	ldr	r12, [r3], #4
	add	r4, r4, r12
	subs	r5, r5, #1
	bne	4b
	str	r4, [r7, r0, lsl #2]
	add	r0, r0, #1
	movw	r12, #PAGES
	cmp	r0, r12
	blo	3b
	mov	r0, #0x20000          @ firmware reset handler
	bx	r0

	.section .flash_read, "ax"    @ linked at 0x7aef10
	.global flash_read
flash_read:
	push	{r4, r5, r6, r7, r8, lr}
	add	r3, r0, r1
	movw	r12, #PAGES
	cmp	r3, r12
	movhi	r4, #1                @ page range outside the image
	bhi	halt
	mov	r6, #MIRROR
	sub	r7, r6, #0x4000
5:	cmp	r1, #0
	beq	done
	add	r3, r6, r0, lsl #14
	mov	r4, #0
	mov	r5, #0x1000
6:	ldr	r12, [r3], #4
	add	r4, r4, r12
	subs	r5, r5, #1
	bne	6b
	ldr	r12, [r7, r0, lsl #2]
	cmp	r4, r12
	movne	r4, #2                @ mirror page was overwritten
	bne	halt
	sub	r3, r3, #0x4000
	mov	r5, #0x4000
7:	ldrb	r12, [r3], #1         @ bytewise: dest may be unaligned
	strb	r12, [r2], #1
	subs	r5, r5, #1
	bne	7b
	add	r0, r0, #1
	sub	r1, r1, #1
	b	5b
done:	mov	r0, #0
	pop	{r4, r5, r6, r7, r8, pc}
halt:	cpsid	aif               @ blink "1, r4" with ffboot.bin's report code
	movw	r6, #0x0800           @ (it stays in SRAM at 0xfff00800)
	movt	r6, #0xfff0
	ldr	r0, [r6, #0x2b8]      @ loader's saved SCTLR
	mcr	p15, 0, r0, c1, c0, 0
	isb	sy
	mov	r5, #1
	str	r5, [r6, #0x3e4]      @ loader status word
	add	r6, r6, #0x44         @ loader 'report'
	bx	r6
