
/* ---- Reading JSON
 *
 * Text becomes a tree, and the program's types are read out of the tree by
 * the functions made for them, `read_T`. What does not fit is told as
 * `fgx run` tells it, with the place it is at. */

enum { FGX_NULL, FGX_TRUTH, FGX_WHOLE, FGX_LARGE, FGX_FRACTION, FGX_WORDS, FGX_LIST, FGX_OBJECT };

typedef struct fgx_json {
    uint8_t kind;
    size_t count;
    union {
        bool yes;
        int64_t whole;
        uint64_t large;
        double fraction;
        fgx_str text;
        struct fgx_json *items;
        struct fgx_member *members;
    } u;
} fgx_json;

typedef struct fgx_member { fgx_str key; fgx_json value; } fgx_member;

typedef struct { const char *at; size_t len, pos, depth, values; fgx_str why; } fgx_reader;

FGX void fgx_forget(fgx_json *value) {
    if (value->kind == FGX_WORDS) drop_str(value->u.text);
    if (value->kind == FGX_LIST) {
        for (size_t at = 0; at < value->count; at++) fgx_forget(&value->u.items[at]);
        fgx_free(value->u.items);
    }
    if (value->kind == FGX_OBJECT) {
        for (size_t at = 0; at < value->count; at++) {
            drop_str(value->u.members[at].key);
            fgx_forget(&value->u.members[at].value);
        }
        fgx_free(value->u.members);
    }
    value->kind = FGX_NULL;
}

/* Text in quotes, escaped as a message shows it. */
FGX void fgx_put_shown_text(fgx_buffer *out, fgx_str text) {
    fgx_put(out, "\"", 1);
    for (size_t at = 0; at < text.len; at++) {
        char ch = text.at[at], code[8];
        switch (ch) {
            case '"': fgx_put(out, "\\\"", 2); break;
            case '\\': fgx_put(out, "\\\\", 2); break;
            case '\n': fgx_put(out, "\\n", 2); break;
            case '\r': fgx_put(out, "\\r", 2); break;
            case '\t': fgx_put(out, "\\t", 2); break;
            case '\b': fgx_put(out, "\\b", 2); break;
            case '\f': fgx_put(out, "\\f", 2); break;
            default:
                if ((uint8_t)ch < 0x20) { snprintf(code, sizeof code, "\\u%04x", ch); fgx_put(out, code, 6); }
                else fgx_put(out, &ch, 1);
        }
    }
    fgx_put(out, "\"", 1);
}

/* Say what is wrong where the reader is; gives false. */
FGX bool fgx_not_json(fgx_reader *in, const char *why) {
    if (!in->why.at) in->why = fgx_copy_text(why, strlen(why));
    return false;
}

FGX bool fgx_not_json_at(fgx_reader *in, const char *start, const char *text, size_t len, const char *end) {
    fgx_buffer out = {0};
    fgx_put_words(&out, start);
    fgx_put(&out, text, len);
    fgx_put_words(&out, end);
    in->why = fgx_finish(&out);
    return false;
}

FGX_FAST int fgx_peek(fgx_reader *in) { return in->pos < in->len ? (uint8_t)in->at[in->pos] : -1; }
FGX_FAST int fgx_next(fgx_reader *in) { return in->pos < in->len ? (uint8_t)in->at[in->pos++] : -1; }
FGX_FAST bool fgx_consume(fgx_reader *in, char wanted) {
    if (fgx_peek(in) != wanted) return false;
    in->pos++;
    return true;
}
FGX_FAST void fgx_skip_blank(fgx_reader *in) {
    int ch;
    while ((ch = fgx_peek(in)) == ' ' || ch == '\n' || ch == '\r' || ch == '\t') in->pos++;
}
FGX bool fgx_expect(fgx_reader *in, char wanted) {
    char why[] = "expected ' '";
    if (fgx_consume(in, wanted)) return true;
    why[10] = wanted;
    return fgx_not_json(in, why);
}

