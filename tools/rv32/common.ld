/* Flat image loaded at 0; stack top is set by crt0 to 0x0100_0000 (end of 16 MB RAM). */
ENTRY(_start)
SECTIONS {
  . = 0;
  .text   : { KEEP(*(.text.init)) *(.text .text.*) }
  .rodata : { *(.rodata .rodata.* .srodata .srodata.*) }
  .data   : { . = ALIGN(4); *(.data .data.* .sdata .sdata.*) }
  .bss    : { . = ALIGN(4); __bss_start = .; *(.bss .bss.* .sbss .sbss.* COMMON) . = ALIGN(4); __bss_end = .; }
  /DISCARD/ : { *(.comment) *(.riscv.attributes) *(.note*) }
}
