//! Plain-language mission objectives: what the player is trying to make happen, and why,
//! in words a non-engineer understands. Shown in the top bar and at the top of the concept card;
//! the technical goal (`MissionBrief::goal`) stays available as the precise spec.

use bitlevel_core::LevelId;

/// One plain sentence (≤ 28 words): "Make … so that …". `None` falls back to the technical goal.
pub fn objective(id: &LevelId) -> Option<&'static str> {
    Some(match id.0.as_str() {
        "1.01" => "Wire the launch interlock so the silo opens only when both officers turn their keys; with one key or none, the safe lamp stays lit.",
        "1.02" => "Make a warning light (AJAR) that turns on whenever the cargo hatch is open, so nobody launches with it open.",
        "1.02a" => "Run the airlock pump whenever the suit is sealed or the cycle button is pressed, so the chamber starts filling as soon as anyone begins.",
        "1.03" => "Open the airlock's outer door only for a sealed suit with the cycle button pressed, so nobody steps out unprotected; run the pump if either is on.",
        "1.04" => "Light the docking collar's lamps to show whether both latches are open, only one is shut, or both match, so nobody undocks with a half-shut collar.",
        "1.05" => "Sound the reactor alarm when the core runs hot on low coolant, or radiation shows with the shield down, using as few gates as the small panel holds.",
        "1.05a" => "Let one switch choose which of two hull cameras reaches the bridge monitor, so the crew can flip between them without rewiring anything.",
        "1.06" => "Build the camera switch so the bridge crew can pick any of the four hull cameras with the channel selector and see it on their one monitor.",
        "1.07" => "Turn on only the deck light whose number is dialed in, and only with the master breaker on, so the bridge lights one compartment at a time.",
        "1.08" => "Make one abacus column add two beads plus a carry from the column before, lighting the sum lamp and passing any carry to the next column.",
        "1.09" => "Make the lounge scoreboard add two scores from 0 to 255 plus a bonus point, and light the overflow lamp when the total is too big to show.",
        "1.10" => "Make the depth gauge add or subtract an offset, including negative depths, then light one lamp at exactly zero and another when the reading runs off the scale.",
        "1.11" => "Make the hangar marquee slide its light pattern left or right by up to seven places in one step, optionally copying the top light into the gap.",
        "1.12" => "Build the pocket calculator that runs any of eight operations on two numbers, chosen by a switch, and lights lamps when the answer is zero or overflows.",
        "1.S1" => "Build a faster adder that works out all four carries at once, so telemetry math never waits for a carry to crawl from column to column.",
        "1.S2" => "Make the thruster mixer multiply a burn time by a flow rate, each from 0 to 15, so it knows how much fuel each burn uses.",
        "1.S3" => "Drive a cockpit digit display so it shows any of the sixteen hex digits, 0 to 9 then A to F, for reading diagnostic codes.",
        "T1-SKIP" => "Skip Tier 1 by building a small calculator that adds, subtracts, keeps the bits two numbers share (AND), or marks where they differ (XOR).",
        "2.01" => "Make the cargo elevator's call lamp stay lit after a quick button press and go out only when the car arrives, so the crew knows it's coming.",
        "2.02" => "Build a photo-finish camera (a flip-flop) that records the track sensor only at the instant the shutter clicks, so a later flicker can't blur the result.",
        "2.03" => "Give the docking clamp its own memory for its code, so the pilot can spin the dials for the next approach without losing the current lock.",
        "2.04" => "Make the conveyor counter add one for every crate that passes, start from a preset number when asked, and flash the beacon when it reaches 255.",
        "2.05" => "Load a whole character at once, then feed it out one bit at a time down the single wire that runs to the ticker tape printer.",
        "2.06" => "Build eight numbered cargo lockers that each hold one number, filling one per tick and reading any two at once; locker 0 always reads zero.",
        "2.07" => "Add three thrust numbers in two clock ticks by saving the halfway total, so each tick has less work and the clock can run twice as fast.",
        "2.08" => "Teach the vault door to watch a stream of key bits arriving one per tick and pull back its bolts whenever the last four read 1011.",
        "2.09" => "Pass a hull switch that ignores the ship's clock through two one-bit memories so it can't confuse the logic, then fire one pulse each time it turns on.",
        "2.10" => "Build a waiting line for up to eight bytes that hands them out in arrival order, so a bursty radio loses nothing while a slower reader catches up.",
        "2.S1" => "Make a cheap random-number generator that shifts a byte and mixes a few bits back in, giving bench tests a repeatable stream that visits all 255 nonzero values.",
        "2.S2" => "Control how hard a cabin fan or thruster valve runs by switching its pin on for part of every 16-tick cycle, with the duty level setting how long.",
        "2.S3" => "Share the ground radio among four subsystems, granting it to one at a time and rotating who goes first, so no channel waits forever.",
        "T2-SKIP" => "Skip Tier 2 by counting presses of an outside button that ignores the clock, cleaning it with two one-bit memories so a held button counts only once.",
        "3.01" => "Rebuild the abacus column by writing it in Verilog, a text language for circuits, and watch the board build itself from your code.",
        "3.02" => "Write the bus switchboard in a few lines of code so it can add two bytes, swap a byte's halves, mark differing bits, or pick the larger one.",
        "3.03" => "Fix the channel decoder's code so it lights one of four lines when enabled and goes fully dark when disabled, with no output left holding an old value.",
        "3.04" => "Rewrite your ticker-tape shifter from Tier 2 as a dozen lines of Verilog, loading a whole frame or shifting one bit out per tick for the downlink.",
        "3.05" => "Write a reusable counter that counts to a limit you choose and pulses when it wraps, so one master clock can drive radios at different speeds.",
        "3.06" => "Code the thruster's ignition sequence so the firing lamp stays on from ignite to burn end, a done lamp blinks once, and any fault returns it to idle.",
        "3.07" => "Build a one-slot buffer between a sensor and a radio that sometimes stalls, so each byte gets through exactly once, with none lost or sent twice.",
        "3.08" => "Write a comparator that gives the difference of two numbers and says whether they match or the first is smaller, tested well enough to catch five planted bugs.",
        "3.09" => "Rewrite the trim sum to choose between trim B and trim C first and add once, so the chip needs one adder instead of two.",
        "3.10" => "Write the data path for your flight computer: eight registers (small number slots) feeding a 16-bit calculator that stores its answer back on each clock tick.",
        "3.S1" => "Convert counter values to Gray code, where each step flips only one bit, and back again, so they can pass safely between circuits on different clocks.",
        "3.S2" => "Build a checker that feeds each incoming bit into a running fingerprint (CRC-8) of the message, so telemetry bits flipped by radiation get caught on arrival.",
        "T3-SKIP" => "Skip Tier 3 by writing Verilog for a memory that saves a byte, clears on reset, and lights a lamp when it holds an odd number of 1s.",
        "4.01" => "Build the part of your flight computer that tracks its place in the program, stepping forward each tick, pausing when told to stall, and jumping on a branch.",
        "4.02" => "Teach your CPU to read each 16-bit instruction and switch on the right control lines: write a register, read or write memory, branch, or halt.",
        "4.03" => "Connect the instruction decoder to the registers and calculator so your CPU runs its first real arithmetic instructions and stops when it reads halt.",
        "4.04" => "Give your CPU memory and a window to the hull panels: address 0xFF00 reaches the panel switches and lights, and every lower address goes to memory.",
        "4.05" => "Teach your CPU to decide when to jump by reading the calculator's flags for equal, not equal, less than, or at least, so loops and error checks work.",
        "4.06" => "Plug every part you built into one flight computer and boot it: its test program should add 1 through 10 and halt with 55.",
        "4.07" => "Add a new instruction (POPCNT) that counts the 1 bits in a word in one tick, replacing a software loop that takes forty cycles per telemetry word.",
        "4.08" => "When an instruction needs a value the one before it has not finished saving, pass it straight across so your assembly-line CPU doesn't stall.",
        "4.09" => "After a taken branch, throw out the instructions your assembly-line CPU started by mistake, and pause it when loaded data isn't ready yet, with branches taking priority.",
        "4.10" => "Build the cache checker that splits each address and says whether its data already sits in the small fast memory, sparing the CPU a slow trip outside.",
        "4.S1" => "Teach your CPU to answer alarms right away: when an enabled alarm line fires, save where the program was so it can resume afterward.",
        "4.S2" => "Check two cache slots side by side and report which one holds the requested data, so two buffers sharing a spot stop knocking each other out.",
        "T4-SKIP" => "Skip Tier 4 by building the shortcut that hands a fresh result straight to the next instruction, with register 0 always reading zero.",
        "5.01" => "Write your first assembly program (step-by-step CPU instructions) that totals four sensor readings in memory and stops with 100.",
        "5.02" => "Write assembly that flips a byte end to end, so radio bytes that arrive backward match the order the instruments expect.",
        "5.03" => "Write nested subroutines that save their return address on the stack, a pile of saved values, so calling a helper never loses the way back.",
        "5.04" => "Compute Fibonacci numbers with a routine that calls itself, keeping each call's notes on the stack so fib(7) and fib(9) both come out right.",
        "5.05" => "Sort six scrambled priority codes from smallest to largest right where they sit in memory, within the cycle budget.",
        "5.06" => "Read incoming characters through a small circular buffer and turn lowercase letters into capitals, because the ground terminal expects callsigns in uppercase.",
        "5.07" => "Write a Tiny-C program that finds the largest number dividing both 48 and 18, then watch the compiler turn your C into assembly step by step.",
        "5.08" => "Use Tiny-C pointers (memory addresses) to walk the four words of a downlink packet and build its checksum, a quick number that reveals whether the packet got damaged.",
        "5.09" => "Speed up the compiler's weighted sensor sum by rewriting the assembly by hand until it finishes in under 40 cycles.",
        "5.10" => "Write a tiny operating system that lets two tasks, a counter and a command handler, take turns on one processor for four rounds.",
        "5.S1" => "Write a memory allocator that hands out blocks from a fixed pool and reuses freed ones, so long missions don't run out of scratch space.",
        "5.S2" => "Act as the linker: fill in a blank jump instruction with the distance to its target, the step that joins separately built flight modules into one program.",
        "5.S3" => "Smooth jittery gyro readings by adding four samples and dividing by 4 with a cheap bit shift, since the CPU has no decimal-math hardware.",
        "T5-SKIP" => "Skip Tier 5 by writing assembly or Tiny-C that folds four packet words into one parity checksum with XOR and halts with the answer.",
        "6.01" => "Build the pin drivers for your custom chip, keeping outputs disconnected at reset so nothing shorts, and cleaning incoming signals through two one-bit memories.",
        "6.02" => "Build the chip's output shifter that sends a byte out one bit at a time, lowest or highest bit first, and says exactly when it runs empty.",
        "6.03" => "Split each 16-bit instruction for the chip's tiny protocol processor (BitPIO) into its four fields with plain wires, so decoding costs no extra parts.",
        "6.04" => "Make the protocol processor pause a set number of ticks per instruction and loop back without losing a tick, so fast serial signals keep exact timing.",
        "6.05" => "Give the chip four shared flags that its sending and receiving processors can set and clear each tick, so they hand off work in step.",
        "6.06" => "Program your chip to drive a cabin color light strip, timing each pulse to the exact tick, since the strip tells 0 from 1 by pulse length.",
        "6.07" => "Program your chip to send and receive text over the flight console's serial line (UART), which has no shared clock, staying accurate even with 2% timing drift.",
        "6.08" => "Program the same chip to talk to the cockpit display over its clocked serial link (SPI), swapping four bytes without changing any hardware.",
        "6.09" => "Program the chip to read hull pressure sensors over a shared two-wire bus (I2C), only ever pulling wires low and waiting whenever a slow sensor asks for time.",
        "6.10" => "Get your chip signed off for manufacturing by passing four serial protocols, one a surprise, on the same hardware, changing only the firmware between runs.",
        "6.S1" => "Program the chip to read an old ground-station keyboard (PS/2), catching each key code bit by bit on the keyboard's own clock and checking its error-check bit.",
        "6.S2" => "Turn your chip into a debug probe that questions a dead board through its test port (JTAG) and reads back its 32-bit ID number.",
        "6.S3" => "Program the chip to send a message on a shared vehicle bus (CAN), backing off when another sender wins and adding a filler bit after five identical ones.",
        "6.S4" => "Program the chip to send a slow-speed USB packet, holding each bit for exactly 32 clock ticks and closing with the end-of-packet signal.",
        "6.S5" => "Program the chip to send a wired network frame (10BASE-T Ethernet) at 10 million bits a second, with just two or three clock ticks per half-bit.",
        "T6-SKIP" => "Skip Tier 6 by programming the reference chip to send a short word over a serial line (UART) with every bit landing on the exact tick.",
        "7.01" => "Build a 32-bit calculator (ALU) that adds, subtracts, shifts, compares signed and unsigned numbers, and handles logic ops.",
        "7.02" => "Build thirty-two 32-bit registers that read two slots at once while keeping register zero (x0) permanently locked to zero.",
        "7.03" => "Slice each 32-bit instruction into its fields and rebuild all five sign-extended immediate numbers from its scattered bits.",
        "7.04" => "Connect your fetch loop, decoder, and registers to the memory bus so your core runs adds, constants, and stores in lockstep.",
        "7.05" => "Teach your 32-bit core to jump and branch on all six comparisons, clearing the lowest bit of return targets.",
        "7.06" => "Add byte and halfword memory lanes so your core reads signed or unsigned sub-words and masks single-byte writes.",
        "7.07" => "Build the multiply and divide unit (RV32M) including full 64-bit products and exact divide-by-zero and overflow edge rules.",
        "7.08" => "Wire multiply and divide into your 32-bit core and pass all ten instruction compliance tests without a single mismatch.",
        "7.09" => "Run a real compiled C program with stack frames and byte-by-byte console writes until it prints its greeting and halts.",
        "7.10" => "Boot 1993 Doom on the 32-bit processor you built yourself, running real compiled game code on the machine board.",
        "T7-SKIP" => "Skip Tier 7 by submitting a complete 32-bit processor (RV32IM) that passes all ten instruction compliance programs in lockstep.",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::objective;
    use crate::catalog::default_campaign_levels;

    /// Text with every parenthesized span removed.
    fn outside_parens(s: &str) -> String {
        let mut depth = 0u32;
        s.chars()
            .filter(|&c| match c {
                '(' => {
                    depth += 1;
                    false
                }
                ')' => {
                    depth = depth.saturating_sub(1);
                    false
                }
                _ => depth == 0,
            })
            .collect()
    }

    #[test]
    fn every_campaign_level_has_a_plain_objective() {
        let levels = default_campaign_levels();
        assert_eq!(levels.len(), 99);
        for level in levels {
            let id = &level.id.0;
            let text = objective(&level.id).unwrap_or_else(|| panic!("{id}: no objective"));
            let words = text.split_whitespace().count();
            assert!(words <= 28, "{id}: {words} words");
            assert!(text.ends_with('.'), "{id}: must end with a period");
            assert!(!text.contains('!'), "{id}: no exclamation marks");
            for word in outside_parens(text).split_whitespace() {
                let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
                assert!(
                    letters.len() <= 3 || !letters.iter().all(|c| c.is_uppercase()),
                    "{id}: shouty word {word:?} outside parentheses"
                );
            }
        }
    }
}
