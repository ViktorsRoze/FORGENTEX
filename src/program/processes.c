
/* ---- Other programs
 *
 * One is started with no shell between, given its input, and waited for,
 * while everything it writes is taken. */

#ifndef _WIN32
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <sys/wait.h>
extern char **environ;
#endif

#define FGX_MOST_OUTPUT (64u * 1024 * 1024)

typedef struct { int64_t status; fgx_buffer out, err; } fgx_finished;

/* Whether a started program sees a variable: those it needs to work at all,
 * and those this program was built to read. The rest, where secrets are, is
 * not passed on. */
FGX bool fgx_passes_on(const char *name, size_t len) {
    static const char *const basic[] = {"PATH", "PATHEXT", "SYSTEMROOT", "WINDIR", "COMSPEC", "SYSTEMDRIVE", "PROGRAMFILES", "PROGRAMDATA", "APPDATA", "LOCALAPPDATA", "USERPROFILE", "HOME", "USER", "LOGNAME", "TEMP", "TMP", "TMPDIR", "LANG", "LC_ALL", "TERM"};
    for (size_t at = 0; at < sizeof basic / sizeof *basic; at++) {
        size_t same = 0;
        while (same < len && basic[at][same] && (name[same] >= 'a' && name[same] <= 'z' ? name[same] - 32 : name[same]) == basic[at][same]) same++;
        if (same == len && !basic[at][same]) return true;
    }
    for (const fgx_grant *grant = fgx_may_see; grant->at; grant++)
        if (grant->len == len && !memcmp(grant->at, name, len)) return true;
    return false;
}

#ifdef _WIN32
typedef struct { HANDLE pipe; const char *from; size_t len; } fgx_feed;
typedef struct { HANDLE pipe; fgx_buffer kept; size_t most; bool over; } fgx_drain;

static DWORD WINAPI fgx_feeding(void *given) {
    fgx_feed *feed = given;
    while (feed->len) {
        DWORD put = 0;
        /* A program that ends without reading its input is no error. */
        if (!WriteFile(feed->pipe, feed->from, feed->len > 1 << 20 ? 1 << 20 : (DWORD)feed->len, &put, NULL)) break;
        feed->from += put;
        feed->len -= put;
    }
    CloseHandle(feed->pipe);
    return 0;
}

static DWORD WINAPI fgx_draining(void *given) {
    fgx_drain *drain = given;
    /* On its own thread, so its memory is not from the program's counted
     * store until it is done. */
    char *bytes = malloc(65536);
    DWORD got;
    while (bytes && ReadFile(drain->pipe, bytes, 65536, &got, NULL) && got) {
        size_t left = drain->most - drain->kept.len;
        if (got > left) { drain->over = true; got = (DWORD)left; }
        if (got && drain->kept.len + got > drain->kept.room) {
            size_t room = (drain->kept.len + got) * 2;
            char *more = realloc(drain->kept.at, room);
            if (!more) break;
            drain->kept.at = more;
            drain->kept.room = room;
        }
        memcpy(drain->kept.at + drain->kept.len, bytes, got);
        drain->kept.len += got;
    }
    free(bytes);
    CloseHandle(drain->pipe);
    return 0;
}

FGX bool fgx_is_program(const wchar_t *path) {
    DWORD about = GetFileAttributesW(path);
    return about != INVALID_FILE_ATTRIBUTES && !(about & FILE_ATTRIBUTE_DIRECTORY);
}

/* Where a program is: in the system's folders and then the `PATH`'s, and never
 * in the folder this one happens to be in. */