FGX bool fgx_hex_quad(fgx_reader *in, uint32_t *code) {
    *code = 0;
    for (int turn = 0; turn < 4; turn++) {
        int ch = fgx_next(in);
        int digit = ch >= '0' && ch <= '9' ? ch - '0' : ch >= 'a' && ch <= 'f' ? ch - 'a' + 10 : ch >= 'A' && ch <= 'F' ? ch - 'A' + 10 : -1;
        if (digit < 0) return fgx_not_json(in, "invalid unicode escape");
        *code = *code << 4 | (uint32_t)digit;
    }
    return true;
}

FGX bool fgx_json_escape(fgx_reader *in, fgx_buffer *out) {
    static const char from[] = "\"\\/bfnrt", to[] = "\"\\/\b\f\n\r\t";
    int ch = fgx_next(in);
    if (ch < 0) return fgx_not_json(in, "unterminated escape");
    if (ch == 'u') {
        uint32_t code, second;
        char bytes[4];
        if (!fgx_hex_quad(in, &code)) return false;
        if (code >= 0xd800 && code <= 0xdbff) {
            if (fgx_next(in) != '\\' || fgx_next(in) != 'u')
                return fgx_not_json(in, "high surrogate is not followed by a low surrogate");
            if (!fgx_hex_quad(in, &second)) return false;
            if (second < 0xdc00 || second > 0xdfff)
                return fgx_not_json(in, "high surrogate is not followed by a low surrogate");
            code = 0x10000 + ((code - 0xd800) << 10 | (second - 0xdc00));
        } else if (code >= 0xdc00 && code <= 0xdfff) {
            return fgx_not_json(in, "low surrogate has no preceding high surrogate");
        }
        fgx_put(out, bytes, fgx_encode(code, bytes));
        return true;
    }
    const char *known = ch ? strchr(from, ch) : NULL;
    if (!known) return fgx_not_json(in, "unsupported escape sequence");
    fgx_put(out, &to[known - from], 1);
    return true;
}

FGX bool fgx_json_text(fgx_reader *in, fgx_str *text) {
    fgx_buffer out = {0};
    if (!fgx_expect(in, '"')) return false;
    for (;;) {
        size_t start = in->pos;
        int ch;
        while ((ch = fgx_peek(in)) >= 0 && ch != '"' && ch != '\\') {
            if (ch < 0x20) { fgx_free(out.at); return fgx_not_json(in, "unescaped control in string"); }
            in->pos++;
        }
        fgx_put(&out, in->at + start, in->pos - start);
        ch = fgx_next(in);
        if (ch == '"') { *text = fgx_finish(&out); return true; }
        if (ch < 0) { fgx_free(out.at); return fgx_not_json(in, "unterminated string"); }
        if (!fgx_json_escape(in, &out)) { fgx_free(out.at); return false; }
    }
}

FGX_FAST bool fgx_at_digit(fgx_reader *in) { int ch = fgx_peek(in); return ch >= '0' && ch <= '9'; }

