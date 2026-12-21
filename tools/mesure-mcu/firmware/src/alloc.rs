use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use linked_list_allocator::Heap;

include!(concat!(env!("OUT_DIR"), "/build_config.rs"));

#[repr(align(8))]
struct HeapMemory(UnsafeCell<[MaybeUninit<u8>; HEAP_BYTES]>);

#[expect(
    unsafe_code,
    reason = "tampon de tas statique unique pour un Cortex-M mono-cœur, accès sérialisés par interrupt::free"
)]
// SAFETY: l'accès au tampon est exclusivement effectué par l'allocateur global sous section critique.
unsafe impl Sync for HeapMemory {}

static HEAP_MEM: HeapMemory = HeapMemory(UnsafeCell::new([MaybeUninit::uninit(); HEAP_BYTES]));

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static OOM_TRIGGERED: AtomicBool = AtomicBool::new(false);
static OOM_REQUEST_BYTES: AtomicUsize = AtomicUsize::new(0);

struct LockedCountingHeap {
    inner: UnsafeCell<Heap>,
}

#[expect(
    unsafe_code,
    reason = "allocateur global mono-cœur sérialisé par désactivation des interruptions Cortex-M"
)]
// SAFETY: chaque accès à `inner` passe par `cortex_m::interrupt::free` sur cible mono-cœur.
unsafe impl Sync for LockedCountingHeap {}

#[global_allocator]
static ALLOCATOR: LockedCountingHeap = LockedCountingHeap {
    inner: UnsafeCell::new(Heap::empty()),
};

/// Initialise l'allocateur global sur le tampon statique `.uninit`.
/// Doit être appelé une seule fois au démarrage avant toute allocation `alloc`.
pub(crate) fn init_heap() {
    cortex_m::interrupt::free(|_| {
        #[expect(
            unsafe_code,
            reason = "initialisation unique du tas bare-metal avant toute allocation"
        )]
        // SAFETY: appelé une seule fois au tout début de `main` sous section critique.
        unsafe {
            let start = (*HEAP_MEM.0.get()).as_mut_ptr().cast::<u8>();
            (*ALLOCATOR.inner.get()).init(start, HEAP_BYTES);
        }
    });
}

pub(crate) const fn heap_capacity() -> usize {
    HEAP_BYTES
}

pub(crate) fn live_bytes() -> usize {
    LIVE.load(Relaxed)
}

pub(crate) fn peak_bytes() -> usize {
    PEAK.load(Relaxed)
}

pub(crate) fn reset_peak() {
    PEAK.store(LIVE.load(Relaxed), Relaxed);
}

pub(crate) fn free_bytes() -> usize {
    cortex_m::interrupt::free(|_| {
        #[expect(
            unsafe_code,
            reason = "lecture de l'espace libre du tas sous section critique"
        )]
        // SAFETY: accès exclusif garanti par `cortex_m::interrupt::free`.
        unsafe {
            (*ALLOCATOR.inner.get()).free()
        }
    })
}

pub(crate) fn oom_info() -> Option<usize> {
    if OOM_TRIGGERED.load(Relaxed) {
        Some(OOM_REQUEST_BYTES.load(Relaxed))
    } else {
        None
    }
}

fn grow(by: usize) {
    let live = LIVE.fetch_add(by, Relaxed).saturating_add(by);
    PEAK.fetch_max(live, Relaxed);
}

#[expect(
    unsafe_code,
    reason = "GlobalAlloc est un trait unsafe requis pour fournir alloc sur Cortex-M bare-metal"
)]
// SAFETY: délègue l'allocation à `linked_list_allocator::Heap` protégé par section critique
// Cortex-M mono-cœur, et maintient les compteurs atomiques d'octets vivants et de pic.
unsafe impl GlobalAlloc for LockedCountingHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = cortex_m::interrupt::free(|_| {
            // SAFETY: accès exclusif garanti par `interrupt::free` sur cible mono-cœur.
            unsafe { (*self.inner.get()).allocate_first_fit(layout) }
                .ok()
                .map_or(null_mut(), |nn| nn.as_ptr())
        });
        if ptr.is_null() {
            OOM_REQUEST_BYTES.store(layout.size(), Relaxed);
            OOM_TRIGGERED.store(true, Relaxed);
        } else {
            grow(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if let Some(nn) = core::ptr::NonNull::new(ptr) {
            cortex_m::interrupt::free(|_| {
                // SAFETY: `ptr` et `layout` proviennent de `alloc` de cet allocateur.
                unsafe { (*self.inner.get()).deallocate(nn, layout) };
            });
            LIVE.fetch_sub(layout.size(), Relaxed);
        }
    }
}