FGX wchar_t *fgx_find_program(const wchar_t *name) {
    size_t len = wcslen(name);
    const wchar_t *point = wcsrchr(name, L'.');
    const wchar_t *end = point ? L"" : L".exe";
    DWORD size = GetEnvironmentVariableW(L"PATH", NULL, 0);
    wchar_t *path = fgx_take((size_t)(size + 2 * MAX_PATH + 4) * sizeof(wchar_t));
    size_t at = GetSystemDirectoryW(path, MAX_PATH);
    path[at++] = L';';
    at += GetWindowsDirectoryW(path + at, MAX_PATH);
    path[at++] = L';';
    path[at] = 0;
    if (size) GetEnvironmentVariableW(L"PATH", path + at, size);
    wchar_t *found = fgx_take((wcslen(path) + len + 6) * sizeof(wchar_t));
    if (wcspbrk(name, L"\\/:")) {
        wcscat(wcscpy(found, name), end);
        fgx_free(path);
        if (fgx_is_program(found)) return found;
        fgx_free(found);
        return NULL;
    }
    for (wchar_t *next = path; *next;) {
        size_t folder = wcscspn(next, L";");
        /* A folder named from here, not from the top, is not looked in. */
        if (folder > 2 && (next[1] == L':' || (next[0] == L'\\' && next[1] == L'\\'))) {
            memcpy(found, next, folder * sizeof(wchar_t));
            if (found[folder - 1] != L'\\') found[folder++] = L'\\';
            wcscat(wcscpy(found + folder, name), end);
            if (fgx_is_program(found)) { fgx_free(path); return found; }
        }
        next += wcscspn(next, L";");
        if (*next) next++;
    }
    fgx_free(path);
    fgx_free(found);
    return NULL;
}

/* Windows starts one of these by its shell, which reads commands in what
 * were only arguments. */
FGX bool fgx_is_script(const wchar_t *path) {
    size_t len = wcslen(path);
    while (len && (path[len - 1] == L'.' || path[len - 1] == L' ')) len--;
    return len > 4 && (!_wcsnicmp(path + len - 4, L".bat", 4) || !_wcsnicmp(path + len - 4, L".cmd", 4));
}

FGX size_t fgx_quoted(wchar_t *out, const wchar_t *word) {
    size_t at = 0, slashes = 0;
    bool quote = !*word || wcspbrk(word, L" \t\"");
    if (quote) out[at++] = L'"';
    for (; *word; word++) {
        if (*word == L'\\') slashes++;
        else {
            if (*word == L'"') for (slashes++; slashes; slashes--) out[at++] = L'\\';
            slashes = 0;
        }
        out[at++] = *word;
    }
    if (quote) {
        for (; slashes; slashes--) out[at++] = L'\\';
        out[at++] = L'"';
    }
    return at;
}