FGX bool fgx_json_number(fgx_reader *in, fgx_json *value) {
    size_t start = in->pos;
    bool fraction = false;
    fgx_consume(in, '-');
    if (fgx_peek(in) == '0') {
        in->pos++;
        if (fgx_at_digit(in)) return fgx_not_json(in, "leading zero in number");
    } else if (fgx_at_digit(in)) {
        while (fgx_at_digit(in)) in->pos++;
    } else {
        return fgx_not_json(in, "number requires an integer part");
    }
    if (fgx_consume(in, '.')) {
        fraction = true;
        if (!fgx_at_digit(in)) return fgx_not_json(in, "fraction requires a digit");
        while (fgx_at_digit(in)) in->pos++;
    }
    if (fgx_peek(in) == 'e' || fgx_peek(in) == 'E') {
        fraction = true;
        in->pos++;
        if (!fgx_consume(in, '+')) fgx_consume(in, '-');
        if (!fgx_at_digit(in)) return fgx_not_json(in, "exponent requires a digit");
        while (fgx_at_digit(in)) in->pos++;
    }
    fgx_str text = {NULL, in->at + start, in->pos - start};
    if (fraction) {
        value->kind = FGX_FRACTION;
        if (fgx_read_float(text, &value->u.fraction)) return true;
        return fgx_not_json_at(in, "non-finite float '", text.at, text.len, "'");
    }
    value->kind = FGX_WHOLE;
    if (fgx_read_int(text, &value->u.whole)) return true;
    uint64_t large = 0;
    bool fits = text.at[0] != '-';
    for (size_t at = 0; fits && at < text.len; at++)
        fits = !__builtin_mul_overflow(large, 10, &large) && !__builtin_add_overflow(large, (uint64_t)(text.at[at] - '0'), &large);
    value->kind = FGX_LARGE;
    value->u.large = large;
    return fits || fgx_not_json_at(in, "invalid integer '", text.at, text.len, "'");
}

/* The names an object has so far, by their hashes: a name given twice is
 * found when it is read. */
typedef struct { uint32_t *slots; size_t size; } fgx_names;

FGX bool fgx_is_named(fgx_names *names, const fgx_json *object, fgx_str key) {
    if (object->count < 8) {
        for (size_t at = 0; at < object->count; at++)
            if (eq_str(object->u.members[at].key, key)) return true;
        return false;
    }
    if (object->count * 2 >= names->size) {
        fgx_free(names->slots);
        names->size = object->count * 4;
        size_t size = 32;
        while (size < names->size) size *= 2;
        names->size = size;
        names->slots = fgx_take(size * sizeof(uint32_t));
        memset(names->slots, 0, size * sizeof(uint32_t));
        for (size_t at = 0; at < object->count; at++) {
            size_t slot = hash_str(object->u.members[at].key) & (size - 1);
            while (names->slots[slot]) slot = (slot + 1) & (size - 1);
            names->slots[slot] = (uint32_t)at + 1;
        }
    }
    size_t slot = hash_str(key) & (names->size - 1);
    for (; names->slots[slot]; slot = (slot + 1) & (names->size - 1))
        if (eq_str(object->u.members[names->slots[slot] - 1].key, key)) return true;
    names->slots[slot] = (uint32_t)object->count + 1;
    return false;
}

FGX int fgx_by_name(const void *a, const void *b) {
    return fgx_text_order(((const fgx_member *)a)->key, ((const fgx_member *)b)->key);
}

FGX bool fgx_json_value(fgx_reader *in, fgx_json *value);

FGX bool fgx_json_list(fgx_reader *in, fgx_json *value) {
    size_t room = 0;
    value->kind = FGX_LIST;
    fgx_skip_blank(in);
    if (fgx_consume(in, ']')) return true;
    for (;;) {
        if (value->count == room) {
            room = room ? room * 2 : 4;
            value->u.items = fgx_grow(value->u.items, room * sizeof(fgx_json));
        }
        fgx_json *item = &value->u.items[value->count++];
        memset(item, 0, sizeof *item);
        if (!fgx_json_value(in, item)) return false;
        fgx_skip_blank(in);
        if (fgx_consume(in, ']')) return true;
        if (!fgx_expect(in, ',')) return false;
        fgx_skip_blank(in);
        if (fgx_peek(in) == ']') return fgx_not_json(in, "trailing comma in array");
    }
}

