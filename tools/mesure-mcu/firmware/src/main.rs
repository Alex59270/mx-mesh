#![no_std]
#![no_main]

mod alloc;
mod stack;
mod uart;

use core::fmt::Write;
use core::hint::black_box;
use core::panic::PanicInfo;
use core::ptr;
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use cortex_m_rt::entry;
#[cfg(not(any(feature = "garde", feature = "cle", feature = "profondeur")))]
use mcu_core::run_class_0;
use mcu_core::{CorpusReader, Phase, Probe};

use crate::uart::Uart0;

static CORPUS_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/corpus.bin"));

static LAST_PHASE: AtomicUsize = AtomicUsize::new(0);
static LAST_ADMITTED: AtomicUsize = AtomicUsize::new(0);
static LAST_TOTAL: AtomicUsize = AtomicUsize::new(0);

/// Point d'accroche symbolique pour Renode (`sysbus.cpu AddSymbolHook`).
/// Sous Renode, le script `.resc` lit `r0` (pointeur `out`) et y écrit `cpu.ExecutedInstructions`.
/// Sans hook (carte réelle), `*out` reste nul et `read_emulated_insns()` rend `None`.
#[expect(
    unsafe_code,
    reason = "exportation d'un symbole C stable pour le hook d'instructions émulées Renode"
)]
#[unsafe(no_mangle)]
#[inline(never)]
pub extern "C" fn mx_renode_snapshot_insns(out: *mut u64) {
    black_box(out);
}

fn read_emulated_insns() -> Option<u64> {
    let mut count: u64 = 0;
    mx_renode_snapshot_insns(&raw mut count);
    #[expect(
        unsafe_code,
        reason = "lecture volatile du compteur écrit par le hook Renode"
    )]
    // SAFETY: `count` est une variable locale valide et alignée sur la pile.
    let val = unsafe { ptr::read_volatile(&raw const count) };
    if val == 0 {
        None
    } else {
        Some(val)
    }
}

fn phase_name(code: usize) -> &'static str {
    match code {
        1 => "admit",
        2 => "revoke",
        3 => "journal_only",
        4 => "done",
        _ => "init",
    }
}

struct McuProbe;

impl Probe for McuProbe {
    fn live_bytes(&self) -> usize {
        alloc::live_bytes()
    }

    fn peak_bytes(&self) -> usize {
        alloc::peak_bytes()
    }

    fn reset_peak(&mut self) {
        alloc::reset_peak();
    }

    fn on_admitted(&mut self, count: usize, total: usize) {
        LAST_ADMITTED.store(count, Relaxed);
        LAST_TOTAL.store(total, Relaxed);
    }

    fn on_phase(&mut self, phase: Phase) {
        let code = match phase {
            Phase::Init => 0,
            Phase::Admit => 1,
            Phase::Revoke => 2,
            Phase::JournalOnly => 3,
            Phase::Done => 4,
        };
        LAST_PHASE.store(code, Relaxed);
    }

    fn read_instructions(&mut self) -> Option<u64> {
        read_emulated_insns()
    }

    #[cfg(feature = "detail")]
    fn on_recalc_event(&mut self, index: usize, rebuilds: usize, actions: usize, insns: u64) {
        let _ = writeln!(
            Uart0::init(),
            "EVENT index={index} rebuilds={rebuilds} actions={actions} insns={insns}"
        );
    }
}

fn halt_forever() -> ! {
    loop {
        cortex_m::asm::wfi();
    }
}