/* 0, or the system's error. */
FGX fgx_fault fgx_exchange(const fgx_str *words, size_t count, const char *input, size_t len, bool all_variables, fgx_finished *done, bool *over) {
    memset(done, 0, sizeof *done);
    *over = false;
    wchar_t *name = fgx_to_wide(words[0]), *program = fgx_find_program(name);
    fgx_free(name);
    if (!program) return ERROR_FILE_NOT_FOUND;
    if (fgx_is_script(program)) { fgx_free(program); return ERROR_NOT_SUPPORTED; }
    size_t room = 1;
    for (size_t at = 0; at < count; at++) room += words[at].len * 2 + 4;
    wchar_t *line = fgx_take(room * sizeof(wchar_t));
    size_t used = 0;
    for (size_t at = 0; at < count; at++) {
        wchar_t *word = fgx_to_wide(words[at]);
        if (at) line[used++] = L' ';
        used += fgx_quoted(line + used, word);
        fgx_free(word);
    }
    line[used] = 0;
    wchar_t *variables = NULL;
    if (!all_variables) {
        LPWCH given = GetEnvironmentStringsW();
        size_t whole = 0;
        while (given[whole]) whole += wcslen(given + whole) + 1;
        variables = fgx_take((whole + 2) * sizeof(wchar_t));
        size_t kept = 0;
        for (LPWCH next = given; *next; next += wcslen(next) + 1) {
            size_t end = 1 + wcscspn(next + 1, L"=");
            fgx_str called = fgx_from_wide(next, end);
            if (fgx_passes_on(called.at, called.len)) {
                wcscpy(variables + kept, next);
                kept += wcslen(next) + 1;
            }
            drop_str(called);
        }
        if (!kept) variables[kept++] = 0;
        variables[kept] = 0;
        FreeEnvironmentStringsW(given);
    }
    SECURITY_ATTRIBUTES passed = {sizeof passed, NULL, TRUE};
    HANDLE theirs[3], ours[3];
    CreatePipe(&theirs[0], &ours[0], &passed, 0);
    CreatePipe(&ours[1], &theirs[1], &passed, 0);
    CreatePipe(&ours[2], &theirs[2], &passed, 0);
    for (int at = 0; at < 3; at++) SetHandleInformation(ours[at], HANDLE_FLAG_INHERIT, 0);
    STARTUPINFOW how = {.cb = sizeof how, .dwFlags = STARTF_USESTDHANDLES, .hStdInput = theirs[0], .hStdOutput = theirs[1], .hStdError = theirs[2]};
    PROCESS_INFORMATION started;
    fgx_fault fault = CreateProcessW(program, line, NULL, NULL, TRUE, CREATE_UNICODE_ENVIRONMENT, variables, NULL, &how, &started) ? 0 : FGX_FAULT();
    for (int at = 0; at < 3; at++) CloseHandle(theirs[at]);
    fgx_free(program);
    fgx_free(line);
    fgx_free(variables);
    if (fault) {
        for (int at = 0; at < 3; at++) CloseHandle(ours[at]);
        return fault;
    }
    fgx_feed feed = {ours[0], input, len};
    fgx_drain out = {ours[1], {0}, FGX_MOST_OUTPUT, false}, err = {ours[2], {0}, FGX_MOST_OUTPUT, false};
    HANDLE threads[3] = {CreateThread(NULL, 0, fgx_feeding, &feed, 0, NULL), CreateThread(NULL, 0, fgx_draining, &out, 0, NULL), CreateThread(NULL, 0, fgx_draining, &err, 0, NULL)};
    WaitForSingleObject(threads[1], INFINITE);
    WaitForSingleObject(started.hProcess, INFINITE);
    WaitForMultipleObjects(3, threads, TRUE, INFINITE);
    DWORD code = 0;
    GetExitCodeProcess(started.hProcess, &code);
    for (int at = 0; at < 3; at++) CloseHandle(threads[at]);
    CloseHandle(started.hProcess);
    CloseHandle(started.hThread);
    done->status = (int32_t)code;
    fgx_put(&done->out, out.kept.at, out.kept.len);
    fgx_put(&done->err, err.kept.at, err.kept.len);
    free(out.kept.at);
    free(err.kept.at);
    *over = out.over;
    return 0;
}
#else
FGX fgx_fault fgx_exchange(const fgx_str *words, size_t count, const char *input, size_t len, bool all_variables, fgx_finished *done, bool *over) {
    memset(done, 0, sizeof *done);
    *over = false;
    char **line = fgx_take((count + 1) * sizeof(char *)), **variables = environ;
    for (size_t at = 0; at < count; at++) line[at] = fgx_system_path(words[at]);
    line[count] = NULL;
    if (!all_variables) {
        size_t whole = 0, kept = 0;
        while (environ[whole]) whole++;
        variables = fgx_take((whole + 1) * sizeof(char *));
        for (size_t at = 0; at < whole; at++)
            if (fgx_passes_on(environ[at], strcspn(environ[at], "="))) variables[kept++] = environ[at];
        variables[kept] = NULL;
    }
    int in[2], out[2], err[2], told[2];
    fgx_fault fault = 0;
    if (pipe(in) || pipe(out) || pipe(err) || pipe(told)) fault = errno;
    pid_t child = fault ? -1 : fork();
    if (!child) {
        /* Told when it cannot start; closed by its starting. */
        fcntl(told[1], F_SETFD, FD_CLOEXEC);
        dup2(in[0], 0);
        dup2(out[1], 1);
        dup2(err[1], 2);
        int ends[] = {in[0], in[1], out[0], out[1], err[0], err[1], told[0]};
        for (size_t at = 0; at < sizeof ends / sizeof *ends; at++) if (ends[at] > 2) close(ends[at]);
        signal(SIGPIPE, SIG_DFL);
        environ = variables;
        execvp(line[0], line);
        int why = errno;
        ssize_t said = write(told[1], &why, sizeof why);
        _exit(said ? 127 : 126);
    }
    if (child < 0 && !fault) fault = errno;
    if (!fault) {
        close(in[0]); close(out[1]); close(err[1]); close(told[1]);
        int why;
        if (read(told[0], &why, sizeof why) == (ssize_t)sizeof why) fault = why;
        close(told[0]);
        void (*before)(int) = signal(SIGPIPE, SIG_IGN);
        fcntl(in[1], F_SETFL, O_NONBLOCK);
        struct pollfd ends[] = {{in[1], POLLOUT, 0}, {out[0], POLLIN, 0}, {err[0], POLLIN, 0}};
        fgx_buffer *kept[] = {NULL, &done->out, &done->err};
        while (ends[0].fd >= 0 || ends[1].fd >= 0 || ends[2].fd >= 0) {
            if (ends[0].fd >= 0 && !len) { close(ends[0].fd); ends[0].fd = -1; }
            if (poll(ends, 3, -1) < 0 && errno != EINTR) break;
            if (ends[0].fd >= 0 && ends[0].revents) {
                ssize_t put = write(ends[0].fd, input, len);
                if (put > 0) { input += put; len -= (size_t)put; }
                else if (errno != EAGAIN && errno != EINTR) len = 0;
            }
            for (int at = 1; at < 3; at++) {
                if (ends[at].fd < 0 || !ends[at].revents) continue;
                char bytes[65536];
                ssize_t got = read(ends[at].fd, bytes, sizeof bytes);
                if (got < 0 && errno == EINTR) continue;
                if (got <= 0) { close(ends[at].fd); ends[at].fd = -1; continue; }
                size_t left = FGX_MOST_OUTPUT - kept[at]->len;
                if ((size_t)got > left && at == 1) *over = true;
                fgx_put(kept[at], bytes, (size_t)got < left ? (size_t)got : left);
            }
        }
        int status = 0;
        while (waitpid(child, &status, 0) < 0 && errno == EINTR) {}
        signal(SIGPIPE, before);
        done->status = WIFEXITED(status) ? WEXITSTATUS(status) : -1;
    }
    for (size_t at = 0; at < count; at++) fgx_free(line[at]);
    fgx_free(line);
    if (!all_variables) fgx_free(variables);
    if (fault) { fgx_free(done->out.at); fgx_free(done->err.at); }
    return fault;
}
#endif