FGX bool fgx_json_members(fgx_reader *in, fgx_json *value, fgx_names *names) {
    size_t room = 0;
    value->kind = FGX_OBJECT;
    fgx_skip_blank(in);
    if (fgx_consume(in, '}')) return true;
    for (;;) {
        fgx_member member = {0};
        if (!fgx_json_text(in, &member.key)) return false;
        fgx_skip_blank(in);
        if (!fgx_expect(in, ':') || !fgx_json_value(in, &member.value)) {
            drop_str(member.key);
            fgx_forget(&member.value);
            return false;
        }
        if (fgx_is_named(names, value, member.key)) {
            fgx_buffer why = {0};
            fgx_put_words(&why, "duplicate object key ");
            fgx_put_shown_text(&why, member.key);
            in->why = fgx_finish(&why);
            drop_str(member.key);
            fgx_forget(&member.value);
            return false;
        }
        if (value->count == room) {
            room = room ? room * 2 : 4;
            value->u.members = fgx_grow(value->u.members, room * sizeof(fgx_member));
        }
        value->u.members[value->count++] = member;
        fgx_skip_blank(in);
        if (fgx_consume(in, '}')) break;
        if (!fgx_expect(in, ',')) return false;
        fgx_skip_blank(in);
        if (fgx_peek(in) == '}') return fgx_not_json(in, "trailing comma in object");
    }
    /* In order of name, as a run has them. */
    qsort(value->u.members, value->count, sizeof(fgx_member), fgx_by_name);
    return true;
}

FGX bool fgx_json_value(fgx_reader *in, fgx_json *value) {
    fgx_skip_blank(in);
    if (++in->values > FGX_JSON_VALUES)
        return fgx_not_json(in, "JSON contains more than " FGX_WORD(FGX_JSON_VALUES) " values");
    int ch = fgx_peek(in);
    const char *word = ch == 'n' ? "null" : ch == 't' ? "true" : ch == 'f' ? "false" : NULL;
    if (word) {
        size_t len = strlen(word);
        if (in->len - in->pos < len || memcmp(in->at + in->pos, word, len)) return fgx_not_json(in, "invalid literal");
        in->pos += len;
        value->kind = ch == 'n' ? FGX_NULL : FGX_TRUTH;
        value->u.yes = ch == 't';
        return true;
    }
    if (ch == '"') {
        if (!fgx_json_text(in, &value->u.text)) return false;
        value->kind = FGX_WORDS;
        return true;
    }
    if (ch == '[' || ch == '{') {
        in->pos++;
        if (++in->depth > FGX_JSON_DEPTH)
            return fgx_not_json(in, "JSON nesting exceeds " FGX_WORD(FGX_JSON_DEPTH) " containers");
        fgx_names names = {0};
        bool read = ch == '[' ? fgx_json_list(in, value) : fgx_json_members(in, value, &names);
        fgx_free(names.slots);
        in->depth--;
        return read;
    }
    if (ch == '-' || (ch >= '0' && ch <= '9')) return fgx_json_number(in, value);
    return fgx_not_json(in, "expected json value");
}

/* Text as a tree, or why it is none, by line and column. */
FGX bool fgx_read_json(fgx_str text, fgx_json *value, fgx_str *why) {
    fgx_reader in = {text.at, text.len, 0, 0, 0, {0}};
    memset(value, 0, sizeof *value);
    if (fgx_json_value(&in, value)) {
        fgx_skip_blank(&in);
        if (in.pos == in.len) return true;
        fgx_not_json(&in, "more follows the value");
    }
    fgx_forget(value);
    uint64_t line = 1, column = 1;
    for (size_t at = 0; at < in.pos; at++) {
        if (text.at[at] == '\n') { line++; column = 1; }
        else column += ((uint8_t)text.at[at] & 0xc0) != 0x80;
    }
    fgx_buffer out = {0};
    fgx_put_words(&out, "not JSON: ");
    fgx_put_text(&out, in.why);
    fgx_put_words(&out, ", at line ");
    fgx_put_int(&out, line);
    fgx_put_words(&out, ", column ");
    fgx_put_int(&out, column);
    drop_str(in.why);
    *why = fgx_finish(&out);
    return false;
}

