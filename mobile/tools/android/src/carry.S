// A ZIP inside a library: Android unpacks only lib*.so, and the build tools want those to be real
// ELF files (stripping, 16 KB pages). Python finds a ZIP by its end, so it reads this one as it is.
  .section .note.GNU-stack,"",%progbits
  .section .rodata,"a",%progbits
  .globl prism_data
  .type prism_data, %object
  .balign 16
prism_data:
  .incbin PRISM_FILE
  .size prism_data, . - prism_data
