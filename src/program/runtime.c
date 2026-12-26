/* The runtime of a program built by `fgx build --exe`.
 *
 * Text is counted: a copy adds an owner, and the last one to let go frees it.
 * What the program itself declares, and its lists and maps, have the same
 * rules in the code generated below this part. Every operation does what
 * `fgx run` does, and stops with the same words when it cannot.
 */
#if defined(_WIN32) && !defined(__USE_MINGW_ANSI_STDIO)
#define __USE_MINGW_ANSI_STDIO 1
#endif
#include <errno.h>
#include <inttypes.h>
#include <math.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <shellapi.h>
#include <fcntl.h>
#include <io.h>
#define fgx_is_terminal(file) _isatty(_fileno(file))
#else
#include <unistd.h>
#define fgx_is_terminal(file) isatty(fileno(file))
#endif

#define FGX_UNUSED __attribute__((unused))
#define FGX static FGX_UNUSED
#define FGX_FAST static inline FGX_UNUSED
#define FGX_RARE(condition) __builtin_expect(!!(condition), 0)

/* ---- Stopping */

_Noreturn FGX void fgx_trap(const char *code, const char *format, ...) {
    va_list values;
    fflush(stdout);
    fprintf(stderr, "trap: %s: ", code);
    va_start(values, format);
    vfprintf(stderr, format, values);
    va_end(values);
    fputc('\n', stderr);
    fflush(stderr);
    exit(1);
}

#ifndef FGX_CHECK_MEMORY
FGX void *fgx_take(size_t size) {
    void *memory = malloc(size ? size : 1);
    if (!memory) fgx_trap("out_of_memory", "%zu bytes were not to be had", size);
    return memory;
}

FGX void *fgx_grow(void *memory, size_t size) {
    memory = realloc(memory, size ? size : 1);
    if (!memory) fgx_trap("out_of_memory", "%zu bytes were not to be had", size);
    return memory;
}

#define fgx_free free
#else
/* For this compiler's own tests: what is let go of is overwritten and never
 * used again, letting go twice stops the program, and what is left at the end
 * is counted. */
typedef struct { uint64_t mark, size; } fgx_block;
static long long fgx_live;

FGX void *fgx_take(size_t size) {
    fgx_block *block = malloc(sizeof *block + size + 1);
    *block = (fgx_block){0x600d600d600d600dull, size};
    memset(block + 1, 0xa5, size);
    fgx_live++;
    return block + 1;
}

FGX void fgx_free(void *memory) {
    if (!memory) return;
    fgx_block *block = (fgx_block *)memory - 1;
    if (block->mark != 0x600d600d600d600dull) { fprintf(stderr, "memory: let go of twice\n"); fflush(stdout); abort(); }
    block->mark = 0xdeaddeaddeaddeadull;
    memset(memory, 0xdd, block->size);
    fgx_live--;
}

FGX void *fgx_grow(void *memory, size_t size) {
    void *fresh = fgx_take(size);
    if (memory) {
        size_t had = ((fgx_block *)memory - 1)->size;
        memcpy(fresh, memory, had < size ? had : size);
        fgx_free(memory);
    }
    return fresh;
}

static __attribute__((destructor)) void fgx_count_left(void) {
    fprintf(stderr, "memory: %lld left\n", fgx_live);
}
#endif

/* ---- Whole numbers: each operation at its type's width */

typedef __int128 fgx_wide;

_Noreturn FGX void fgx_overflow(const char *op, fgx_wide result, const char *type) {
    if (result > INT64_MAX || result < INT64_MIN) {
        fgx_trap("integer_overflow", "checked integer arithmetic failed");
    }
    fgx_trap("integer_overflow", "%s result %" PRId64 " does not fit %s", op, (int64_t)result, type);
}

FGX void fgx_wide_text(fgx_wide value, char *out) {
    char digits[48];
    size_t count = 0, at = 0;
    unsigned __int128 rest = value < 0 ? -(unsigned __int128)value : (unsigned __int128)value;
    do {
        digits[count++] = (char)('0' + (int)(rest % 10));
        rest /= 10;
    } while (rest);
    if (value < 0) out[at++] = '-';
    while (count) out[at++] = digits[--count];
    out[at] = 0;
}

_Noreturn FGX void fgx_no_fit(fgx_wide value, const char *type) {
    char text[48];
    fgx_wide_text(value, text);
    fgx_trap("integer_overflow", "%s does not fit %s", text, type);
}

FGX void fgx_float_text(double value, char *out);
FGX void fgx_short_float(double value, char *out);

