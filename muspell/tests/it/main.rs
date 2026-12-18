//! Unico binario dei test d'integrazione di `muspell`: ogni file è un
//! modulo. I test usano il binario vero (`CARGO_BIN_EXE_muspell`) e
//! falliscono, non si saltano, su un kernel senza Landlock o seccomp.

mod escape;
mod js;
