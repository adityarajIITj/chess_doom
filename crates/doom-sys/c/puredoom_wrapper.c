#include <ctype.h>
#include <setjmp.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

/*
 * Zero-disk PureDOOM wrapper.
 * We intentionally do NOT define DOOM_IMPLEMENT_FILE_IO, DOOM_IMPLEMENT_GETTIME,
 * DOOM_IMPLEMENT_EXIT, DOOM_IMPLEMENT_GETENV, DOOM_IMPLEMENT_MALLOC, or DOOM_IMPLEMENT_PRINT
 * so zero platform headers (like winsock.h) or OS file calls are compiled in.
 */
#define DOOM_IMPLEMENTATION
#include "PureDOOM.h"

typedef struct {
    const uint8_t* data;
    size_t len;
    size_t pos;
} MemFile;

static const uint8_t* g_wad_ptr = NULL;
static size_t g_wad_len = 0;
static const char* g_detected_wad_name = NULL;
static int g_wad_open_count = 0;
static int g_write_reject_count = 0;
static doom_exit_fn g_user_exit_cb = NULL;
static jmp_buf g_exit_jmp;
static int g_exit_jmp_active = 0;
static int g_last_exit_code = 0;

static uint32_t read_u32_le(const uint8_t* p) {
    return ((uint32_t)p[0])
         | ((uint32_t)p[1] << 8)
         | ((uint32_t)p[2] << 16)
         | ((uint32_t)p[3] << 24);
}

/*
 * Inspects the in-memory WAD lump directory to pick the exact virtual filename
 * PureDOOM expects (doom1.wad vs doom.wad vs doomu.wad vs doom2.wad).
 */
static const char* detect_wad_virtual_name(const uint8_t* data, size_t len) {
    if (!data || len < 12) {
        return NULL;
    }
    uint32_t numlumps = read_u32_le(data + 4);
    uint32_t infotableofs = read_u32_le(data + 8);
    if (numlumps == 0 || (size_t)infotableofs > len || (size_t)numlumps > (len - infotableofs) / 16) {
        return NULL;
    }
    int has_map01 = 0;
    int has_e4m1 = 0;
    int has_e2m1 = 0;
    for (uint32_t i = 0; i < numlumps; ++i) {
        const char* name = (const char*)(data + infotableofs + (size_t)i * 16 + 8);
        if (strncmp(name, "MAP01", 5) == 0 && (name[5] == '\0')) has_map01 = 1;
        else if (strncmp(name, "E4M1", 4) == 0 && (name[4] == '\0')) has_e4m1 = 1;
        else if (strncmp(name, "E2M1", 4) == 0 && (name[4] == '\0')) has_e2m1 = 1;
    }
    if (has_map01) return "doom2.wad";
    if (has_e4m1) return "doomu.wad";
    if (has_e2m1) return "doom.wad";
    return "doom1.wad";
}

static void chessdoom_exit_trampoline(int code) {
    g_last_exit_code = code;
    if (g_user_exit_cb) {
        g_user_exit_cb(code);
    }
    if (g_exit_jmp_active) {
        longjmp(g_exit_jmp, 1);
    }
}

static void* chessdoom_malloc(int size) {
    if (size <= 0) {
        size = 1;
    }
    return malloc((size_t)size);
}

static void chessdoom_free(void* ptr) {
    free(ptr);
}

static const char* path_basename(const char* path) {
    const char* last = path;
    for (const char* p = path; *p; ++p) {
        if (*p == '/' || *p == '\\') {
            last = p + 1;
        }
    }
    return last;
}

static int eq_ascii_icase(const char* a, const char* b) {
    while (*a && *b) {
        if (tolower((unsigned char)*a) != tolower((unsigned char)*b)) {
            return 0;
        }
        ++a;
        ++b;
    }
    return *a == '\0' && *b == '\0';
}

static void* mem_open(const char* filename, const char* mode) {
    if (!filename || !mode || !g_wad_ptr || g_wad_len == 0) {
        return NULL;
    }
    /* Zero-disk: reject all write/append/update requests cleanly. */
    if (strchr(mode, 'w') || strchr(mode, 'a') || strchr(mode, '+')) {
        g_write_reject_count += 1;
        return NULL;
    }

    const char* base = path_basename(filename);
    int matched = 0;
    if (g_detected_wad_name) {
        matched = eq_ascii_icase(base, g_detected_wad_name);
    } else {
        matched = eq_ascii_icase(base, "doom1.wad") ||
                  eq_ascii_icase(base, "doom.wad") ||
                  eq_ascii_icase(base, "doomu.wad") ||
                  eq_ascii_icase(base, "doom2.wad");
    }
    if (matched) {
        MemFile* mf = (MemFile*)malloc(sizeof(MemFile));
        if (!mf) {
            return NULL;
        }
        mf->data = g_wad_ptr;
        mf->len = g_wad_len;
        mf->pos = 0;
        g_wad_open_count += 1;
        return mf;
    }

    return NULL;
}

static void mem_close(void* handle) {
    free(handle);
}

static int mem_read(void* handle, void* buf, int count) {
    if (!handle || !buf || count <= 0) {
        return 0;
    }
    MemFile* mf = (MemFile*)handle;
    if (mf->pos >= mf->len) {
        return 0;
    }
    size_t avail = mf->len - mf->pos;
    size_t to_read = (size_t)count < avail ? (size_t)count : avail;
    memcpy(buf, mf->data + mf->pos, to_read);
    mf->pos += to_read;
    return (int)to_read;
}

