
/* ---- Web services
 *
 * Asked with the system's curl, which has the certificates and the proxy
 * settings the machine is set up with. The request goes in on its standard
 * input, so a secret in a header is in no list of processes. */

typedef struct { fgx_str scheme, host; int port; } fgx_address;

FGX fgx_str fgx_small(fgx_str text) {
    char *at;
    fgx_str out = fgx_new_text(text.len, &at);
    for (size_t next = 0; next < text.len; next++) {
        char ch = text.at[next];
        at[next] = ch >= 'A' && ch <= 'Z' ? (char)(ch + 32) : ch;
    }
    return out;
}

FGX bool fgx_is_control(uint32_t code) { return code < 0x20 || (code >= 0x7f && code < 0xa0); }

FGX void fgx_drop_address(fgx_address *address) { drop_str(address->scheme); drop_str(address->host); }

FGX bool fgx_bad_address(fgx_str url, const char *what, fgx_address *address, fgx_str *why) {
    fgx_buffer out = {0};
    fgx_put_words(&out, "'");
    fgx_put_text(&out, url);
    fgx_put_words(&out, "' is not a web address: ");
    fgx_put_words(&out, what);
    *why = fgx_finish(&out);
    fgx_drop_address(address);
    return false;
}

/* The parts of an address that decide whether it may be asked. */
FGX bool fgx_read_address(fgx_str url, fgx_address *address, fgx_str *why) {
    memset(address, 0, sizeof *address);
    for (size_t at = 0; at < url.len; at += fgx_char_len(url.at + at)) {
        uint32_t code = fgx_decode(url.at + at);
        if (fgx_is_space(code) || fgx_is_control(code))
            return fgx_bad_address(url, "it has a space or a control character in it", address, why);
    }
    size_t colon = fgx_find(url, FGX_TEXT("://"), 0);
    if (colon != SIZE_MAX) address->scheme = fgx_small((fgx_str){NULL, url.at, colon});
    bool secure = eq_str(address->scheme, FGX_TEXT("https"));
    if (!secure && !eq_str(address->scheme, FGX_TEXT("http")))
        return fgx_bad_address(url, "it starts with http:// or https://", address, why);
    const char *host = url.at + colon + 3;
    size_t left = url.len - colon - 3, len = 0;
    while (len < left && !strchr("/?#\\", host[len] ? host[len] : 'x')) len++;
    if (memchr(host, '@', len))
        return fgx_bad_address(url, "a name or password goes in a header, not in the address", address, why);
    address->port = secure ? 443 : 80;
    size_t last = len;
    while (last && host[last - 1] != ':') last--;
    if (last && !memchr(host + last, ']', len - last)) {
        size_t at = last + (last < len && host[last] == '+');
        int port = 0;
        bool digits = at < len;
        for (; at < len && digits; at++) {
            digits = host[at] >= '0' && host[at] <= '9';
            port = port * 10 + (host[at] - '0');
            if (port > 65535) digits = false;
        }
        if (!digits) return fgx_bad_address(url, "its port is not a number", address, why);
        address->port = port;
        len = last - 1;
    }
    if (!len) return fgx_bad_address(url, "it names no host", address, why);
    address->host = fgx_small((fgx_str){NULL, host, len});
    return true;
}

FGX void fgx_check_host(const fgx_address *address) {
    fgx_buffer out = {0};
    fgx_put_text(&out, address->host);
    fgx_put_words(&out, ":");
    fgx_put_int(&out, address->port);
    fgx_str with_port = fgx_finish(&out);
    bool may = false;
    for (const fgx_grant *grant = fgx_may_ask; grant->at; grant++) {
        fgx_str allowed = {NULL, grant->at, grant->len};
        may |= eq_str(allowed, address->host) || eq_str(allowed, with_port);
    }
    drop_str(with_port);
    if (!may)
        fgx_trap("net_denied", "this program was not built to reach %.*s; build it with `--allow net:%.*s`", (int)address->host.len, address->host.at, (int)address->host.len, address->host.at);
}