#define FGX_INTEGER(NAME, C, LOW, HIGH, BITS)                                                      \
    FGX_FAST C fgx_add_##NAME(C a, C b) {                                                          \
        C r;                                                                                       \
        if (FGX_RARE(__builtin_add_overflow(a, b, &r))) fgx_overflow("+", (fgx_wide)a + b, #NAME); \
        return r;                                                                                  \
    }                                                                                              \
    FGX_FAST C fgx_sub_##NAME(C a, C b) {                                                          \
        C r;                                                                                       \
        if (FGX_RARE(__builtin_sub_overflow(a, b, &r))) fgx_overflow("-", (fgx_wide)a - b, #NAME); \
        return r;                                                                                  \
    }                                                                                              \
    FGX_FAST C fgx_mul_##NAME(C a, C b) {                                                          \
        C r;                                                                                       \
        if (FGX_RARE(__builtin_mul_overflow(a, b, &r))) fgx_overflow("*", (fgx_wide)a * b, #NAME); \
        return r;                                                                                  \
    }                                                                                              \
    FGX_FAST C fgx_div_##NAME(C a, C b) {                                                          \
        if (FGX_RARE(b == 0)) fgx_trap("division_by_zero", "integer division by zero");            \
        if (FGX_RARE((LOW) < 0 && a == (LOW) && b == (C)-1))                                       \
            fgx_trap("integer_overflow", "/ of the smallest " #NAME " by -1 overflows");           \
        return (C)(a / b);                                                                         \
    }                                                                                              \
    FGX_FAST C fgx_rem_##NAME(C a, C b) {                                                          \
        if (FGX_RARE(b == 0)) fgx_trap("division_by_zero", "integer modulo by zero");              \
        if (FGX_RARE((LOW) < 0 && a == (LOW) && b == (C)-1))                                       \
            fgx_trap("integer_overflow", "%% of the smallest " #NAME " by -1 overflows");          \
        return (C)(a % b);                                                                         \
    }                                                                                              \
    FGX_FAST C fgx_shl_##NAME(C a, int64_t b) {                                                    \
        if (FGX_RARE(b < 0 || b >= (BITS)))                                                        \
            fgx_trap("invalid_shift", "shift amount %" PRId64 " is outside 0..%d for " #NAME, b, BITS); \
        return (C)((uint64_t)a << b);                                                              \
    }                                                                                              \
    FGX_FAST C fgx_shr_##NAME(C a, int64_t b) {                                                    \
        if (FGX_RARE(b < 0 || b >= (BITS)))                                                        \
            fgx_trap("invalid_shift", "shift amount %" PRId64 " is outside 0..%d for " #NAME, b, BITS); \
        return (C)(a >> b);                                                                        \
    }                                                                                              \
    FGX_FAST C fgx_to_##NAME(fgx_wide value) {                                                     \
        if (FGX_RARE(value < (fgx_wide)(LOW) || value > (fgx_wide)(HIGH))) fgx_no_fit(value, #NAME); \
        return (C)value;                                                                           \
    }                                                                                              \
    FGX_FAST C fgx_float_to_##NAME(double value) {                                                 \
        double whole = trunc(value);                                                               \
        if (FGX_RARE(!(whole >= -1.8e19 && whole <= 1.8446744073709551616e19 &&                    \
                       (fgx_wide)whole >= (fgx_wide)(LOW) && (fgx_wide)whole <= (fgx_wide)(HIGH)))) { \
            char text[400];                                                                        \
            fgx_short_float(value, text);                                                          \
            fgx_trap("integer_overflow", "%s does not fit " #NAME, text);                          \
        }                                                                                          \
        return (C)whole;                                                                           \
    }

FGX_INTEGER(i8, int8_t, INT8_MIN, INT8_MAX, 8)
FGX_INTEGER(i16, int16_t, INT16_MIN, INT16_MAX, 16)
FGX_INTEGER(i32, int32_t, INT32_MIN, INT32_MAX, 32)
FGX_INTEGER(i64, int64_t, INT64_MIN, INT64_MAX, 64)
FGX_INTEGER(isize, int64_t, INT64_MIN, INT64_MAX, 64)
FGX_INTEGER(u8, uint8_t, 0, UINT8_MAX, 8)
FGX_INTEGER(u16, uint16_t, 0, UINT16_MAX, 16)
FGX_INTEGER(u32, uint32_t, 0, UINT32_MAX, 32)
FGX_INTEGER(u64, uint64_t, 0, UINT64_MAX, 64)
FGX_INTEGER(usize, uint64_t, 0, UINT64_MAX, 64)

FGX_FAST fgx_wide fgx_abs(fgx_wide value) {
    if (FGX_RARE(value == INT64_MIN)) fgx_trap("integer_overflow", "abs of the most negative integer");
    return value < 0 ? -value : value;
}

FGX int64_t fgx_int_pow(int64_t base, int64_t exponent) {
    int64_t result = 1, factor = base;
    if (exponent < 0 || exponent > UINT32_MAX)
        fgx_trap("invalid_exponent", "pow needs a whole exponent from 0, not %" PRId64, exponent);
    for (int64_t left = exponent; left; left >>= 1) {
        if ((left & 1) && __builtin_mul_overflow(result, factor, &result))
            fgx_trap("integer_overflow", "%" PRId64 " to the power %" PRId64 " does not fit i64", base, exponent);
        if (left > 1 && __builtin_mul_overflow(factor, factor, &factor))
            fgx_trap("integer_overflow", "%" PRId64 " to the power %" PRId64 " does not fit i64", base, exponent);
    }
    return result;
}

/* ---- Fractions */

/* -1, 0, or 1; two numbers of which one is not a number have no order. */
FGX_FAST int fgx_order(double a, double b) {
    if (FGX_RARE(a != a || b != b)) fgx_trap("type_error", "numeric comparison is unordered");
    return (a > b) - (a < b);
}

FGX double fgx_fdiv(double a, double b) {
    if (FGX_RARE(b == 0.0)) fgx_trap("division_by_zero", "float division by zero");
    return a / b;
}

/* The fewest digits that read back as the value, and the place of the point:
 * 0.d1d2d3 times ten to the `point`. */
