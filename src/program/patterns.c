
/* ---- Text patterns
 *
 * A pattern was made into steps when the program was built, and every way
 * through them is followed at once, so the time taken grows with the text and
 * never explodes. */

enum { FGX_CHAR, FGX_ANY, FGX_CLASS, FGX_START, FGX_END, FGX_EDGE, FGX_SPLIT, FGX_JUMP, FGX_SAVE, FGX_DONE };

typedef struct { uint8_t op; uint32_t a, b; } fgx_step;
/* `kinds` has a bit each for \d \w \s and then for \D \W \S. */
typedef struct { const uint32_t (*ranges)[2]; uint32_t count; uint8_t kinds; bool negated; } fgx_class;
typedef struct { const fgx_step *steps; const fgx_class *classes; uint32_t count, groups; bool fold, lines; } fgx_pattern;

#define FGX_NOWHERE SIZE_MAX
#define FGX_NO_CHAR UINT32_MAX

FGX bool fgx_among(uint32_t code, const uint32_t (*ranges)[2], size_t count) {
    size_t low = 0;
    while (low < count) {
        size_t middle = low + (count - low) / 2;
        if (code > ranges[middle][1]) low = middle + 1;
        else if (code < ranges[middle][0]) count = middle;
        else return true;
    }
    return false;
}

FGX bool fgx_is_word(uint32_t code) {
    return code != FGX_NO_CHAR && (code == '_' || fgx_among(code, fgx_letters, sizeof fgx_letters / sizeof *fgx_letters));
}

FGX uint32_t fgx_cased_as(uint32_t code, const uint32_t (*pairs)[2], size_t count) {
    size_t low = 0, high = count;
    while (low < high) {
        size_t middle = low + (high - low) / 2;
        if (pairs[middle][0] < code) low = middle + 1;
        else high = middle;
    }
    return low < count && pairs[low][0] == code ? pairs[low][1] : code;
}
#define FGX_LOWER(code) fgx_cased_as(code, fgx_to_lower, sizeof fgx_to_lower / sizeof *fgx_to_lower)
#define FGX_UPPER(code) fgx_cased_as(code, fgx_to_upper, sizeof fgx_to_upper / sizeof *fgx_to_upper)

FGX bool fgx_class_has(const fgx_class *class, uint32_t code) {
    for (uint32_t at = 0; at < class->count; at++)
        if (code >= class->ranges[at][0] && code <= class->ranges[at][1]) return true;
    if (!class->kinds) return false;
    bool digit = code >= '0' && code <= '9', word = (class->kinds & 18) && fgx_is_word(code), space = fgx_is_space(code);
    return (class->kinds & 1 && digit) || (class->kinds & 2 && word) || (class->kinds & 4 && space) ||
           (class->kinds & 8 && !digit) || (class->kinds & 16 && !word) || (class->kinds & 32 && !space);
}

/* The steps waiting for the next character, the preferred first, each once,
 * and where the groups began and ended on the way to each. */
typedef struct { uint32_t *steps; size_t *saved; bool *seen; size_t count; } fgx_threads;

typedef struct { const fgx_pattern *pattern; size_t slots; fgx_threads now, next; uint32_t *stack; size_t *kept; } fgx_matcher;

FGX void fgx_begin_match(fgx_matcher *in, const fgx_pattern *pattern) {
    in->pattern = pattern;
    in->slots = pattern->groups * 2;
    fgx_threads *both[] = {&in->now, &in->next};
    for (int at = 0; at < 2; at++) {
        both[at]->steps = fgx_take(pattern->count * sizeof(uint32_t));
        both[at]->saved = fgx_take(pattern->count * in->slots * sizeof(size_t));
        both[at]->seen = fgx_take(pattern->count);
    }
    in->stack = fgx_take((pattern->count * 2 + 2) * sizeof(uint32_t));
    in->kept = fgx_take((pattern->count * 2 + 2) * in->slots * sizeof(size_t));
}

FGX void fgx_end_match(fgx_matcher *in) {
    fgx_threads *both[] = {&in->now, &in->next};
    for (int at = 0; at < 2; at++) { fgx_free(both[at]->steps); fgx_free(both[at]->saved); fgx_free(both[at]->seen); }
    fgx_free(in->stack);
    fgx_free(in->kept);
}

/* Add a step to the list, through every step that reads no character. */
FGX void fgx_follow(fgx_matcher *in, fgx_threads *threads, uint32_t from, size_t at, uint32_t before, uint32_t here, const size_t *saved) {
    size_t depth = 1, slots = in->slots;
    in->stack[0] = from;
    memcpy(in->kept, saved, slots * sizeof(size_t));
    while (depth) {
        uint32_t step = in->stack[--depth];
        size_t *kept = in->kept + depth * slots;
        if (threads->seen[step]) continue;
        threads->seen[step] = true;
        const fgx_step *what = &in->pattern->steps[step];
        bool on = false;
        switch (what->op) {
            case FGX_JUMP: in->stack[depth++] = what->a; break;
            case FGX_SPLIT:
                memcpy(kept + slots, kept, slots * sizeof(size_t));
                in->stack[depth++] = what->b;
                in->stack[depth++] = what->a;
                break;
            case FGX_SAVE: kept[what->a] = at; on = true; break;
            case FGX_START: on = before == FGX_NO_CHAR || (in->pattern->lines && before == '\n'); break;
            case FGX_END: on = here == FGX_NO_CHAR || (in->pattern->lines && here == '\n'); break;
            case FGX_EDGE: on = (fgx_is_word(before) != fgx_is_word(here)) == (what->a != 0); break;
            default:
                threads->steps[threads->count] = step;
                memcpy(threads->saved + threads->count++ * slots, kept, slots * sizeof(size_t));
        }
        if (on) in->stack[depth++] = step + 1;
    }
}

