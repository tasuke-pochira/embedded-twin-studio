//! Instruction-level execution tests. Programs were assembled with GNU as
//! (arm-none-eabi, -mcpu=cortex-m4) and embedded as halfwords so the tests
//! need no cross toolchain. Source is shown above each program.

use super::testbus::*;
use super::*;

fn run_to_bkpt(cpu: &mut Cpu, bus: &mut TestBus) {
    for _ in 0..10_000 {
        match cpu.step(bus) {
            Event::Breakpoint(_) => return,
            Event::Lockup => panic!("lockup: {:?}", cpu.lockup_reason),
            _ => {}
        }
    }
    panic!("no breakpoint reached; pc=0x{:08x}", cpu.pc());
}

#[test]
fn flags_and_it_blocks() {
    // movs r0,#5; movs r1,#7; subs r2,r0,r1; it mi; movmi r3,#1; cmp r0,r1
    // ite ge; movge r4,#1; movlt r4,#2; adds r5,r0,#0; it eq; moveq r5,#99; bkpt
    const FLAGS: &[u16] = &[
        0x2005, 0x2107, 0x1a42, 0xbf48, 0x2301, 0x4288, 0xbfac, 0x2401, 0x2402, 0x1c05, 0xbf08, 0x2563, 0xbe00,
    ];
    let (mut cpu, mut bus) = setup(FLAGS);
    run_to_bkpt(&mut cpu, &mut bus);
    assert_eq!(cpu.r[2], (-2i32) as u32);
    assert_eq!(cpu.r[3], 1);
    assert_eq!(cpu.r[4], 2);
    assert_eq!(cpu.r[5], 5);
    assert!(!cpu.n && !cpu.z);
    assert_eq!(cpu.it, 0);
}

#[test]
fn sixteen_bit_ops_inside_it_do_not_set_flags() {
    // movs r0,#5; movs r1,#7; subs r2,r0,r1 (N=1); it mi; movmi r3,#1; bkpt
    let (mut cpu, mut bus) = setup(&[0x2005, 0x2107, 0x1a42, 0xbf48, 0x2301, 0xbe00]);
    run_to_bkpt(&mut cpu, &mut bus);
    assert_eq!(cpu.r[3], 1);
    assert!(cpu.n, "MOV inside IT must not clear N");
}

#[test]
fn call_loop_push_pop() {
    // movs r0,#10; bl sum; mov r6,r0; bkpt
    // sum: push {r4,lr}; movs r4,#0; 1: adds r4,r4,r0; subs r0,#1; bne 1b; mov r0,r4; pop {r4,pc}
    const CALL: &[u16] = &[0x200a, 0xf000, 0xf802, 0x4606, 0xbe00, 0xb510, 0x2400, 0x1824, 0x3801, 0xd1fc, 0x4620, 0xbd10];
    let (mut cpu, mut bus) = setup(CALL);
    run_to_bkpt(&mut cpu, &mut bus);
    assert_eq!(cpu.r[6], 55);
    assert_eq!(cpu.sp(), 0x2000_1000, "stack balanced");
    assert!(bus.cycles > cpu.instr_count, "branches and loads cost extra cycles");
}