FGX const fgx_json *fgx_member_of(const fgx_json *object, const char *name, size_t len) {
    fgx_str wanted = {NULL, name, len};
    size_t low = 0, high = object->count;
    while (low < high) {
        size_t middle = low + (high - low) / 2;
        int order = fgx_text_order(object->u.members[middle].key, wanted);
        if (!order) return &object->u.members[middle].value;
        if (order < 0) low = middle + 1;
        else high = middle;
    }
    return NULL;
}

/* Where in the tree a value is: a field, an item, or a map's key. */
typedef struct fgx_way { const struct fgx_way *from; const char *field; const fgx_str *key; uint64_t index; } fgx_way;

FGX void fgx_put_way(fgx_buffer *out, const fgx_way *way) {
    if (!way) return;
    fgx_put_way(out, way->from);
    if (way->field) {
        if (out->len) fgx_put(out, ".", 1);
        fgx_put_words(out, way->field);
        return;
    }
    fgx_put(out, "[", 1);
    if (way->key) fgx_put_shown_text(out, *way->key);
    else fgx_put_int(out, way->index);
    fgx_put(out, "]", 1);
}

FGX void fgx_put_found(fgx_buffer *out, const fgx_json *value) {
    switch (value->kind) {
        case FGX_NULL: fgx_put_words(out, "null"); break;
        case FGX_TRUTH: fgx_put_bool(out, value->u.yes); break;
        case FGX_WHOLE: fgx_put_int(out, value->u.whole); break;
        case FGX_LARGE: fgx_put_int(out, value->u.large); break;
        case FGX_FRACTION: fgx_put_float(out, value->u.fraction); break;
        case FGX_WORDS: {
            size_t end = 0;
            for (int turn = 0; turn < 24 && end < value->u.text.len; turn++) end += fgx_char_len(value->u.text.at + end);
            fgx_buffer start = {0};
            fgx_put(&start, value->u.text.at, end);
            if (end < value->u.text.len) fgx_put_words(&start, "\xe2\x80\xa6");
            fgx_str shown = fgx_finish(&start);
            fgx_put_shown_text(out, shown);
            drop_str(shown);
            break;
        }
        case FGX_LIST: fgx_put_words(out, "a list"); break;
        default: fgx_put_words(out, "an object");
    }
}

/* `cities[0].latitude: expected a number, found "1"`; gives false. */
FGX bool fgx_unlike(const fgx_way *way, const char *wanted, const fgx_json *found, fgx_str *why) {
    fgx_buffer out = {0};
    fgx_put_way(&out, way);
    if (!out.len) fgx_put_words(&out, "the value");
    fgx_put_words(&out, ": expected ");
    fgx_put_words(&out, wanted);
    fgx_put_words(&out, ", found ");
    fgx_put_found(&out, found);
    *why = fgx_finish(&out);
    return false;
}

FGX bool fgx_uncounted(const fgx_way *way, uint64_t wanted, uint64_t found, fgx_str *why) {
    fgx_buffer out = {0};
    fgx_put_way(&out, way);
    if (!out.len) fgx_put_words(&out, "the value");
    fgx_put_words(&out, ": expected ");
    fgx_put_int(&out, wanted);
    fgx_put_words(&out, " items, found ");
    fgx_put_int(&out, found);
    *why = fgx_finish(&out);
    return false;
}

FGX bool fgx_absent(const fgx_way *way, fgx_str *why) {
    fgx_buffer out = {0};
    fgx_put_way(&out, way);
    fgx_put_words(&out, ": missing");
    *why = fgx_finish(&out);
    return false;
}

FGX bool fgx_json_whole(const fgx_json *from, fgx_wide low, fgx_wide high, const char *name, fgx_wide *to, const fgx_way *way, fgx_str *why) {
    char wanted[48];
    if (from->kind != FGX_WHOLE && from->kind != FGX_LARGE) {
        snprintf(wanted, sizeof wanted, "a whole number (%s)", name);
        return fgx_unlike(way, wanted, from, why);
    }
    *to = from->kind == FGX_WHOLE ? (fgx_wide)from->u.whole : (fgx_wide)from->u.large;
    if (*to >= low && *to <= high) return true;
    snprintf(wanted, sizeof wanted, "a number %s can hold", name);
    return fgx_unlike(way, wanted, from, why);
}