static int mem_write(void* handle, const void* buf, int count) {
    (void)handle;
    (void)buf;
    (void)count;
    return -1;
}

static int mem_seek(void* handle, int offset, doom_seek_t origin) {
    if (!handle) {
        return -1;
    }
    MemFile* mf = (MemFile*)handle;
    int64_t next = (int64_t)mf->pos;
    switch (origin) {
        case DOOM_SEEK_SET:
            next = (int64_t)offset;
            break;
        case DOOM_SEEK_CUR:
            next = (int64_t)mf->pos + (int64_t)offset;
            break;
        case DOOM_SEEK_END:
            next = (int64_t)mf->len + (int64_t)offset;
            break;
        default:
            return -1;
    }
    if (next < 0 || next > (int64_t)mf->len) {
        return -1;
    }
    mf->pos = (size_t)next;
    return 0;
}

static int mem_tell(void* handle) {
    if (!handle) {
        return -1;
    }
    MemFile* mf = (MemFile*)handle;
    return (int)mf->pos;
}

static int mem_eof(void* handle) {
    if (!handle) {
        return 1;
    }
    MemFile* mf = (MemFile*)handle;
    return mf->pos >= mf->len ? 1 : 0;
}

static char* mem_getenv(const char* var) {
    if (var && strcmp(var, "HOME") == 0) {
        /* PureDOOM requires $HOME to be non-NULL even when file I/O is fully in-memory. */
        static char home[] = ".";
        return home;
    }
    /* Returning NULL for DOOMWADDIR causes PureDOOM to probe "." in our RAM VFS. */
    return NULL;
}

void chessdoom_set_wad_buffer(const uint8_t* ptr, size_t len) {
    g_wad_ptr = ptr;
    g_wad_len = len;
    g_detected_wad_name = detect_wad_virtual_name(ptr, len);
    g_wad_open_count = 0;
    g_write_reject_count = 0;
}

int chessdoom_get_wad_open_count(void) {
    return g_wad_open_count;
}

int chessdoom_get_write_reject_count(void) {
    return g_write_reject_count;
}

int chessdoom_test_vfs_read_and_write_guard(const char* name) {
    void* w = mem_open(name, "wb");
    if (w != NULL) {
        mem_close(w);
        return -1;
    }
    void* r = mem_open(name, "rb");
    if (!r) {
        return -2;
    }
    if (mem_seek(r, 0, DOOM_SEEK_END) != 0) {
        mem_close(r);
        return -3;
    }
    int sz = mem_tell(r);
    if (sz != (int)g_wad_len || !mem_eof(r)) {
        mem_close(r);
        return -4;
    }
    if (mem_seek(r, 0, DOOM_SEEK_SET) != 0 || mem_tell(r) != 0) {
        mem_close(r);
        return -5;
    }
    uint8_t header[4] = {0, 0, 0, 0};
    int n = mem_read(r, header, 4);
    mem_close(r);
    if (n != 4 || memcmp(header, g_wad_ptr, 4) != 0) {
        return -6;
    }
    return 0;
}

void chessdoom_configure_callbacks(
    doom_gettime_fn gettime_cb,
    doom_print_fn print_cb,
    doom_exit_fn exit_cb
) {
    doom_set_malloc(chessdoom_malloc, chessdoom_free);
    doom_set_file_io(mem_open, mem_close, mem_read, mem_write, mem_seek, mem_tell, mem_eof);
    doom_set_getenv(mem_getenv);
    if (gettime_cb) {
        doom_set_gettime(gettime_cb);
    }
    if (print_cb) {
        doom_set_print(print_cb);
    }
    g_user_exit_cb = exit_cb;
    doom_set_exit(chessdoom_exit_trampoline);
}

int chessdoom_init(int flags) {
    static char arg0[] = "chessdoom";
    static char* argv[] = { arg0, NULL };
    g_last_exit_code = 0;
    g_exit_jmp_active = 1;
    if (setjmp(g_exit_jmp) != 0) {
        g_exit_jmp_active = 0;
        return g_last_exit_code != 0 ? g_last_exit_code : 1;
    }
    doom_init(1, argv, flags);
    g_exit_jmp_active = 0;
    return 0;
}

int chessdoom_update(void) {
    g_last_exit_code = 0;
    g_exit_jmp_active = 1;
    if (setjmp(g_exit_jmp) != 0) {
        g_exit_jmp_active = 0;
        return g_last_exit_code != 0 ? g_last_exit_code : 1;
    }
    doom_update();
    g_exit_jmp_active = 0;
    return 0;
}

int chessdoom_force_update(void) {
    g_last_exit_code = 0;
    g_exit_jmp_active = 1;
    if (setjmp(g_exit_jmp) != 0) {
        g_exit_jmp_active = 0;
        return g_last_exit_code != 0 ? g_last_exit_code : 1;
    }
    doom_force_update();
    g_exit_jmp_active = 0;
    return 0;
}

const uint8_t* chessdoom_get_framebuffer_rgba(void) {
    return doom_get_framebuffer(4);
}

void chessdoom_key_down(int key) {
    doom_key_down((doom_key_t)key);
}

void chessdoom_key_up(int key) {
    doom_key_up((doom_key_t)key);
}