#[test]
fn alu_multiply_divide_bitfield() {
    // movw/movt r0,#0x12345678; udiv r1,r0,r0; mov r2,#-100; movs r3,#7; sdiv r4,r2,r3
    // umull r5,r6,r0,r0; clz r7,r3; rev r8,r0; ubfx r9,r0,#8,#8; sbfx r10,r2,#0,#4
    // bfi r11,r3,#4,#3; rbit r12,r3; bkpt
    const ALU: &[u16] = &[
        0xf245, 0x6078, 0xf2c1, 0x2034, 0xfbb0, 0xf1f0, 0xf06f, 0x0263, 0x2307, 0xfb92, 0xf4f3, 0xfba0, 0x5600,
        0xfab3, 0xf783, 0xfa90, 0xf880, 0xf3c0, 0x2907, 0xf342, 0x0a03, 0xf363, 0x1b06, 0xfa93, 0xfca3, 0xbe00,
    ];
    let (mut cpu, mut bus) = setup(ALU);
    run_to_bkpt(&mut cpu, &mut bus);
    let r = cpu.r;
    assert_eq!(r[0], 0x1234_5678);
    assert_eq!(r[1], 1);
    assert_eq!(r[2], (-100i32) as u32);
    assert_eq!(r[4], (-14i32) as u32);
    assert_eq!((r[5], r[6]), (0x1df4_d840, 0x014b_66dc));
    assert_eq!(r[7], 29);
    assert_eq!(r[8], 0x7856_3412);
    assert_eq!(r[9], 0x56);
    assert_eq!(r[10], (-4i32) as u32);
    assert_eq!(r[11], 0x70);
    assert_eq!(r[12], 0xE000_0000);
}

#[test]
fn loads_stores_and_table_branch() {
    // ldr r0,=0x20000100; movs r1..r3,#1..3; stmia r0!,{r1-r3}; subs r0,#12
    // ldrd r4,r5,[r0,#4]; ldrb r6,[r0,#8]; strh r3,[r0,#2]!; ldr r7,[r0,#-2]
    // movs r1,#2; tbb [pc,r1]; .byte 2,3,4,5; movs r2,#0xAA..0xDD; bkpt
    const MEM: &[u16] = &[
        0x480b, 0x2101, 0x2202, 0x2303, 0xc00e, 0x380c, 0xe9d0, 0x4501, 0x7a06, 0xf820, 0x3f02, 0xf850, 0x7c02,
        0x2102, 0xe8df, 0xf001, 0x0302, 0x0504, 0x22aa, 0x22bb, 0x22cc, 0x22dd, 0xbe00, 0x0000, 0x0100, 0x2000,
    ];
    let (mut cpu, mut bus) = setup(MEM);
    run_to_bkpt(&mut cpu, &mut bus);
    assert_eq!(cpu.r[0], 0x2000_0102);
    assert_eq!((cpu.r[4], cpu.r[5], cpu.r[6]), (2, 3, 3));
    assert_eq!(cpu.r[7], 0x0003_0001);
    assert_eq!(cpu.r[2], 0xDD);
    // tbb must land on "movs r2,#0xCC": 12 instructions + 2.
    assert_eq!(cpu.instr_count, 14);
}

#[test]
fn svc_exception_roundtrip() {
    // movs r0,#3; svc #1; adds r0,r0,#1; bkpt
    // svc_handler: ldr r1,[sp]; adds r1,#10; str r1,[sp]; bx lr
    const SVC: &[u16] = &[0x2003, 0xdf01, 0x3001, 0xbe00, 0x9900, 0x310a, 0x9100, 0x4770];
    let (mut cpu, mut bus) = setup(SVC);
    bus.flash[0x2C..0x30].copy_from_slice(&0x0800_0109u32.to_le_bytes());
    run_to_bkpt(&mut cpu, &mut bus);
    assert_eq!(cpu.r[0], 14);
    assert!(!cpu.handler_mode);
    assert_eq!(cpu.msp, 0x2000_1000);
    assert_eq!(bus.scs.entry_count[11], 1);
    assert_eq!(bus.scs.active, 0);
}

#[test]
fn undefined_instruction_escalates_to_hardfault() {
    // udf #0 at reset; HardFault handler = bkpt
    let (mut cpu, mut bus) = setup(&[0xde00, 0xbe00]);
    bus.flash[0x0C..0x10].copy_from_slice(&0x0800_0103u32.to_le_bytes());
    run_to_bkpt(&mut cpu, &mut bus);
    assert_eq!(cpu.ipsr, 3);
    assert!(bus.scs.cfsr & crate::scs::CFSR_UNDEFINSTR != 0);
    assert!(bus.scs.hfsr & crate::scs::HFSR_FORCED != 0);
    // Stacked PC is the faulting instruction.
    let stacked_pc = bus.read(cpu.msp + 24, MemSize::Word).unwrap();
    assert_eq!(stacked_pc, 0x0800_0100);
}