FGX int fgx_digits(double value, char *digits, int *point) {
    char text[40];
    for (int precision = 0; precision < 17; precision++) {
        snprintf(text, sizeof text, "%.*e", precision, value);
        if (strtod(text, NULL) == value) break;
    }
    int count = 0;
    char *at = text;
    for (; *at && *at != 'e'; at++)
        if (*at >= '0' && *at <= '9') digits[count++] = *at;
    *point = atoi(at + 1) + 1;
    while (count > 1 && digits[count - 1] == '0') count--;
    digits[count] = 0;
    return count;
}

/* As the literal is written: `2.0`, never `2` or `2e0`. Up to 330 bytes. */
FGX void fgx_float_text(double value, char *out) {
    if (value != value) { strcpy(out, "NaN"); return; }
    if (signbit(value)) { *out++ = '-'; value = -value; }
    if (value > 1.7976931348623157e308) { strcpy(out, "inf"); return; }
    if (value == 0.0) { strcpy(out, "0.0"); return; }
    char digits[40];
    int point, count = fgx_digits(value, digits, &point);
    if (point <= 0) {
        *out++ = '0';
        *out++ = '.';
        for (int zero = point; zero < 0; zero++) *out++ = '0';
        memcpy(out, digits, (size_t)count + 1);
        return;
    }
    for (int at = 0; at < point; at++) *out++ = at < count ? digits[at] : '0';
    *out++ = '.';
    if (count <= point) *out++ = '0';
    for (int at = point; at < count; at++) *out++ = digits[at];
    *out = 0;
}

/* As a message shows it: `-1`, not `-1.0`. */
FGX void fgx_short_float(double value, char *out) {
    fgx_float_text(value, out);
    size_t length = strlen(out);
    if (length > 2 && !strcmp(out + length - 2, ".0")) out[length - 2] = 0;
}

FGX double fgx_in_domain(double value, const char *name, bool fits) {
    if (FGX_RARE(!fits)) {
        char text[400];
        fgx_short_float(value, text);
        fgx_trap("math_domain", "%s of %s", name, text);
    }
    return value;
}

FGX double fgx_pow(double base, double exponent) {
    double value = pow(base, exponent);
    if (FGX_RARE(value != value)) {
        char from[400], to[400];
        fgx_short_float(base, from);
        fgx_short_float(exponent, to);
        fgx_trap("math_domain", "pow(%s, %s) is not a number", from, to);
    }
    return value;
}

/* ---- Text */

typedef struct { int64_t owners; size_t room; char at[]; } fgx_chars;
/* A run of UTF-8 in characters it owns a share of, or in the program itself. */
typedef struct { fgx_chars *own; const char *at; size_t len; } fgx_str;

_Noreturn FGX void fgx_trap_text(const char *code, fgx_str text) {
    fgx_trap(code, "%.*s", (int)text.len, text.at ? text.at : "");
}

#define FGX_TEXT(literal) ((fgx_str){NULL, literal, sizeof(literal) - 1})
#define FGX_CONST_TEXT(literal) {NULL, literal, sizeof(literal) - 1}
#define FGX_WORD_(x) #x
#define FGX_WORD(x) FGX_WORD_(x)

/* Something the program was built to reach; a list of them ends with none. */
typedef struct { const char *at; size_t len; } fgx_grant;

FGX_FAST fgx_str keep_str(fgx_str text) {
    if (text.own) text.own->owners++;
    return text;
}

FGX_FAST void drop_str(fgx_str text) {
    if (text.own && --text.own->owners == 0) fgx_free(text.own);
}

FGX fgx_str fgx_new_text(size_t len, char **at) {
    if (len == 0) { *at = NULL; return FGX_TEXT(""); }
    fgx_chars *own = fgx_take(sizeof(fgx_chars) + len);
    own->owners = 1;
    own->room = len;
    *at = own->at;
    return (fgx_str){own, own->at, len};
}

FGX fgx_str fgx_copy_text(const char *from, size_t len) {
    char *at;
    fgx_str text = fgx_new_text(len, &at);
    if (len) memcpy(at, from, len);
    return text;
}

/* A part of a text, sharing its characters. */
FGX fgx_str fgx_part(fgx_str text, size_t start, size_t len) {
    if (len == 0) return FGX_TEXT("");
    return keep_str((fgx_str){text.own, text.at + start, len});
}

typedef struct { char *at; size_t len, room; } fgx_buffer;

FGX char *fgx_room(fgx_buffer *out, size_t more) {
    if (out->len + more > out->room) {
        out->room = (out->len + more) * 2 + 32;
        out->at = fgx_grow(out->at, sizeof(fgx_chars) + out->room);
    }
    return out->at + sizeof(fgx_chars) + out->len;
}

FGX void fgx_put(fgx_buffer *out, const char *from, size_t len) {
    if (!len) return;
    memcpy(fgx_room(out, len), from, len);
    out->len += len;
}

FGX void fgx_put_text(fgx_buffer *out, fgx_str text) { fgx_put(out, text.at, text.len); }
FGX void fgx_put_words(fgx_buffer *out, const char *words) { fgx_put(out, words, strlen(words)); }

FGX fgx_str fgx_finish(fgx_buffer *out) {
    if (!out->len) { fgx_free(out->at); return FGX_TEXT(""); }
    fgx_chars *own = (fgx_chars *)out->at;
    own->owners = 1;
    own->room = out->room;
    return (fgx_str){own, own->at, out->len};
}

FGX fgx_str fgx_join(fgx_str a, fgx_str b) {
    char *at;
    fgx_str text = fgx_new_text(a.len + b.len, &at);
    if (a.len) memcpy(at, a.at, a.len);
    if (b.len) memcpy(at + a.len, b.at, b.len);
    return text;
}

