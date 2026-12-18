// nvr-panel: libtinyh264.a in this copy calls these two instead of heap_caps_malloc_prefer /
// heap_caps_calloc_prefer (symbols renamed with objcopy, see README.md). The library asks for internal RAM first and
// takes PSRAM only when internal RAM runs out, so whether its ~57 KB blocks land in internal RAM depended on how much
// was free when the decoder opened (enough free RAM = one of them could take most of it). Here placement is fixed:
// blocks up to 16 KB keep the library order (internal first), bigger ones go to PSRAM first.
//
// What the decoder asks for at 640x368 (measured 18/12/2026): two 353 KB frames and four ~57 KB blocks, two 15375 B,
// two 8640 B, and ~25 small blocks of <= 3.7 KB (~25 KB in total). Decode time per frame (dec_us in /api/status),
// with the decoder code in IRAM:
//   blocks <= 16 KB internal (this)                  37.4 ms, internal heap ~85 KB
//   <= 4 KB and the 15375 B pair internal            40.1 ms, ~102 KB
//   same, decoder code run from flash                42.3 ms, ~124 KB
// The camera comes first: the speed is worth the RAM (plans/INTERNAL_RAM_PLAN.md, stage 7).
#include <stdarg.h>
#include <stddef.h>
#include <esp_heap_caps.h>

#define PSRAM_CAPS (MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT)
#define MAX_CAPS 8

static int keep_internal(size_t n)
{
    return n <= 16 * 1024;
}

static size_t read_caps(uint32_t *caps, size_t num, va_list ap)
{
    size_t n = num < MAX_CAPS ? num : MAX_CAPS;
    for (size_t i = 0; i < num; i++) {
        uint32_t c = va_arg(ap, uint32_t);
        if (i < n) {
            caps[i] = c;
        }
    }
    return n;
}

void *tinyh264_malloc_prefer(size_t size, size_t num, ...)
{
    uint32_t caps[MAX_CAPS];
    va_list ap;
    va_start(ap, num);
    size_t n = read_caps(caps, num, ap);
    va_end(ap);
    void *p = keep_internal(size) ? NULL : heap_caps_malloc(size, PSRAM_CAPS);
    for (size_t i = 0; !p && i < n; i++) {
        p = heap_caps_malloc(size, caps[i]);
    }
    return p ? p : heap_caps_malloc(size, PSRAM_CAPS);
}

void *tinyh264_calloc_prefer(size_t count, size_t size, size_t num, ...)
{
    uint32_t caps[MAX_CAPS];
    va_list ap;
    va_start(ap, num);
    size_t n = read_caps(caps, num, ap);
    va_end(ap);
    void *p = keep_internal(count * size) ? NULL : heap_caps_calloc(count, size, PSRAM_CAPS);
    for (size_t i = 0; !p && i < n; i++) {
        p = heap_caps_calloc(count, size, caps[i]);
    }
    return p ? p : heap_caps_calloc(count, size, PSRAM_CAPS);
}

// Only libtinyh264.a references the two functions above, and the linker scans it after this component's library;
// the app calls this once (src/cam.rs) so the object holding them is always linked.
void tinyh264_psram_link(void)
{
}