FGX fgx_str fgx_finish_text(fgx_buffer *out) {
    if (!out->len || fgx_is_utf8((uint8_t *)out->at + sizeof(fgx_chars), out->len)) return fgx_finish(out);
    fgx_str text = fgx_whole_text(out->at + sizeof(fgx_chars), out->len);
    fgx_free(out->at);
    return text;
}

/* `[exit status, output, error output]` of a program this one may start. */
FGX bool fgx_run_program(const fgx_str *words, size_t count, fgx_str input, fgx_str *parts, fgx_str *why) {
    bool may = false, over;
    fgx_finished done;
    for (const fgx_grant *grant = fgx_may_run; grant->at; grant++)
        may |= grant->len == words[0].len && !memcmp(grant->at, words[0].at, grant->len);
    if (!may)
        fgx_trap("program_denied", "this program was not built to start %.*s; build it with `--allow run:%.*s`", (int)words[0].len, words[0].at, (int)words[0].len, words[0].at);
    fgx_fault fault = fgx_exchange(words, count, input.at, input.len, false, &done, &over);
    if (fault || over) {
        fgx_buffer out = {0};
        fgx_put_text(&out, words[0]);
        fgx_put_words(&out, ": ");
        if (over) {
            fgx_put_words(&out, "it gave more than 64 MB");
            fgx_free(done.out.at);
            fgx_free(done.err.at);
        } else if (fgx_is_missing(fault)) fgx_put_words(&out, "not found");
        else fgx_put_fault(&out, fault);
        *why = fgx_finish(&out);
        return false;
    }
    fgx_buffer status = {0};
    fgx_put_int(&status, done.status);
    parts[0] = fgx_finish(&status);
    parts[1] = fgx_finish_text(&done.out);
    parts[2] = fgx_finish_text(&done.err);
    return true;
}