/* `text += more`, where it is if nobody else has it. */
FGX void fgx_append(fgx_str *text, fgx_str more) {
    fgx_chars *own = text->own;
    if (!more.len) return;
    size_t len = text->len + more.len;
    if (!own || own->owners != 1 || own == more.own || text->at != own->at) {
        size_t room = len < 32 ? 64 : len * 2;
        fgx_chars *fresh = fgx_take(sizeof *fresh + room);
        fresh->owners = 1;
        fresh->room = room;
        if (text->len) memcpy(fresh->at, text->at, text->len);
        memcpy(fresh->at + text->len, more.at, more.len);
        drop_str(*text);
        *text = (fgx_str){fresh, fresh->at, len};
        return;
    }
    if (own->room < len) {
        own = fgx_grow(own, sizeof *own + len * 2);
        own->room = len * 2;
    }
    memcpy(own->at + text->len, more.at, more.len);
    *text = (fgx_str){own, own->at, len};
}

FGX_FAST bool eq_str(fgx_str a, fgx_str b) {
    return a.len == b.len && (a.at == b.at || memcmp(a.at, b.at, a.len) == 0);
}

FGX int fgx_text_order(fgx_str a, fgx_str b) {
    size_t len = a.len < b.len ? a.len : b.len;
    int order = len ? memcmp(a.at, b.at, len) : 0;
    return order ? (order > 0) - (order < 0) : (a.len > b.len) - (a.len < b.len);
}

FGX uint64_t hash_str(fgx_str text) {
    uint64_t hash = 14695981039346656037ull;
    for (size_t at = 0; at < text.len; at++) hash = (hash ^ (uint8_t)text.at[at]) * 1099511628211ull;
    return hash;
}

FGX_FAST uint64_t fgx_mix(uint64_t hash, uint64_t more) {
    hash ^= more + 0x9e3779b97f4a7c15ull + (hash << 6) + (hash >> 2);
    return hash * 0xff51afd7ed558ccdull;
}

/* The number of bytes of the character that starts here. */
FGX_FAST size_t fgx_char_len(const char *at) {
    uint8_t first = (uint8_t)*at;
    return first < 0x80 ? 1 : first < 0xe0 ? 2 : first < 0xf0 ? 3 : 4;
}

FGX uint32_t fgx_decode(const char *text) {
    const uint8_t *at = (const uint8_t *)text;
    switch (fgx_char_len(text)) {
        case 1: return at[0];
        case 2: return (uint32_t)(at[0] & 31) << 6 | (at[1] & 63);
        case 3: return (uint32_t)(at[0] & 15) << 12 | (uint32_t)(at[1] & 63) << 6 | (at[2] & 63);
        default:
            return (uint32_t)(at[0] & 7) << 18 | (uint32_t)(at[1] & 63) << 12 | (uint32_t)(at[2] & 63) << 6 | (at[3] & 63);
    }
}

FGX size_t fgx_encode(uint32_t code, char *out) {
    if (code < 0x80) { out[0] = (char)code; return 1; }
    if (code < 0x800) { out[0] = (char)(0xc0 | code >> 6); out[1] = (char)(0x80 | (code & 63)); return 2; }
    if (code < 0x10000) {
        out[0] = (char)(0xe0 | code >> 12); out[1] = (char)(0x80 | (code >> 6 & 63)); out[2] = (char)(0x80 | (code & 63));
        return 3;
    }
    out[0] = (char)(0xf0 | code >> 18); out[1] = (char)(0x80 | (code >> 12 & 63));
    out[2] = (char)(0x80 | (code >> 6 & 63)); out[3] = (char)(0x80 | (code & 63));
    return 4;
}

FGX_FAST bool fgx_is_char(uint32_t code) { return code < 0xd800 || (code >= 0xe000 && code < 0x110000); }

FGX fgx_str fgx_char_text(uint32_t code) {
    char bytes[4];
    return fgx_copy_text(bytes, fgx_encode(code, bytes));
}

FGX uint64_t fgx_char_count(fgx_str text) {
    uint64_t count = 0;
    for (size_t at = 0; at < text.len; at++) count += ((uint8_t)text.at[at] & 0xc0) != 0x80;
    return count;
}

FGX bool fgx_is_space(uint32_t code) {
    return (code >= 9 && code <= 13) || code == 32 || code == 0x85 || code == 0xa0 || code == 0x1680 ||
           (code >= 0x2000 && code <= 0x200a) || code == 0x2028 || code == 0x2029 || code == 0x202f ||
           code == 0x205f || code == 0x3000;
}

FGX fgx_str fgx_trim(fgx_str text, bool front, bool back) {
    size_t start = 0, end = text.len;
    while (front && start < end && fgx_is_space(fgx_decode(text.at + start))) start += fgx_char_len(text.at + start);
    while (back && end > start) {
        size_t last = end - 1;
        while (last > start && ((uint8_t)text.at[last] & 0xc0) == 0x80) last--;
        if (!fgx_is_space(fgx_decode(text.at + last))) break;
        end = last;
    }
    return fgx_part(text, start, end - start);
}

/* Where `part` starts in `text` from `from` on, or SIZE_MAX. */
FGX size_t fgx_find(fgx_str text, fgx_str part, size_t from) {
    if (part.len == 0) return from <= text.len ? from : SIZE_MAX;
    while (from + part.len <= text.len) {
        const char *hit = memchr(text.at + from, part.at[0], text.len - from - part.len + 1);
        if (!hit) return SIZE_MAX;
        from = (size_t)(hit - text.at);
        if (memcmp(hit, part.at, part.len) == 0) return from;
        from++;
    }
    return SIZE_MAX;
}

