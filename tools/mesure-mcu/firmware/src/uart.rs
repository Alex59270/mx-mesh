use core::fmt;
use core::ptr;

const UARTE0_BASE: usize = 0x4000_2000;
const TASKS_STARTTX: usize = UARTE0_BASE + 0x008;
const TASKS_STOPTX: usize = UARTE0_BASE + 0x00C;
const EVENTS_ENDTX: usize = UARTE0_BASE + 0x120;
const EVENTS_TXSTOPPED: usize = UARTE0_BASE + 0x158;
const ENABLE: usize = UARTE0_BASE + 0x500;
const TXD_PTR: usize = UARTE0_BASE + 0x544;
const TXD_MAXCNT: usize = UARTE0_BASE + 0x548;

const UARTE_ENABLE_VAL: u32 = 8;

/// Pilote minimal sans allocation de l'UARTE0 nRF52840 (`0x4000_2000`, mode EasyDMA).
#[derive(Debug)]
pub(crate) struct Uart0;

impl Uart0 {
    pub(crate) fn init() -> Self {
        write_reg(ENABLE, UARTE_ENABLE_VAL);
        Self
    }

    pub(crate) fn write_bytes(&mut self, bytes: &[u8]) {
        // EasyDMA exige un tampon source en RAM (pas en Flash) : copie par tranches sur la pile.
        let mut ram_buf = [0u8; 64];
        for chunk in bytes.chunks(ram_buf.len()) {
            ram_buf[..chunk.len()].copy_from_slice(chunk);
            write_reg(EVENTS_ENDTX, 0);
            write_reg(EVENTS_TXSTOPPED, 0);
            write_reg(TXD_PTR, ram_buf.as_ptr() as u32);
            write_reg(TXD_MAXCNT, chunk.len() as u32);
            write_reg(TASKS_STARTTX, 1);
            while read_reg(EVENTS_ENDTX) == 0 {
                cortex_m::asm::nop();
            }
            write_reg(TASKS_STOPTX, 1);
        }
    }
}

impl fmt::Write for Uart0 {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.write_bytes(s.as_bytes());
        Ok(())
    }
}

fn write_reg(addr: usize, value: u32) {
    #[expect(
        unsafe_code,
        reason = "écriture MMIO dans les registres UARTE0 nRF52840"
    )]
    // SAFETY: `addr` est un registre MMIO documenté d'UARTE0 sur nRF52840.
    unsafe {
        ptr::write_volatile(addr as *mut u32, value);
    }
}

fn read_reg(addr: usize) -> u32 {
    #[expect(
        unsafe_code,
        reason = "lecture MMIO dans les registres UARTE0 nRF52840"
    )]
    // SAFETY: `addr` est un registre MMIO documenté d'UARTE0 sur nRF52840.
    unsafe {
        ptr::read_volatile(addr as *const u32)
    }
}