/* The address a redirect leads to, from the page it was on. */
FGX fgx_str fgx_redirected(fgx_str from, fgx_str to) {
    if (fgx_find(to, FGX_TEXT("://"), 0) != SIZE_MAX) return keep_str(to);
    size_t scheme = fgx_find(from, FGX_TEXT("://"), 0), end = scheme + 3;
    fgx_buffer out = {0};
    if (fgx_starts(to, FGX_TEXT("//"))) {
        fgx_put(&out, from.at, scheme + 1);
        fgx_put_text(&out, to);
        return fgx_finish(&out);
    }
    while (end < from.len && from.at[end] != '/' && from.at[end] != '?' && from.at[end] != '#') end++;
    fgx_put(&out, from.at, end);
    if (!to.len || to.at[0] != '/') {
        size_t stop = end;
        while (stop < from.len && from.at[stop] != '?' && from.at[stop] != '#') stop++;
        while (stop > end && from.at[stop - 1] != '/') stop--;
        if (stop > end) fgx_put(&out, from.at + end, stop - end);
        else fgx_put(&out, "/", 1);
    }
    fgx_put_text(&out, to);
    return fgx_finish(&out);
}

/* `name = "value"` for curl's config. */
FGX void fgx_put_setting(fgx_buffer *out, const char *name, fgx_str value, fgx_str more) {
    fgx_put_words(out, name);
    fgx_put_words(out, " = \"");
    for (int part = 0; part < 2; part++) {
        fgx_str text = part ? more : value;
        for (size_t at = 0; at < text.len; at++) {
            char ch = text.at[at];
            const char *escaped = ch == '\\' ? "\\\\" : ch == '"' ? "\\\"" : ch == '\n' ? "\\n" : ch == '\r' ? "\\r" : ch == '\t' ? "\\t" : NULL;
            if (escaped) fgx_put_words(out, escaped);
            else fgx_put(out, &ch, 1);
        }
        if (!part && more.at) fgx_put_words(out, ": ");
    }
    fgx_put_words(out, "\"\n");
}

typedef struct { fgx_str *at; size_t count, room; } fgx_texts;

FGX void fgx_add_text(fgx_texts *list, fgx_str text) {
    if (list->count == list->room) {
        list->room = list->room ? list->room * 2 : 16;
        list->at = fgx_grow(list->at, list->room * sizeof(fgx_str));
    }
    list->at[list->count++] = text;
}

FGX void fgx_drop_texts(fgx_texts *list) {
    for (size_t at = 0; at < list->count; at++) drop_str(list->at[at]);
    fgx_free(list->at);
    memset(list, 0, sizeof *list);
}

/* The last response in curl's output, its headers' names and values in
 * `headers`: a proxy's or a `100 Continue` may come before it. */
FGX const char *fgx_read_response(const char *out, size_t len, int64_t *status, fgx_texts *headers, size_t *body, size_t *size) {
    size_t from = 0;
    for (;;) {
        size_t end = fgx_find((fgx_str){NULL, out, len}, FGX_TEXT("\r\n\r\n"), from);
        if (end == SIZE_MAX) return "the response has no headers";
        fgx_str head = fgx_whole_text(out + from, end - from);
        from = end + 4;
        size_t line = fgx_find(head, FGX_TEXT("\r\n"), 0), first = line == SIZE_MAX ? head.len : line, at = 0;
        while (at < first && head.at[at] != ' ') at++;
        size_t start = at < first ? at + 1 : at, stop = start;
        while (stop < first && head.at[stop] != ' ') stop++;
        if (!fgx_read_int((fgx_str){NULL, head.at + start, stop - start}, status)) {
            drop_str(head);
            return "the response has no status";
        }
        bool interim = (*status >= 100 && *status < 200) || fgx_find((fgx_str){NULL, head.at, first}, FGX_TEXT("Connection established"), 0) != SIZE_MAX;
        if (interim && len - from >= 5 && !memcmp(out + from, "HTTP/", 5)) { drop_str(head); continue; }
        while (line != SIZE_MAX) {
            size_t begin = line + 2, colon = begin;
            line = fgx_find(head, FGX_TEXT("\r\n"), begin);
            size_t finish = line == SIZE_MAX ? head.len : line;
            while (colon < finish && head.at[colon] != ':') colon++;
            if (colon == finish) continue;
            fgx_add_text(headers, fgx_small((fgx_str){NULL, head.at + begin, colon - begin}));
            fgx_str value = fgx_copy_text(head.at + colon + 1, finish - colon - 1);
            fgx_add_text(headers, fgx_trim(value, true, true));
            drop_str(value);
        }
        drop_str(head);
        *body = from;
        *size = len - from;
        return NULL;
    }
}