/* The first match at or after `from`: where the whole and each group start
 * and end, in `spans`. */
FGX bool fgx_find_match(fgx_matcher *in, fgx_str text, size_t from, size_t *spans) {
    const fgx_pattern *pattern = in->pattern;
    size_t slots = in->slots, at = from;
    bool found = false;
    uint32_t before = FGX_NO_CHAR;
    if (from) {
        size_t last = from - 1;
        while (last && ((uint8_t)text.at[last] & 0xc0) == 0x80) last--;
        before = fgx_decode(text.at + last);
    }
    size_t *none = fgx_take(slots * sizeof(size_t));
    for (size_t slot = 0; slot < slots; slot++) none[slot] = FGX_NOWHERE;
    in->now.count = 0;
    memset(in->now.seen, 0, pattern->count);
    for (;;) {
        uint32_t here = at < text.len ? fgx_decode(text.at + at) : FGX_NO_CHAR;
        size_t after = at < text.len ? at + fgx_char_len(text.at + at) : at;
        uint32_t then = after < text.len ? fgx_decode(text.at + after) : FGX_NO_CHAR;
        if (!found) fgx_follow(in, &in->now, 0, at, before, here, none);
        if (!in->now.count && found) break;
        in->next.count = 0;
        memset(in->next.seen, 0, pattern->count);
        uint32_t small = pattern->fold && here != FGX_NO_CHAR ? FGX_LOWER(here) : here;
        for (size_t thread = 0; thread < in->now.count; thread++) {
            uint32_t step = in->now.steps[thread];
            const fgx_step *what = &pattern->steps[step];
            const size_t *saved = in->now.saved + thread * slots;
            bool on = false;
            if (what->op == FGX_DONE) {
                /* What follows in the list was a later choice. */
                memcpy(spans, saved, slots * sizeof(size_t));
                found = true;
                break;
            }
            if (here == FGX_NO_CHAR) continue;
            if (what->op == FGX_CHAR) on = what->a == small;
            else if (what->op == FGX_ANY) on = here != '\n';
            else if (what->op == FGX_CLASS) {
                const fgx_class *class = &pattern->classes[what->a];
                bool has = fgx_class_has(class, here) || (pattern->fold && (fgx_class_has(class, small) || fgx_class_has(class, FGX_UPPER(here))));
                on = has != class->negated;
            }
            if (on) fgx_follow(in, &in->next, step + 1, after, here, then, saved);
        }
        if (here == FGX_NO_CHAR) break;
        before = here;
        at = after;
        fgx_threads swapped = in->now;
        in->now = in->next;
        in->next = swapped;
    }
    fgx_free(none);
    for (size_t slot = 0; found && slot < slots; slot += 2)
        if (spans[slot] == FGX_NOWHERE || spans[slot + 1] == FGX_NOWHERE) spans[slot] = spans[slot + 1] = FGX_NOWHERE;
    return found;
}

FGX fgx_str fgx_span(fgx_str text, const size_t *span) {
    return span[0] == FGX_NOWHERE ? FGX_TEXT("") : fgx_part(text, span[0], span[1] - span[0]);
}

/* Where to look on after a match: an empty one moves on by a character, or
 * it would be found again for ever. */
FGX size_t fgx_past(fgx_str text, const size_t *span) {
    if (span[1] > span[0]) return span[1];
    return span[1] + (span[1] < text.len ? fgx_char_len(text.at + span[1]) : 1);
}

FGX bool fgx_matches(fgx_str text, const fgx_pattern *pattern, size_t *spans) {
    fgx_matcher in;
    fgx_begin_match(&in, pattern);
    bool found = fgx_find_match(&in, text, 0, spans);
    fgx_end_match(&in);
    return found;
}

/* In `with`, `$1` is a group, `$0` the whole match, and `$$` a dollar sign. */
FGX fgx_str fgx_match_replace(fgx_str text, const fgx_pattern *pattern, fgx_str with) {
    fgx_matcher in;
    fgx_buffer out = {0};
    size_t *spans = fgx_take(pattern->groups * 2 * sizeof(size_t)), from = 0;
    fgx_begin_match(&in, pattern);
    for (size_t look = 0; look <= text.len && fgx_find_match(&in, text, look, spans); look = fgx_past(text, spans)) {
        fgx_put(&out, text.at + from, spans[0] - from);
        for (size_t at = 0; at < with.len; at++) {
            char ch = with.at[at], next = at + 1 < with.len ? with.at[at + 1] : 0;
            if (ch == '$' && next == '$') { fgx_put(&out, "$", 1); at++; }
            else if (ch == '$' && next >= '0' && next <= '9') {
                size_t group = (size_t)(next - '0');
                at++;
                if (group < pattern->groups && spans[group * 2] != FGX_NOWHERE)
                    fgx_put(&out, text.at + spans[group * 2], spans[group * 2 + 1] - spans[group * 2]);
            } else fgx_put(&out, &ch, 1);
        }
        from = spans[1];
    }
    fgx_put(&out, text.at + from, text.len - from);
    fgx_end_match(&in);
    fgx_free(spans);
    return fgx_finish(&out);
}