FGX bool fgx_starts(fgx_str text, fgx_str part) {
    return text.len >= part.len && (!part.len || memcmp(text.at, part.at, part.len) == 0);
}

FGX bool fgx_ends(fgx_str text, fgx_str part) {
    return text.len >= part.len && (!part.len || memcmp(text.at + text.len - part.len, part.at, part.len) == 0);
}

FGX_FAST bool fgx_at_char(fgx_str text, uint64_t at) {
    return at == text.len || (at < text.len && ((uint8_t)text.at[at] & 0xc0) != 0x80);
}

FGX fgx_str fgx_slice(fgx_str text, uint64_t start, uint64_t end) {
    if (start > end || !fgx_at_char(text, start) || !fgx_at_char(text, end))
        fgx_trap("slice_out_of_bounds", "byte range %" PRIu64 "..%" PRIu64 " is invalid for string of length %zu", start, end, text.len);
    return fgx_part(text, start, end - start);
}

FGX fgx_str fgx_replace(fgx_str text, fgx_str from, fgx_str to) {
    if (!from.len) fgx_trap("empty_pattern", "str_replace pattern must be non-empty");
    fgx_buffer out = {0};
    size_t at = 0, hit;
    while ((hit = fgx_find(text, from, at)) != SIZE_MAX) {
        fgx_put(&out, text.at + at, hit - at);
        fgx_put_text(&out, to);
        at = hit + from.len;
    }
    if (at == 0) { fgx_free(out.at); return keep_str(text); }
    fgx_put(&out, text.at + at, text.len - at);
    return fgx_finish(&out);
}

FGX uint64_t fgx_count(fgx_str text, fgx_str part) {
    if (!part.len) fgx_trap("empty_pattern", "count needs a part to look for");
    uint64_t count = 0;
    for (size_t at = 0; (at = fgx_find(text, part, at)) != SIZE_MAX; at += part.len) count++;
    return count;
}

#define FGX_MOST ((uint64_t)1 << 24)

_Noreturn FGX void fgx_too_large(const char *name) {
    fgx_trap("allocation_too_large", "%s would make more than %" PRIu64 " elements", name, FGX_MOST);
}

FGX fgx_str fgx_repeat(fgx_str text, uint64_t count) {
    if (text.len && count > FGX_MOST / text.len) fgx_too_large("str_repeat");
    char *at;
    fgx_str out = fgx_new_text(text.len * count, &at);
    for (uint64_t turn = 0; text.len && turn < count; turn++) memcpy(at + turn * text.len, text.at, text.len);
    return out;
}

FGX fgx_str fgx_reverse(fgx_str text) {
    char *out;
    fgx_str back = fgx_new_text(text.len, &out);
    for (size_t at = 0; at < text.len;) {
        size_t len = fgx_char_len(text.at + at);
        memcpy(out + text.len - at - len, text.at + at, len);
        at += len;
    }
    return back;
}

FGX fgx_str fgx_pad(fgx_str text, uint64_t width, fgx_str fill, bool left) {
    const char *name = left ? "str_pad_left" : "str_pad_right";
    if (!fill.len || fgx_char_len(fill.at) != fill.len)
        fgx_trap("invalid_fill", "%s pads with one character, not \"%.*s\"", name, (int)fill.len, fill.at);
    if (width > FGX_MOST) fgx_too_large(name);
    uint64_t have = fgx_char_count(text);
    if (have >= width) return keep_str(text);
    fgx_str padding = fgx_repeat(fill, width - have);
    fgx_str out = left ? fgx_join(padding, text) : fgx_join(text, padding);
    drop_str(padding);
    return out;
}

/* Text as a number, or false. */
FGX bool fgx_read_int(fgx_str text, int64_t *out) {
    size_t at = text.len && (text.at[0] == '-' || text.at[0] == '+');
    bool negative = at && text.at[0] == '-';
    int64_t value = 0;
    if (at == text.len) return false;
    for (; at < text.len; at++) {
        int digit = text.at[at] - '0';
        if (digit < 0 || digit > 9 || __builtin_mul_overflow(value, 10, &value) ||
            __builtin_sub_overflow(value, digit, &value)) return false;
    }
    if (!negative && __builtin_sub_overflow(0, value, &value)) return false;
    *out = value;
    return true;
}

FGX bool fgx_read_float(fgx_str text, double *out) {
    size_t at = 0, digits = 0;
    if (at < text.len && (text.at[at] == '-' || text.at[at] == '+')) at++;
    for (; at < text.len && text.at[at] >= '0' && text.at[at] <= '9'; at++) digits++;
    if (at < text.len && text.at[at] == '.')
        for (at++; at < text.len && text.at[at] >= '0' && text.at[at] <= '9'; at++) digits++;
    if (!digits) return false;
    if (at < text.len && (text.at[at] == 'e' || text.at[at] == 'E')) {
        at++;
        if (at < text.len && (text.at[at] == '-' || text.at[at] == '+')) at++;
        size_t start = at;
        while (at < text.len && text.at[at] >= '0' && text.at[at] <= '9') at++;
        if (at == start) return false;
    }
    if (at != text.len) return false;
    char *copy = fgx_take(text.len + 1);
    memcpy(copy, text.at, text.len);
    copy[text.len] = 0;
    *out = strtod(copy, NULL);
    fgx_free(copy);
    return isfinite(*out);
}

