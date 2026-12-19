//! Allocatore globale con tetto (§11.5, P3).
//!
//! Avvolge [`System`] e conta i byte vivi. Il tetto vale `usize::MAX` (nessun
//! limite) finché [`set_cap`] non lo abbassa: lo chiama una volta il modo
//! Python dopo `init`, con `heap_mb` MiB; JavaScript non lo chiama e resta
//! sotto il limite di heap di QuickJS. Oltre il tetto l'allocazione
//! restituisce nullo: i percorsi fallibili di RustPython ne fanno un
//! `MemoryError`, gli altri finiscono nel gestore predefinito di Rust (messaggio
//! «memory allocation of N bytes failed» e `abort`).
//!
//! Il percorso di rifiuto non alloca: solo operazioni atomiche e il nullo.
//! `realloc` conta solo la crescita e, se la rifiuta, lascia il blocco vecchio
//! intatto (come vuole il contratto di [`GlobalAlloc::realloc`]).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

/// [`System`] con il conto dei byte vivi e un tetto.
pub struct CappedAlloc {
    live: AtomicUsize,
    cap: AtomicUsize,
}

impl CappedAlloc {
    /// Senza tetto e senza byte vivi.
    pub const fn new() -> Self {
        CappedAlloc {
            live: AtomicUsize::new(0),
            cap: AtomicUsize::new(usize::MAX),
        }
    }

    /// Fissa il tetto in byte.
    pub fn set_cap(&self, bytes: usize) {
        self.cap.store(bytes, Ordering::Relaxed);
    }

    /// Tetto in byte (`usize::MAX`: nessun limite).
    #[cfg_attr(not(test), expect(dead_code, reason = "letto solo dai test"))]
    pub fn cap(&self) -> usize {
        self.cap.load(Ordering::Relaxed)
    }

    /// Byte vivi allocati attraverso questo allocatore.
    pub fn live(&self) -> usize {
        self.live.load(Ordering::Relaxed)
    }

    /// Prenota `size` byte nel conto; `false` (conto invariato) oltre il tetto.
    ///
    /// Aggiunge prima e controlla dopo: con più thread una prenotazione poi
    /// ritirata potrebbe far rifiutare per errore un'altra allocazione vicina
    /// al tetto (il conto finale resta giusto). In `muspell` non succede: il
    /// filtro seccomp vieta i thread e il tetto si fissa prima del codice.
    fn reserve(&self, size: usize) -> bool {
        let before = self.live.fetch_add(size, Ordering::Relaxed);
        if before.saturating_add(size) > self.cap.load(Ordering::Relaxed) {
            self.live.fetch_sub(size, Ordering::Relaxed);
            return false;
        }
        true
    }

    /// Restituisce `size` byte al conto.
    fn release(&self, size: usize) {
        self.live.fetch_sub(size, Ordering::Relaxed);
    }
}

impl Default for CappedAlloc {
    fn default() -> Self {
        Self::new()
    }
}

// SAFETY: ogni metodo delega a `System` con gli stessi argomenti; il conto non
// tocca i blocchi e un rifiuto restituisce il nullo, che il contratto ammette.
unsafe impl GlobalAlloc for CappedAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !self.reserve(layout.size()) {
            return std::ptr::null_mut();
        }
        // SAFETY: stesso contratto del chiamante.
        let ptr = unsafe { System.alloc(layout) };
        if ptr.is_null() {
            self.release(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if !self.reserve(layout.size()) {
            return std::ptr::null_mut();
        }
        // SAFETY: stesso contratto del chiamante.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if ptr.is_null() {
            self.release(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: stesso contratto del chiamante.
        unsafe { System.dealloc(ptr, layout) };
        self.release(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let old = layout.size();
        if new_size > old {
            let growth = new_size - old;
            if !self.reserve(growth) {
                return std::ptr::null_mut();
            }
            // SAFETY: stesso contratto del chiamante.
            let new = unsafe { System.realloc(ptr, layout, new_size) };
            if new.is_null() {
                self.release(growth);
            }
            new
        } else {
            // SAFETY: stesso contratto del chiamante.
            let new = unsafe { System.realloc(ptr, layout, new_size) };
            if !new.is_null() {
                self.release(old - new_size);
            }
            new
        }
    }
}

/// Fissa il tetto dell'allocatore globale in byte.
pub fn set_cap(bytes: usize) {
    crate::ALLOC.set_cap(bytes);
}

/// Byte vivi dell'allocatore globale.
pub fn live() -> usize {
    crate::ALLOC.live()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: usize = 1024 * 1024;

    fn layout(size: usize) -> Layout {
        Layout::from_size_align(size, 8).unwrap()
    }

    #[test]
    fn capped_alloc_refuses_over_cap() {
        let a = CappedAlloc::new();
        a.set_cap(MIB);
        let before = a.live();
        // SAFETY: dimensione non nulla; il nullo non va liberato.
        let p = unsafe { a.alloc(layout(2 * MIB)) };
        assert!(p.is_null());
        // SAFETY: come sopra.
        let z = unsafe { a.alloc_zeroed(layout(2 * MIB)) };
        assert!(z.is_null());
        assert_eq!(a.live(), before);
    }

    #[test]
    fn capped_alloc_realloc_accounting() {
        let a = CappedAlloc::new();
        a.set_cap(MIB);
        let small = layout(1024);
        // SAFETY: blocco allocato, scritto e liberato con i propri layout.
        unsafe {
            let p = a.alloc(small);
            assert!(!p.is_null());
            p.write_bytes(0xAB, 1024);
            assert_eq!(a.live(), 1024);

            // Crescita: conta solo la differenza.
            let p = a.realloc(p, small, 4096);
            assert!(!p.is_null());
            assert_eq!(a.live(), 4096);
            assert_eq!(*p.add(1023), 0xAB);

            // Rifiuto: il blocco vecchio resta intatto e leggibile.
            let grown = a.realloc(p, layout(4096), 2 * MIB);
            assert!(grown.is_null());
            assert_eq!(a.live(), 4096);
            assert_eq!(*p, 0xAB);
            assert_eq!(*p.add(1023), 0xAB);

            // Riduzione: sottrae la differenza.
            let p = a.realloc(p, layout(4096), 512);
            assert!(!p.is_null());
            assert_eq!(a.live(), 512);
            assert_eq!(*p.add(511), 0xAB);

            a.dealloc(p, layout(512));
        }
        assert_eq!(a.live(), 0);
    }

    #[test]
    fn capped_alloc_dealloc_returns_budget() {
        let a = CappedAlloc::new();
        a.set_cap(MIB);
        let big = layout(MIB - 1024);
        // SAFETY: blocchi allocati e liberati con i propri layout.
        unsafe {
            let p = a.alloc(big);
            assert!(!p.is_null());
            assert!(a.alloc(layout(4096)).is_null());
            a.dealloc(p, big);
            assert_eq!(a.live(), 0);
            let q = a.alloc(layout(4096));
            assert!(!q.is_null());
            a.dealloc(q, layout(4096));
        }
        assert_eq!(a.live(), 0);
    }

    #[test]
    fn uncapped_by_default() {
        let a = CappedAlloc::new();
        assert_eq!(a.cap(), usize::MAX);
        let l = layout(8 * MIB);
        // SAFETY: blocco allocato e liberato con lo stesso layout.
        unsafe {
            let p = a.alloc(l);
            assert!(!p.is_null());
            assert_eq!(a.live(), 8 * MIB);
            a.dealloc(p, l);
        }
        assert_eq!(a.live(), 0);
    }
}