#[entry]
fn main() -> ! {
    stack::paint_unused();
    alloc::init_heap();
    let mut uart = Uart0::init();

    let _ = writeln!(
        uart,
        "START_BENCH target=nrf52840 corpus_flash_bytes={} heap_capacity={}",
        CORPUS_BYTES.len(),
        alloc::heap_capacity()
    );

    let reader = match CorpusReader::parse(CORPUS_BYTES) {
        Ok(reader) => reader,
        Err(err) => {
            let _ = writeln!(uart, "RESULT status=corpus_error detail=\"{err}\"");
            let _ = writeln!(uart, "END_BENCH");
            halt_forever();
        }
    };

    let mut probe = McuProbe;
    #[cfg(feature = "garde")]
    run_garde(&reader, &mut probe, &mut uart);
    #[cfg(feature = "cle")]
    run_cle(&mut probe, &mut uart);
    #[cfg(feature = "profondeur")]
    run_depth(&mut uart);
    #[cfg(not(any(feature = "garde", feature = "cle", feature = "profondeur")))]
    match run_class_0(&reader, &mut probe) {
        Ok(report) => {
            let wm = stack::measure_watermark();
            let _ = writeln!(
                uart,
                "RESULT status=ok entities={} ops={} seed={} admitted={} published={} recalc_ticks={} sign_calls={} m_pic={} m_stable={} m_journal={} m_moteur={} m_transitoire={} m_recalc={} heap_cap={} stack_used={} stack_reserved={} stack_overflow={} emu_admit_insns={} emu_revoke_frame_insns={} emu_revoke_tick_worst_insns={} emu_revoke_worst_insns={} emu_revoke_total_insns={}",
                report.entities,
                report.ops_per_entity,
                report.seed,
                report.admitted_ops,
                report.published_on_revoke,
                report.recalc_ticks,
                report.sign_calls,
                report.heap.m_pic,
                report.heap.m_stable,
                report.heap.m_journal,
                report.heap.m_moteur,
                report.heap.m_transitoire,
                report.heap.m_recalc,
                alloc::heap_capacity(),
                wm.used_bytes,
                wm.reserved_bytes,
                wm.overflowed,
                report.emulated_admit_insns.unwrap_or(0),
                report.emulated_revoke_frame_insns.unwrap_or(0),
                report.emulated_revoke_tick_worst_insns.unwrap_or(0),
                report.emulated_revoke_worst_insns.unwrap_or(0),
                report.emulated_revoke_total_insns.unwrap_or(0),
            );
        }
        Err(err) => {
            let wm = stack::measure_watermark();
            let _ = writeln!(
                uart,
                "RESULT status=run_error detail=\"{err}\" stack_used={} stack_reserved={} stack_overflow={}",
                wm.used_bytes, wm.reserved_bytes, wm.overflowed
            );
        }
    }
    let _ = writeln!(uart, "END_BENCH");
    halt_forever();
}

/// Scénario de garde active aux dimensions du corpus ; ses trames ne servent pas.
#[cfg(feature = "garde")]
fn run_garde(reader: &CorpusReader<'_>, probe: &mut McuProbe, uart: &mut Uart0) {
    let header = reader.header();
    let entities = usize::try_from(header.entities).unwrap_or(usize::MAX);
    let writes = usize::try_from(header.op_count).unwrap_or(usize::MAX);
    let outcome = mcu_core::garde::run_custody(entities, writes, probe);
    let wm = stack::measure_watermark();
    let _ = writeln!(
        uart,
        "RESULT status={} stack_used={} stack_overflow={} {outcome:?}",
        if outcome.is_ok() { "ok" } else { "run_error" },
        wm.used_bytes,
        wm.overflowed
    );
}

/// Banc du contrôle de clé ; le corpus ne sert pas.
#[cfg(feature = "cle")]
fn run_cle(probe: &mut McuProbe, uart: &mut Uart0) {
    let _ = match mcu_core::cle::run_key_check(probe) {
        Some(report) => writeln!(
            uart,
            "RESULT status=ok keys={} succeeded={} emu_check_insns={} emu_open_insns={}",
            mcu_core::cle::KEYS,
            report.succeeded,
            report.check_insns.unwrap_or(0),
            report.open_insns.unwrap_or(0),
        ),
        None => writeln!(uart, "RESULT status=run_error"),
    };
}

/// Pile repeinte avant chaque trame : le pic lu est celui de cette trame, pile de l'appelant
/// comprise ; le corpus ne sert pas.
#[cfg(feature = "profondeur")]
fn run_depth(uart: &mut Uart0) {
    let outcome = mcu_core::profondeur::run_depth(|case, depth, len, deliver| {
        stack::paint_unused();
        let handled = deliver();
        let wm = stack::measure_watermark();
        let _ = writeln!(
            uart,
            "RESULT status=ok case={case} depth={depth} frame_bytes={len} handled={handled} stack_used={} stack_overflow={}",
            wm.used_bytes, wm.overflowed
        );
    });
    if outcome.is_err() {
        let _ = writeln!(uart, "RESULT status=run_error");
    }
}

#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    let mut uart = Uart0::init();
    let wm = stack::measure_watermark();
    let phase = phase_name(LAST_PHASE.load(Relaxed));
    let admitted = LAST_ADMITTED.load(Relaxed);
    let total = LAST_TOTAL.load(Relaxed);
    if let Some(req) = alloc::oom_info() {
        let _ = writeln!(
            uart,
            "RESULT status=oom phase={phase} admitted={admitted} total={total} live={} peak={} heap_cap={} heap_free={} oom_req={req} stack_used={} stack_reserved={} stack_overflow={}",
            alloc::live_bytes(),
            alloc::peak_bytes(),
            alloc::heap_capacity(),
            alloc::free_bytes(),
            wm.used_bytes,
            wm.reserved_bytes,
            wm.overflowed,
        );
    } else {
        let _ = writeln!(
            uart,
            "RESULT status=panic phase={phase} admitted={admitted} total={total} stack_used={} stack_reserved={} stack_overflow={} msg=\"{info}\"",
            wm.used_bytes, wm.reserved_bytes, wm.overflowed
        );
    }
    let _ = writeln!(uart, "END_BENCH");
    halt_forever();
}