FGX bool fgx_is_utf8(const uint8_t *at, size_t len) {
    for (size_t i = 0; i < len;) {
        uint8_t first = at[i];
        size_t more = first < 0x80 ? 0 : first >= 0xc2 && first < 0xe0 ? 1 : (first & 0xf0) == 0xe0 ? 2 : first >= 0xf0 && first < 0xf5 ? 3 : 9;
        if (more == 9 || i + more >= len + (more == 0)) return false;
        for (size_t next = 1; next <= more; next++)
            if ((at[i + next] & 0xc0) != 0x80) return false;
        if ((first == 0xe0 && at[i + 1] < 0xa0) || (first == 0xed && at[i + 1] > 0x9f) ||
            (first == 0xf0 && at[i + 1] < 0x90) || (first == 0xf4 && at[i + 1] > 0x8f)) return false;
        i += more + 1;
    }
    return true;
}

/* Bytes from outside as text, with U+FFFD for what is not UTF-8. */
FGX fgx_str fgx_whole_text(const char *from, size_t len) {
    fgx_buffer out = {0};
    if (!len || fgx_is_utf8((const uint8_t *)from, len)) return fgx_copy_text(from, len);
    for (size_t at = 0; at < len;) {
        const uint8_t *next = (const uint8_t *)from + at;
        uint8_t first = next[0];
        size_t most = first < 0x80 ? 1 : first >= 0xc2 && first < 0xe0 ? 2 : (first & 0xf0) == 0xe0 ? 3 : first >= 0xf0 && first < 0xf5 ? 4 : 0, have = 1;
        /* As much as could start a character is one mistake. */
        for (; have < most && at + have < len; have++) {
            uint8_t low = 0x80, high = 0xbf;
            if (have == 1) {
                if (first == 0xe0) low = 0xa0;
                if (first == 0xed) high = 0x9f;
                if (first == 0xf0) low = 0x90;
                if (first == 0xf4) high = 0x8f;
            }
            if (next[have] < low || next[have] > high) break;
        }
        if (have == most) fgx_put(&out, from + at, have);
        else fgx_put(&out, "\xef\xbf\xbd", 3);
        at += have;
    }
    return fgx_finish(&out);
}

/* ---- Showing values */

FGX void fgx_put_int(fgx_buffer *out, fgx_wide value) {
    char text[48];
    fgx_wide_text(value, text);
    fgx_put_words(out, text);
}

FGX void fgx_put_float(fgx_buffer *out, double value) {
    char text[400];
    fgx_float_text(value, text);
    fgx_put_words(out, text);
}

/* Text and a fraction as a message shows them. */
FGX void fgx_put_quoted(fgx_buffer *out, fgx_str text) {
    fgx_put(out, "\"", 1);
    fgx_put_text(out, text);
    fgx_put(out, "\"", 1);
}

FGX void fgx_put_short_float(fgx_buffer *out, double value) {
    char text[400];
    fgx_short_float(value, text);
    fgx_put_words(out, text);
}

FGX void fgx_put_bool(fgx_buffer *out, bool value) { fgx_put_words(out, value ? "true" : "false"); }

/* A whole number in another base, `-ff` for -255. */
FGX void fgx_put_based(fgx_buffer *out, fgx_wide value, char kind) {
    char digits[140];
    size_t count = 0;
    unsigned base = kind == 'b' ? 2 : kind == 'o' ? 8 : 16;
    unsigned __int128 rest = value < 0 ? -(unsigned __int128)value : (unsigned __int128)value;
    const char *names = kind == 'X' ? "0123456789ABCDEF" : "0123456789abcdef";
    do {
        digits[count++] = names[rest % base];
        rest /= base;
    } while (rest);
    if (value < 0) digits[count++] = '-';
    while (count) fgx_put(out, &digits[--count], 1);
}

/* A fraction with `precision` digits after the point, or by `e`. */
FGX void fgx_put_laid(fgx_buffer *out, double value, int precision, bool scientific) {
    char text[512];
    if (!isfinite(value)) { fgx_put_float(out, value); return; }
    if (!scientific) {
        snprintf(text, sizeof text, "%.*f", precision, value);
        fgx_put_words(out, text);
        return;
    }
    if (precision >= 0) {
        snprintf(text, sizeof text, "%.*e", precision, value);
        char *mark = strchr(text, 'e');
        int power = atoi(mark + 1);
        fgx_put(out, text, (size_t)(mark - text) + 1);
        fgx_put_int(out, power);
        return;
    }
    char digits[40];
    int point = 1, count;
    if (signbit(value)) { fgx_put(out, "-", 1); value = -value; }
    if (value == 0.0) { fgx_put_words(out, "0e0"); return; }
    count = fgx_digits(value, digits, &point);
    fgx_put(out, digits, 1);
    if (count > 1) { fgx_put(out, ".", 1); fgx_put(out, digits + 1, (size_t)count - 1); }
    fgx_put(out, "e", 1);
    fgx_put_int(out, point - 1);
}