FGX bool fgx_failed_request(fgx_str method, fgx_str url, fgx_str what, fgx_str *why) {
    fgx_buffer out = {0};
    fgx_put_text(&out, method);
    fgx_put(&out, " ", 1);
    fgx_put_text(&out, url);
    fgx_put(&out, ": ", 2);
    fgx_put_text(&out, what);
    drop_str(what);
    *why = fgx_finish(&out);
    return false;
}

FGX bool fgx_curl(fgx_str method, fgx_str url, const fgx_texts *headers, fgx_str body, fgx_finished *done, fgx_str *why) {
    static const fgx_str words[] = {FGX_CONST_TEXT("curl"), FGX_CONST_TEXT("-q"), FGX_CONST_TEXT("--config"), FGX_CONST_TEXT("-")};
    const fgx_str none = {0};
    fgx_buffer ask = {0};
    fgx_put_words(&ask, "silent\nshow-error\ninclude\ngloboff\npath-as-is\n");
    fgx_put_setting(&ask, "url", url, none);
    fgx_put_words(&ask, "proto = \"=http,https\"\nconnect-timeout = 15\nmax-time = 120\nuser-agent = \"forgentex\"\n");
    /* Without it a long body waits for a server that may not answer. */
    fgx_put_words(&ask, "header = \"Expect:\"\n");
    if (eq_str(method, FGX_TEXT("HEAD"))) fgx_put_words(&ask, "head\n");
    else fgx_put_setting(&ask, "request", method, none);
    for (size_t at = 0; at < headers->count; at += 2)
        if (headers->at[at].at) fgx_put_setting(&ask, "header", headers->at[at], headers->at[at + 1].at ? headers->at[at + 1] : FGX_TEXT(""));
    if (body.len) fgx_put_setting(&ask, "data-raw", body, none);
    bool over;
    fgx_str config = fgx_finish(&ask);
    fgx_fault fault = fgx_exchange(words, 4, config.at, config.len, true, done, &over);
    drop_str(config);
    if (!fault && !over && !done->status) return true;
    fgx_buffer out = {0};
    if (fault) {
        if (fgx_is_missing(fault)) fgx_put_words(&out, "HTTP needs curl, which Windows, macOS, and most Linux systems have; it was not found");
        else fgx_put_fault(&out, fault);
        *why = fgx_finish(&out);
        return false;
    }
    fgx_str said = fgx_finish_text(&done->err), rest = fgx_trim(said, true, true);
    while (fgx_starts(rest, FGX_TEXT("curl: "))) { rest.at += 6; rest.len -= 6; }
    if (over) fgx_put_words(&out, "it gave more than 64 MB");
    else if (rest.len) fgx_put_text(&out, rest);
    else { fgx_put_words(&out, "curl exited with "); fgx_put_int(&out, done->status); }
    drop_str(rest);
    drop_str(said);
    fgx_free(done->out.at);
    *why = fgx_finish(&out);
    return false;
}

FGX bool fgx_is_header(fgx_str name, fgx_str value) {
    for (size_t at = 0; at < name.len; at++) {
        char ch = name.at[at];
        bool letter = (ch >= '0' && ch <= '9') || ((ch | 32) >= 'a' && (ch | 32) <= 'z');
        if (!letter && (!ch || !strchr("!#$%&'*+-.^_`|~", ch))) return false;
    }
    for (size_t at = 0; at < value.len; at += fgx_char_len(value.at + at)) {
        uint32_t code = fgx_decode(value.at + at);
        if (fgx_is_control(code) && code != '\t') return false;
    }
    return name.len > 0;
}

/* One request and its response: `[status, body, name, value, ...]`. A
 * redirect is followed only to a host the program may reach, and leaves the
 * `authorization` and `cookie` headers behind when the host changes. The
 * request's headers are given over to this. */
