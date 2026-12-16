/* doomgeneric platform layer for the BitLevel Doom machine (memory map in doom_machine.rs). */
#include <stdint.h>
#include <string.h>

#include "doomgeneric.h"

#define FRAMEBUFFER ((volatile uint32_t *)0x20000000)
#define KEYBOARD (*(volatile uint32_t *)0x30000004)
#define TIMER_MS (*(volatile uint32_t *)0x30000008)
#define FRAME_FLIP (*(volatile uint32_t *)0x3000000C)

void DG_Init(void) {}

void DG_DrawFrame(void) {
    memcpy((void *)FRAMEBUFFER, DG_ScreenBuffer, DOOMGENERIC_RESX * DOOMGENERIC_RESY * 4);
    FRAME_FLIP = 1;
}

uint32_t DG_GetTicksMs(void) { return TIMER_MS; }

void DG_SleepMs(uint32_t ms) {
    uint32_t start = TIMER_MS;
    while (TIMER_MS - start < ms) {}
}

/* Keyboard: reading peeks the oldest event (0 = none), writing pops it. */
int DG_GetKey(int *pressed, unsigned char *key) {
    uint32_t ev = KEYBOARD;
    if (!ev) return 0;
    KEYBOARD = 0;
    *pressed = (ev >> 8) & 1;
    *key = (unsigned char)ev;
    return 1;
}

void DG_SetWindowTitle(const char *title) { (void)title; }

int main(void) {
    static char *argv[] = {"doom", "-iwad", "doom1.wad", NULL};
    doomgeneric_Create(3, argv);
    for (;;) doomgeneric_Tick();
}