/* What was put since `from`, laid out in a width. */
FGX void fgx_lay_out(fgx_buffer *out, size_t from, bool number, const char *fill, char align, bool zero, size_t width) {
    fgx_str shown = {NULL, out->at + sizeof(fgx_chars) + from, out->len - from};
    size_t have = out->at ? fgx_char_count(shown) : 0;
    if (have >= width) return;
    size_t missing = width - have, before = missing;
    bool sign = number && shown.len && shown.at[0] == '-';
    if (zero && number && !align) fill = "0";
    else {
        sign = false;
        if (!align) align = number ? '>' : '<';
        before = align == '<' ? 0 : align == '^' ? missing / 2 : missing;
    }
    size_t unit = strlen(fill), start = from + sign;
    fgx_room(out, missing * unit);
    char *at = out->at + sizeof(fgx_chars);
    memmove(at + start + before * unit, at + start, out->len - start);
    out->len += before * unit;
    for (size_t turn = 0; turn < before; turn++) memcpy(at + start + turn * unit, fill, unit);
    for (size_t turn = before; turn < missing; turn++) fgx_put(out, fill, unit);
}

FGX void fgx_put_json_text(fgx_buffer *out, fgx_str text) {
    fgx_put(out, "\"", 1);
    for (size_t at = 0; at < text.len; at++) {
        char ch = text.at[at], code[8];
        if (ch == '"') fgx_put(out, "\\\"", 2);
        else if (ch == '\\') fgx_put(out, "\\\\", 2);
        else if (ch == '\n') fgx_put(out, "\\n", 2);
        else if (ch == '\r') fgx_put(out, "\\r", 2);
        else if (ch == '\t') fgx_put(out, "\\t", 2);
        else if ((uint8_t)ch < 0x20) { snprintf(code, sizeof code, "\\u%04x", ch); fgx_put(out, code, 6); }
        else fgx_put(out, &ch, 1);
    }
    fgx_put(out, "\"", 1);
}

FGX void fgx_put_json_float(fgx_buffer *out, double value) {
    if (!isfinite(value))
        fgx_trap("json_unwritable", "to_json cannot write %s, which JSON has no number for", value != value ? "NaN" : value > 0 ? "inf" : "-inf");
    fgx_put_float(out, value);
}

/* ---- The console */

FGX void fgx_say(fgx_str text, bool line, bool error) {
    FILE *to = error ? stderr : stdout;
    if (error) fflush(stdout);
    if (text.len) fwrite(text.at, 1, text.len, to);
    if (line) fputc('\n', to);
    if (error || fgx_is_terminal(stdout)) fflush(to);
}

/* The next line without its end, or false when there is none. */
FGX bool fgx_read_line(fgx_str *line) {
    fgx_buffer out = {0};
    int ch, any = 0;
    fflush(stdout);
    while ((ch = getchar()) != EOF) {
        any = 1;
        if (ch == '\n') break;
        char byte = (char)ch;
        fgx_put(&out, &byte, 1);
    }
    if (ch == '\n' && out.len && out.at[sizeof(fgx_chars) + out.len - 1] == '\r') out.len--;
    if (any && !fgx_is_utf8((uint8_t *)out.at + sizeof(fgx_chars), out.len))
        fgx_trap("io_read", "stream did not contain valid UTF-8");
    *line = fgx_finish(&out);
    return any;
}

FGX fgx_str fgx_read_input(void) {
    fgx_buffer out = {0};
    size_t got;
    fflush(stdout);
    while ((got = fread(fgx_room(&out, 65536), 1, 65536, stdin)) > 0) out.len += got;
    if (!fgx_is_utf8((uint8_t *)out.at + sizeof(fgx_chars), out.len))
        fgx_trap("io_read", "stream did not contain valid UTF-8");
    return fgx_finish(&out);
}

/* ---- The clock and chance */

FGX int64_t fgx_now_ms(void) {
#ifdef _WIN32
    FILETIME now;
    GetSystemTimePreciseAsFileTime(&now);
    return (int64_t)(((uint64_t)now.dwHighDateTime << 32 | now.dwLowDateTime) / 10000) - 11644473600000;
#else
    struct timespec now;
    clock_gettime(CLOCK_REALTIME, &now);
    return (int64_t)now.tv_sec * 1000 + now.tv_nsec / 1000000;
#endif
}

FGX int64_t fgx_monotonic_ns(void) {
#ifdef _WIN32
    static LARGE_INTEGER first, rate;
    LARGE_INTEGER now;
    QueryPerformanceCounter(&now);
    if (!rate.QuadPart) { QueryPerformanceFrequency(&rate); first = now; }
    return (int64_t)((fgx_wide)(now.QuadPart - first.QuadPart) * 1000000000 / rate.QuadPart);
#else
    static struct timespec first;
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    if (!first.tv_sec && !first.tv_nsec) first = now;
    return (int64_t)(now.tv_sec - first.tv_sec) * 1000000000 + (now.tv_nsec - first.tv_nsec);
#endif
}

FGX void fgx_sleep_ms(int64_t ms) {
    if (ms <= 0) return;
    fflush(stdout);
#ifdef _WIN32
    Sleep(ms > 0x7ffffffe ? 0x7ffffffe : (DWORD)ms);
#else
    struct timespec time = {ms / 1000, ms % 1000 * 1000000};
    nanosleep(&time, NULL);
#endif
}

/* splitmix64 from seed 0, so that a run repeats. */
static FGX_UNUSED uint64_t fgx_random = 0;

FGX uint64_t fgx_random_bits(void) {
    uint64_t bits = fgx_random += 0x9e3779b97f4a7c15ull;
    bits = (bits ^ (bits >> 30)) * 0xbf58476d1ce4e5b9ull;
    bits = (bits ^ (bits >> 27)) * 0x94d049bb133111ebull;
    return bits ^ (bits >> 31);
}

