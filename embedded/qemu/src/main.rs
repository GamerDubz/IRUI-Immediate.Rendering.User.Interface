//! Runs the IRUI embedded demo script on an emulated STM32F405 (Cortex-M4F)
//! and prints, over semihosting, what each step sent to the display.
//!
//! ```text
//! cargo run --release      # needs qemu-system-arm
//! ```
//!
//! The report lines match the desktop simulator's byte for byte, which shows
//! the same pixels come out of the microcontroller build. The run fails (exit
//! code 1) if an idle frame sends any pixel or the heap peak passes its budget.

#![no_std]
#![no_main]

extern crate alloc;

use core::fmt::Write as _;
use core::mem::MaybeUninit;
use cortex_m_rt::entry;
use cortex_m_semihosting::{debug, hprint, hprintln};
use embedded_alloc::LlffHeap;
use irui_embedded_demo::{run_script, write_report, NullSink, PeakAlloc, SCRATCH_PIXELS};

/// Heap for the UI tree, layout cache and scene.
const HEAP_BYTES: usize = 48 * 1024;
/// Fail the run if the UI ever needs more heap than this.
const HEAP_BUDGET: usize = 40 * 1024;

#[global_allocator]
static HEAP: PeakAlloc<LlffHeap> = PeakAlloc::new(LlffHeap::empty());

struct Semihosting;
impl core::fmt::Write for Semihosting {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        hprint!("{}", s);
        Ok(())
    }
}

#[entry]
fn main() -> ! {
    static mut HEAP_MEM: [MaybeUninit<u8>; HEAP_BYTES] = [MaybeUninit::uninit(); HEAP_BYTES];
    static mut SCRATCH: [u32; SCRATCH_PIXELS] = [0; SCRATCH_PIXELS];
    // SAFETY: called once, before any allocation, with a region that
    // cortex-m-rt's `#[entry]` hands us as an exclusive `&'static mut`.
    unsafe {
        HEAP.inner()
            .init(HEAP_MEM.as_mut_ptr() as usize, HEAP_BYTES)
    };
    let scratch: &'static mut [u32; SCRATCH_PIXELS] = SCRATCH;

    hprintln!("IRUI embedded demo on Cortex-M4 (QEMU netduinoplus2)");
    let mut ok = true;
    let result = run_script(NullSink, scratch, |r, _| {
        let _ = write_report(&mut Semihosting, r);
        if r.name.starts_with("idle") && r.pixels != 0 {
            ok = false;
        }
    });
    if result.is_err() {
        ok = false;
    }
    let _ = writeln!(
        Semihosting,
        "ram: heap peak {} B (budget {} B), scratch strip {} B",
        HEAP.peak(),
        HEAP_BUDGET,
        SCRATCH_PIXELS * 4
    );
    ok &= HEAP.peak() <= HEAP_BUDGET;
    hprintln!("{}", if ok { "PASS" } else { "FAIL" });
    debug::exit(if ok {
        debug::EXIT_SUCCESS
    } else {
        debug::EXIT_FAILURE
    });
    loop {
        cortex_m::asm::wfi();
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    hprintln!("panic: {}", info);
    debug::exit(debug::EXIT_FAILURE);
    loop {
        cortex_m::asm::wfi();
    }
}