FGX bool fgx_http(fgx_str method, fgx_str url, fgx_texts headers, fgx_str body, fgx_texts *parts, fgx_str *why) {
    bool answered = false, word = method.len > 0;
    memset(parts, 0, sizeof *parts);
    for (size_t at = 0; at < method.len; at++) word &= method.at[at] >= 'A' && method.at[at] <= 'Z';
    fgx_buffer out = {0};
    if (!word) {
        fgx_put_words(&out, "'");
        fgx_put_text(&out, method);
        fgx_put_words(&out, "' is not a request method; it is a word in capitals, such as GET");
        *why = fgx_finish(&out);
        fgx_drop_texts(&headers);
        return false;
    }
    for (size_t at = 0; at < headers.count; at += 2) {
        if (fgx_is_header(headers.at[at], headers.at[at + 1])) continue;
        fgx_put_words(&out, "'");
        fgx_put_text(&out, headers.at[at]);
        fgx_put_words(&out, "' is not a header that can be sent");
        *why = fgx_finish(&out);
        fgx_drop_texts(&headers);
        return false;
    }
    url = keep_str(url);
    for (int turn = 0; turn <= 5; turn++) {
        fgx_address address, other;
        fgx_finished done;
        fgx_texts got = {0};
        fgx_str failure;
        int64_t status = 0;
        size_t start = 0, size = 0;
        if (!fgx_read_address(url, &address, why)) goto finish;
        fgx_check_host(&address);
        if (!fgx_curl(method, url, &headers, body, &done, &failure)) {
            fgx_failed_request(method, url, failure, why);
            fgx_drop_address(&address);
            goto finish;
        }
        fgx_free(done.err.at);
        const char *bytes = done.out.at ? done.out.at + sizeof(fgx_chars) : "";
        const char *wrong = fgx_read_response(bytes, done.out.len, &status, &got, &start, &size);
        if (wrong) {
            fgx_failed_request(method, url, fgx_copy_text(wrong, strlen(wrong)), why);
            fgx_drop_address(&address);
            fgx_free(done.out.at);
            goto finish;
        }
        size_t location = 0;
        while (location < got.count && !eq_str(got.at[location], FGX_TEXT("location"))) location += 2;
        bool moved = (status >= 301 && status <= 303) || status == 307 || status == 308;
        if (moved && location < got.count) {
            fgx_str next = fgx_redirected(url, got.at[location + 1]);
            /* A page that moved after a POST is fetched, as browsers do; 307
             * and 308 ask for the same request again. */
            if (status < 307 && !eq_str(method, FGX_TEXT("GET")) && !eq_str(method, FGX_TEXT("HEAD"))) {
                method = FGX_TEXT("GET");
                body = FGX_TEXT("");
            }
            fgx_str ignored;
            bool same = false;
            if (fgx_read_address(next, &other, &ignored)) {
                same = eq_str(other.host, address.host) && other.port == address.port;
                fgx_drop_address(&other);
            } else drop_str(ignored);
            for (size_t at = 0; !same && at < headers.count; at += 2) {
                fgx_str name = fgx_small(headers.at[at]);
                if (eq_str(name, FGX_TEXT("authorization")) || eq_str(name, FGX_TEXT("cookie"))) {
                    drop_str(headers.at[at]);
                    headers.at[at] = (fgx_str){0};
                }
                drop_str(name);
            }
            fgx_drop_address(&address);
            fgx_drop_texts(&got);
            fgx_free(done.out.at);
            drop_str(url);
            url = next;
            continue;
        }
        fgx_drop_address(&address);
        if (size && !fgx_is_utf8((const uint8_t *)bytes + start, size)) {
            fgx_failed_request(method, url, FGX_TEXT("the response is not UTF-8 text"), why);
            fgx_drop_texts(&got);
        } else {
            fgx_put_int(&out, status);
            fgx_add_text(parts, fgx_finish(&out));
            fgx_add_text(parts, fgx_copy_text(bytes + start, size));
            for (size_t at = 0; at < got.count; at++) fgx_add_text(parts, got.at[at]);
            fgx_free(got.at);
            answered = true;
        }
        fgx_free(done.out.at);
        goto finish;
    }
    fgx_failed_request(method, url, FGX_TEXT("more than 5 redirects"), why);
finish:
    drop_str(url);
    fgx_drop_texts(&headers);
    return answered;
}
