use core::ptr;

use mcu_core::{scan_stack_watermark, StackWatermark, STACK_SENTINEL};

const RAM_END: usize = 0x2004_0000;
/// Marge conservée sous le pointeur de pile courant lors du remplissage sentinelle
/// afin de ne pas écraser la trame d'appel en cours.
const PAINT_GUARD_BYTES: usize = 256;

/// Remplit la pile libre entre `_sheap` (juste après `.data`/`.bss`/`.uninit`) et `MSP - marge`
/// avec [`STACK_SENTINEL`]. À appeler une fois au démarrage avant la mesure.
#[inline(never)]
pub(crate) fn paint_unused() {
    let low = (cortex_m_rt::heap_start() as usize + 3) & !3;
    let sp = cortex_m::register::msp::read() as usize;
    let high = sp.saturating_sub(PAINT_GUARD_BYTES) & !3;
    if high <= low {
        return;
    }
    let mut addr = low;
    while addr < high {
        #[expect(
            unsafe_code,
            reason = "écriture du motif sentinelle dans la zone de pile non utilisée"
        )]
        // SAFETY: `addr` est aligné sur 4 octets, compris entre `_sheap` et `MSP - 256`,
        // dans la région RAM libre réservée à la pile.
        unsafe {
            ptr::write_volatile(addr as *mut u32, STACK_SENTINEL);
        }
        addr += 4;
    }
}

/// Mesure la profondeur maximale de pile atteinte depuis [`paint_unused`].
#[inline(never)]
pub(crate) fn measure_watermark() -> StackWatermark {
    let low = (cortex_m_rt::heap_start() as usize + 3) & !3;
    if low >= RAM_END {
        return StackWatermark {
            reserved_bytes: 0,
            used_bytes: 0,
            unused_bytes: 0,
            overflowed: true,
        };
    }
    let word_count = (RAM_END - low) / 4;
    #[expect(
        unsafe_code,
        reason = "lecture seule de la région de pile réservée pour calculer le watermark"
    )]
    // SAFETY: `[low, RAM_END)` est aligné sur 4 octets et entièrement situé en RAM nRF52840.
    let slice = unsafe { core::slice::from_raw_parts(low as *const u32, word_count) };
    scan_stack_watermark(slice, STACK_SENTINEL)
}
