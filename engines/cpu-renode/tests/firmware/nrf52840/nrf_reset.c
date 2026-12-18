/* nrf-reset (ADR-003 Amendment 13, rule 3): a firmware reset and an input
 * change due at one lattice point, the order the held Renode drive changes.
 * Every boot counts itself in a RAM word that no startup code touches
 * (BOOTS, as in nrf_bor.c; a machine reset keeps RAM).
 *   First boot: P0.11 an input; TIMER1 at 1 MHz with a compare RESET_US
 *     after its start, whose interrupt requests a system reset
 *     (SYSRESETREQ). Renode queues the reset as a synced-state action, so
 *     it runs at the lattice point after the compare.
 *   Later boots: P0.13 high (the reset happened), then P0.15 driven to the
 *     level of P0.11 read once; then WFI with no interrupt enabled.
 * A test drives P0.11 high in the cell of the compare, so the input takes
 * effect at the reset's lattice point (ceil_L, ADR-003 D2). In the RUN_FOR
 * drive the reset runs inside the RUN_FOR, before bb's input, and the second
 * boot reads P0.11 high; in the held drive bb's input runs inside the hold,
 * before the reset, which clears the GPIO port's input levels, so it reads
 * P0.11 low. */
#include "nrf_gate.h"

#define IN_PIN 11u
#define RESET_PIN 13u
#define COPY_PIN 15u
#define RESET_US 1004u
#define BOOTS (*(volatile uint32_t *)0x20030000u)

void TIMER1_IRQHandler(void)
{
    if (NRF_TIMER1->EVENTS_COMPARE[0]) {
        NRF_TIMER1->EVENTS_COMPARE[0] = 0;
        NVIC_SystemReset();
    }
}

int main(void)
{
    uint32_t boots = BOOTS + 1u;
    BOOTS = boots;
    pin_input(IN_PIN);
    pin_output(RESET_PIN);
    pin_output(COPY_PIN);
    if (boots == 1u) {
        NRF_TIMER1->MODE = TIMER_MODE_MODE_Timer;
        NRF_TIMER1->BITMODE = TIMER_BITMODE_BITMODE_32Bit;
        NRF_TIMER1->PRESCALER = 4; /* 16 MHz / 2^4 = 1 MHz */
        NRF_TIMER1->CC[0] = RESET_US;
        NRF_TIMER1->INTENSET = TIMER_INTENSET_COMPARE0_Msk;
        NVIC_EnableIRQ(TIMER1_IRQn);
        NRF_TIMER1->TASKS_START = 1;
    } else {
        pin_set(RESET_PIN);
        if (NRF_P0->IN & (1u << IN_PIN)) {
            pin_set(COPY_PIN);
        }
    }
    for (;;) {
        __WFI();
    }
}