FGX int64_t fgx_random_int(int64_t low, int64_t high) {
    if (high <= low)
        fgx_trap("invalid_range", "random_int needs low < high, and %" PRId64 " is not below %" PRId64, low, high);
    uint64_t span = (uint64_t)high - (uint64_t)low, zone = UINT64_MAX - UINT64_MAX % span, bits;
    do bits = fgx_random_bits(); while (bits >= zone);
    return (int64_t)((uint64_t)low + bits % span);
}

FGX double fgx_random_float(void) { return (double)(fgx_random_bits() >> 11) / 9007199254740992.0; }

/* ---- Functions as values */

/* What a closure holds; the count is first, and then how to let go of it. */
typedef struct fgx_held { int64_t owners; void (*drop)(struct fgx_held *); } fgx_held;

FGX_FAST void fgx_keep_held(fgx_held *held) { if (held) held->owners++; }
FGX_FAST void fgx_drop_held(fgx_held *held) { if (held && --held->owners == 0) held->drop(held); }

/* ---- Starting */

/* The words after the program's name, as UTF-8. */
FGX fgx_str *fgx_arguments(int argc, char **argv, size_t *count) {
#ifdef _WIN32
    (void)argv;
    LPWSTR *words = CommandLineToArgvW(GetCommandLineW(), &argc);
    fgx_str *out = fgx_take(sizeof(fgx_str) * (size_t)(argc ? argc : 1));
    for (int at = 1; at < argc; at++) {
        int len = WideCharToMultiByte(CP_UTF8, 0, words[at], -1, NULL, 0, NULL, NULL);
        char *to;
        out[at - 1] = fgx_new_text((size_t)len - 1, &to);
        if (len > 1) {
            char *copy = fgx_take((size_t)len);
            WideCharToMultiByte(CP_UTF8, 0, words[at], -1, copy, len, NULL, NULL);
            memcpy(to, copy, (size_t)len - 1);
            fgx_free(copy);
        }
    }
    LocalFree(words);
#else
    fgx_str *out = fgx_take(sizeof(fgx_str) * (size_t)(argc ? argc : 1));
    for (int at = 1; at < argc; at++) out[at - 1] = fgx_copy_text(argv[at], strlen(argv[at]));
#endif
    *count = argc > 0 ? (size_t)argc - 1 : 0;
    return out;
}

/* An argument as a message shows it: on one line, in ASCII. */
FGX fgx_str fgx_escaped(fgx_str text) {
    fgx_buffer out = {0};
    for (size_t at = 0; at < text.len; at += fgx_char_len(text.at + at)) {
        uint32_t code = fgx_decode(text.at + at);
        char shown[16];
        if (code == '\t') strcpy(shown, "\\t");
        else if (code == '\n') strcpy(shown, "\\n");
        else if (code == '\r') strcpy(shown, "\\r");
        else if (code == '"' || code == '\'' || code == '\\') { shown[0] = '\\'; shown[1] = (char)code; shown[2] = 0; }
        else if (code >= 0x20 && code < 0x7f) { shown[0] = (char)code; shown[1] = 0; }
        else snprintf(shown, sizeof shown, "\\u{%" PRIx32 "}", code);
        fgx_put_words(&out, shown);
    }
    return fgx_finish(&out);
}

_Noreturn FGX void fgx_bad_argument(fgx_str given, const char *about, const char *detail) {
    fgx_str shown = fgx_escaped(given);
    fprintf(stderr, "application_argument_invalid: %s, received '%.*s': %s\n", about, (int)shown.len, shown.at, detail);
    exit(1);
}

FGX bool fgx_argument_bool(fgx_str given, const char *about) {
    if (eq_str(given, FGX_TEXT("true"))) return true;
    if (!eq_str(given, FGX_TEXT("false"))) fgx_bad_argument(given, about, "expected lowercase true or false");
    return false;
}

FGX double fgx_argument_float(fgx_str given, const char *about) {
    double value;
    if (!fgx_read_float(given, &value)) fgx_bad_argument(given, about, "expected a finite decimal float");
    return value;
}

FGX int64_t fgx_argument_int(fgx_str given, const char *about, int64_t low, int64_t high) {
    size_t at = low < 0 && given.len && given.at[0] == '-';
    fgx_wide value = 0;
    bool digits = at < given.len;
    for (size_t next = at; next < given.len; next++) {
        if (given.at[next] < '0' || given.at[next] > '9') { digits = false; break; }
        if (value <= (fgx_wide)UINT64_MAX) value = value * 10 + (given.at[next] - '0');
    }
    if (!digits)
        fgx_bad_argument(given, about, low < 0 ? "expected an optional minus sign followed by decimal digits" : "expected unsigned decimal digits");
    if (at) value = -value;
    if (value < low || value > high) {
        fgx_str shown = fgx_escaped(given);
        fprintf(stderr, "application_argument_out_of_range: %s in %" PRId64 "..%" PRId64 ", received '%.*s'\n", about, low, high, (int)shown.len, shown.at);
        exit(1);
    }
    return (int64_t)value;
}

FGX void fgx_begin(void) {
#ifdef _WIN32
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
    _setmode(_fileno(stderr), _O_BINARY);
    SetConsoleOutputCP(CP_UTF8);
#endif
    fgx_monotonic_ns();
}

FGX int fgx_exit_status(fgx_wide code) {
    if (code >= 0 && code <= 255) return (int)code;
    char text[48];
    fgx_wide_text(code, text);
    fflush(stdout);
    fprintf(stderr, "main returned exit status %s; an exit status is 0 to 255\n", text);
    return 1;
}