#[test]
fn fault_inside_hardfault_locks_up() {
    // Both reset code and HardFault handler execute udf.
    let (mut cpu, mut bus) = setup(&[0xde00]);
    bus.flash[0x0C..0x10].copy_from_slice(&0x0800_0101u32.to_le_bytes());
    let mut last = Event::None;
    for _ in 0..10 {
        last = cpu.step(&mut bus);
        if last == Event::Lockup {
            break;
        }
    }
    assert_eq!(last, Event::Lockup);
    assert_eq!(cpu.state, CpuState::Lockup);
}

#[test]
fn systick_interrupt_preempts_and_tail_chains() {
    // Configure SysTick via the SCS, enable PendSV from the handler and check
    // both run before returning to thread mode.
    //   ldr r0,=0xE000E010; movs r1,#99; str r1,[r0,#4]; movs r1,#7; str r1,[r0]
    //   loop: wfi; b loop
    // systick: ldr r0,=0xE000ED04; mov r1,#0x10000000; str r1,[r0]; bx lr
    // pendsv: adds r7,#1; bx lr
    let code: &[u16] = &[
        0x4804, 0x2163, 0x6041, 0x2107, 0x6001, // 0x100..0x109
        0xbf30, 0xe7fd, // 0x10a wfi; b 0x10a
        0x4803, 0xf04f, 0x5180, 0x6001, 0x4770, // 0x10e systick handler
        0x3701, 0x4770, // 0x118 pendsv handler
    ];
    // The literal loads are re-pointed below at a pool placed at 0x0800_0120.
    let mut prog = vec![0u16; 0x40];
    prog[..code.len()].copy_from_slice(code);
    let (mut cpu, mut bus) = setup(&prog);
    // Patch literal loads to point at a pool at 0x0800_0120.
    let put16 = |bus: &mut TestBus, addr: usize, v: u16| bus.flash[addr..addr + 2].copy_from_slice(&v.to_le_bytes());
    let put32 = |bus: &mut TestBus, addr: usize, v: u32| bus.flash[addr..addr + 4].copy_from_slice(&v.to_le_bytes());
    // ldr r0,[pc,#imm]: at 0x100, Align(pc,4)=0x104, pool 0x120 → imm=0x1C → 0x4807
    put16(&mut bus, 0x100, 0x4807);
    // at 0x10e: Align(0x112,4)=0x110, pool 0x124 → imm 0x14 → 0x4805
    put16(&mut bus, 0x10e, 0x4805);
    put32(&mut bus, 0x120, 0xE000_E010);
    put32(&mut bus, 0x124, 0xE000_ED04);
    put32(&mut bus, 0x3C, 0x0800_010F); // SysTick vector
    put32(&mut bus, 0x38, 0x0800_0119); // PendSV vector
    // Give PendSV lower priority than SysTick so it tail-chains after it.
    bus.scs.prio[14] = 0xF0;
    cpu.reset(&mut bus, 0);
    let mut sleeps = 0;
    while cpu.r[7] < 3 {
        let ev = cpu.step(&mut bus);
        if ev == Event::Sleep || cpu.is_sleeping() {
            sleeps += 1;
            // Fast-forward to the next SysTick wrap.
            let t = bus.scs.next_event().unwrap();
            bus.cycles = bus.cycles.max(t);
            let now = bus.cycles;
            bus.scs.advance(now);
            assert!(cpu.should_wake(&bus.scs));
            cpu.wake();
        }
        assert!(sleeps < 10);
    }
    assert_eq!(bus.scs.entry_count[15], 3);
    assert_eq!(bus.scs.entry_count[14], 3);
    assert!(!cpu.handler_mode || cpu.ipsr == 14);
}
