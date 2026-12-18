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

/* ---------------------------------------------------------------------------------------------
 * Sound: 8 channels at SOUND_BASE (doom_machine.rs SOUND_ADDR), 16 bytes each:
 *   +0 sample address  +4 sample count  +8 rate (Hz)
 *   +12 control: write vol_l | vol_r << 8 | START << 16 | STOP << 17; read bit 0 = playing.
 * START copies the 8-bit unsigned samples out of memory at once, so the lump can be released.
 * Music is not supported (it needs an FM synth).
 * ------------------------------------------------------------------------------------------- */
#include "i_sound.h"
#include "w_wad.h"
#include "z_zone.h"
#include "m_misc.h"

#define SOUND_BASE 0x30000100u
#define SOUND_CHANNELS 8
#define SND_REG(ch, off) (*(volatile uint32_t *)(SOUND_BASE + (ch) * 16u + (off)))
#define SND_START (1u << 16)
#define SND_STOP (1u << 17)

/* Variables m_config.c / i_sound.c bind when FEATURE_SOUND is on (normally in i_sdlsound.c). */
int use_libsamplerate = 0;
float libsamplerate_scale = 0.65f;
void I_InitTimidityConfig(void) {}

static boolean sfx_prefix;

static uint32_t snd_volumes(int vol, int sep) {
    int l = ((254 - sep) * vol) / 127, r = (sep * vol) / 127;
    if (l > 255) l = 255;
    if (r > 255) r = 255;
    return (uint32_t)l | ((uint32_t)r << 8);
}

static boolean Snd_Init(boolean use_sfx_prefix) {
    sfx_prefix = use_sfx_prefix;
    return true;
}
/* No register writes: Doom quits through here even on a machine without a Sound device. */
static void Snd_Shutdown(void) {}
static int Snd_GetSfxLumpNum(sfxinfo_t *sfx) {
    char name[9];
    if (sfx->link) sfx = sfx->link;
    if (sfx_prefix) M_snprintf(name, sizeof(name), "ds%s", sfx->name);
    else M_StringCopy(name, sfx->name, sizeof(name));
    return W_CheckNumForName(name); /* -1: sound missing from this WAD, stays silent */
}
static void Snd_Update(void) {}
static void Snd_UpdateParams(int ch, int vol, int sep) {
    if (ch >= 0 && ch < SOUND_CHANNELS) SND_REG(ch, 12) = snd_volumes(vol, sep);
}
static int Snd_Start(sfxinfo_t *sfx, int ch, int vol, int sep) {
    int lump = sfx->lumpnum;
    if (ch < 0 || ch >= SOUND_CHANNELS || lump < 0) return -1;
    const uint8_t *d = W_CacheLumpNum(lump, PU_STATIC);
    uint32_t len = W_LumpLength(lump);
    /* DMX header: format 3, rate, sample count; 16 padding bytes at each end of the data. */
    if (len < 8 || d[0] != 3 || d[1] != 0) {
        W_ReleaseLumpNum(lump);
        return -1;
    }
    uint32_t rate = d[2] | (d[3] << 8);
    uint32_t n = d[4] | (d[5] << 8) | (d[6] << 16) | ((uint32_t)d[7] << 24);
    const uint8_t *samples = d + 8;
    if (n > len - 8) n = len - 8;
    if (n > 32) {
        samples += 16;
        n -= 32;
    }
    SND_REG(ch, 0) = (uint32_t)(uintptr_t)samples;
    SND_REG(ch, 4) = n;
    SND_REG(ch, 8) = rate;
    SND_REG(ch, 12) = snd_volumes(vol, sep) | SND_START;
    W_ReleaseLumpNum(lump);
    return ch;
}
static void Snd_Stop(int ch) {
    if (ch >= 0 && ch < SOUND_CHANNELS) SND_REG(ch, 12) = SND_STOP;
}
static boolean Snd_IsPlaying(int ch) {
    return ch >= 0 && ch < SOUND_CHANNELS && (SND_REG(ch, 12) & 1);
}
static void Snd_Cache(sfxinfo_t *sounds, int num) {
    (void)sounds;
    (void)num;
}

static snddevice_t snd_devices[] = {SNDDEVICE_SB};
sound_module_t DG_sound_module = {
    snd_devices, 1, Snd_Init, Snd_Shutdown, Snd_GetSfxLumpNum, Snd_Update,
    Snd_UpdateParams, Snd_Start, Snd_Stop, Snd_IsPlaying, Snd_Cache,
};

/* No music: every call is a no-op. */
static boolean Mus_Init(void) { return false; }
static void Mus_Void(void) {}
static void Mus_SetVolume(int v) { (void)v; }
static void *Mus_Register(void *data, int len) {
    (void)data;
    (void)len;
    return NULL;
}
static void Mus_Unregister(void *h) { (void)h; }
static void Mus_Play(void *h, boolean looping) {
    (void)h;
    (void)looping;
}
static boolean Mus_IsPlaying(void) { return false; }
music_module_t DG_music_module = {
    NULL, 0, Mus_Init, Mus_Void, Mus_SetVolume, Mus_Void, Mus_Void,
    Mus_Register, Mus_Unregister, Mus_Play, Mus_Void, Mus_IsPlaying, NULL,
};
