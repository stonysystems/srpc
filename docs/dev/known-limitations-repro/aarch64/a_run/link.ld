ENTRY(_start)
SECTIONS {
  . = 0x40100000;
  .text : { *(.text.boot) *(.text*) }
  .rodata : { *(.rodata*) }
  .data : { *(.data*) }
  .tdata : { *(.tdata*) }
  .tbss : { *(.tbss*) }
  . = ALIGN(16);
  .bss (NOLOAD) : { __bss_start = .; *(.bss*) *(COMMON) . = ALIGN(16); __bss_end = .; }
  . = ALIGN(16);
  . = . + 0x20000;
  __stack_top = .;
}
