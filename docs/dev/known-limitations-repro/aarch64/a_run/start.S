/* Bare-metal EL1 entry for qemu-system-aarch64 -M virt. Sets the stack,
 * enables FP/SIMD (CPACR_EL1.FPEN = 0b11), points TPIDR_EL0 at a zeroed TLS
 * block (local-exec TLS: variable at TP + 16 + offset), zeroes .bss, runs
 * main, and exits QEMU through semihosting SYS_EXIT with main's status. */
.section .text.boot,"ax"
.globl _start
_start:
    ldr  x0, =__stack_top
    mov  sp, x0
    mov  x0, #(3 << 20)
    msr  cpacr_el1, x0
    isb
    ldr  x0, =__bss_start
    ldr  x1, =__bss_end
1:  cmp  x0, x1
    b.hs 2f
    str  xzr, [x0], #8
    b    1b
2:  ldr  x0, =tls_area
    msr  tpidr_el0, x0
    bl   main
    .globl semihost_exit
semihost_exit:
    sxtw x0, w0
    sub  sp, sp, #16
    mov  x2, #0x0026
    movk x2, #0x2, lsl #16      /* ADP_Stopped_ApplicationExit = 0x20026 */
    str  x2, [sp]
    str  x0, [sp, #8]
    mov  x1, sp
    mov  w0, #0x18              /* SYS_EXIT */
    hlt  #0xf000
3:  b    3b