FGX bool fgx_json_fraction(const fgx_json *from, double *to, const fgx_way *way, fgx_str *why) {
    if (from->kind == FGX_WHOLE) *to = (double)from->u.whole;
    else if (from->kind == FGX_LARGE) *to = (double)from->u.large;
    else if (from->kind == FGX_FRACTION) *to = from->u.fraction;
    else return fgx_unlike(way, "a number", from, why);
    return true;
}

FGX void fgx_put_json(fgx_buffer *out, const fgx_json *value) {
    switch (value->kind) {
        case FGX_WORDS: fgx_put_shown_text(out, value->u.text); break;
        case FGX_LIST:
            fgx_put(out, "[", 1);
            for (size_t at = 0; at < value->count; at++) {
                if (at) fgx_put(out, ",", 1);
                fgx_put_json(out, &value->u.items[at]);
            }
            fgx_put(out, "]", 1);
            break;
        case FGX_OBJECT:
            fgx_put(out, "{", 1);
            for (size_t at = 0; at < value->count; at++) {
                if (at) fgx_put(out, ",", 1);
                fgx_put_shown_text(out, value->u.members[at].key);
                fgx_put(out, ":", 1);
                fgx_put_json(out, &value->u.members[at].value);
            }
            fgx_put(out, "}", 1);
            break;
        default: fgx_put_found(out, value);
    }
}

/* What a path names in a tree, `user.roles[0]`, or NULL. */
FGX const fgx_json *fgx_json_at(const fgx_json *at, fgx_str path) {
    size_t pos = 0;
    while (pos < path.len && at) {
        if (path.at[pos] == '[') {
            size_t end = ++pos;
            while (end < path.len && path.at[end] != ']') end++;
            if (end == path.len) return NULL;
            size_t start = pos, stop = end;
            while (start < stop && path.at[start] == '"') start++;
            while (stop > start && path.at[stop - 1] == '"') stop--;
            if (at->kind == FGX_LIST) {
                uint64_t index = 0;
                size_t digit = start + (start < stop && path.at[start] == '+');
                if (digit == stop) return NULL;
                for (; digit < stop; digit++) {
                    if (path.at[digit] < '0' || path.at[digit] > '9' || __builtin_mul_overflow(index, 10, &index) ||
                        __builtin_add_overflow(index, (uint64_t)(path.at[digit] - '0'), &index)) return NULL;
                }
                at = index < at->count ? &at->u.items[index] : NULL;
            } else if (at->kind == FGX_OBJECT) {
                at = fgx_member_of(at, path.at + start, stop - start);
            } else {
                return NULL;
            }
            pos = end + 1;
        } else {
            if (path.at[pos] == '.') pos++;
            size_t end = pos;
            while (end < path.len && path.at[end] != '.' && path.at[end] != '[') end++;
            if (at->kind != FGX_OBJECT) return NULL;
            at = fgx_member_of(at, path.at + pos, end - pos);
            pos = end;
        }
    }
    return at;
}

FGX bool fgx_json_get(fgx_str text, fgx_str path, fgx_str *found) {
    fgx_json tree;
    fgx_str why;
    if (!fgx_read_json(text, &tree, &why)) { drop_str(why); return false; }
    const fgx_json *at = fgx_json_at(&tree, path);
    if (at && at->kind == FGX_WORDS) {
        *found = keep_str(at->u.text);
    } else if (at) {
        fgx_buffer out = {0};
        fgx_put_json(&out, at);
        *found = fgx_finish(&out);
    }
    fgx_forget(&tree);
    return at != NULL;
}
