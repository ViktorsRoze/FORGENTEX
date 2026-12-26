
/* ---- Files
 *
 * A program reaches the folders it was built with, `fgx_may_read` and
 * `fgx_may_write`; links and `..` are followed before a path is compared
 * with them. An error a program can handle is worded alike on every system. */

#ifdef _WIN32
typedef DWORD fgx_fault;
#define FGX_FAULT() GetLastError()
#define FGX_NOT_FOUND ERROR_FILE_NOT_FOUND
#else
#include <dirent.h>
#include <fcntl.h>
#include <limits.h>
#include <sys/stat.h>
typedef int fgx_fault;
#define FGX_FAULT() errno
#define FGX_NOT_FOUND ENOENT
#endif

/* The system's own words, as `The directory name is invalid. (os error 267)`. */
FGX void fgx_put_fault(fgx_buffer *out, fgx_fault fault) {
#ifdef _WIN32
    wchar_t *said = NULL;
    DWORD len = FormatMessageW(FORMAT_MESSAGE_ALLOCATE_BUFFER | FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, NULL, fault, 0, (LPWSTR)&said, 0, NULL);
    while (len && (said[len - 1] == L'\n' || said[len - 1] == L'\r' || said[len - 1] == L' ')) len--;
    if (len) {
        int size = WideCharToMultiByte(CP_UTF8, 0, said, (int)len, NULL, 0, NULL, NULL);
        WideCharToMultiByte(CP_UTF8, 0, said, (int)len, fgx_room(out, (size_t)size), size, NULL, NULL);
        out->len += (size_t)size;
    }
    LocalFree(said);
#else
    fgx_put_words(out, strerror(fault));
#endif
    fgx_put_words(out, " (os error ");
    fgx_put_int(out, fault);
    fgx_put_words(out, ")");
}

FGX bool fgx_is_missing(fgx_fault fault) {
#ifdef _WIN32
    return fault == ERROR_FILE_NOT_FOUND || fault == ERROR_PATH_NOT_FOUND || fault == ERROR_INVALID_DRIVE ||
           fault == ERROR_BAD_NETPATH || fault == ERROR_BAD_NET_NAME;
#else
    return fault == ENOENT;
#endif
}

FGX fgx_str fgx_file_error(fgx_str path, fgx_fault fault) {
    fgx_buffer out = {0};
    fgx_put_text(&out, path);
    fgx_put_words(&out, ": ");
#ifdef _WIN32
    bool denied = fault == ERROR_ACCESS_DENIED, exists = fault == ERROR_ALREADY_EXISTS || fault == ERROR_FILE_EXISTS;
#else
    bool denied = fault == EACCES || fault == EPERM, exists = fault == EEXIST;
#endif
    if (fgx_is_missing(fault)) fgx_put_words(&out, "not found");
    else if (denied) fgx_put_words(&out, "permission denied");
    else if (exists) fgx_put_words(&out, "already exists");
    else fgx_put_fault(&out, fault);
    return fgx_finish(&out);
}

FGX fgx_str fgx_path_error(fgx_str path, const char *why) {
    fgx_buffer out = {0};
    fgx_put_text(&out, path);
    fgx_put_words(&out, ": ");
    fgx_put_words(&out, why);
    return fgx_finish(&out);
}

#ifdef _WIN32
#define FGX_NUL_IN_PATH "strings passed to WinAPI cannot contain NULs"
typedef wchar_t fgx_path_char;

FGX wchar_t *fgx_to_wide(fgx_str text) {
    int size = text.len ? MultiByteToWideChar(CP_UTF8, 0, text.at, (int)text.len, NULL, 0) : 0;
    wchar_t *wide = fgx_take(((size_t)size + 1) * sizeof(wchar_t));
    if (size) MultiByteToWideChar(CP_UTF8, 0, text.at, (int)text.len, wide, size);
    wide[size] = 0;
    return wide;
}

FGX fgx_str fgx_from_wide(const wchar_t *wide, size_t len) {
    if (!len) return FGX_TEXT("");
    int size = WideCharToMultiByte(CP_UTF8, 0, wide, (int)len, NULL, 0, NULL, NULL);
    char *at;
    fgx_str text = fgx_new_text((size_t)size, &at);
    WideCharToMultiByte(CP_UTF8, 0, wide, (int)len, at, size, NULL, NULL);
    return text;
}

FGX wchar_t *fgx_full_path(const wchar_t *path) {
    DWORD size = GetFullPathNameW(path, 0, NULL, NULL);
    if (!size) return NULL;
    wchar_t *full = fgx_take(((size_t)size + 1) * sizeof(wchar_t));
    GetFullPathNameW(path, size, full, NULL);
    return full;
}

FGX bool fgx_is_slash(wchar_t ch) { return ch == L'\\' || ch == L'/'; }

/* A path as it is given to the system: a relative one whole, and in the form
 * that may be long and is taken as it stands. */
FGX wchar_t *fgx_system_path(fgx_str path) {
    wchar_t *wide = fgx_to_wide(path);
    size_t len = wcslen(wide);
    bool drive = len > 1 && wide[1] == L':' && !fgx_is_slash(wide[0]) && (len == 2 || fgx_is_slash(wide[2]));
    if (!len || !wcsncmp(wide, L"\\\\?\\", 4) || !wcsncmp(wide, L"\\??\\", 4)) return wide;
    if (len < 247 && (drive || (len > 1 && fgx_is_slash(wide[0]) && fgx_is_slash(wide[1])))) return wide;
    wchar_t *full = fgx_full_path(wide);
    if (!full) return wide;
    fgx_free(wide);
    len = wcslen(full);
    bool shared = !wcsncmp(full, L"\\\\", 2);
    if (shared && (!wcsncmp(full, L"\\\\?\\", 4) || !wcsncmp(full, L"\\\\.\\", 4))) return full;
    wchar_t *out = fgx_take((len + 9) * sizeof(wchar_t));
    wcscpy(out, shared ? L"\\\\?\\UNC\\" : L"\\\\?\\");
    wcscat(out, shared ? full + 2 : full);
    fgx_free(full);
    return out;
}
#else
#define FGX_NUL_IN_PATH "file name contained an unexpected NUL byte"
typedef char fgx_path_char;

FGX char *fgx_system_path(fgx_str path) {
    char *out = fgx_take(path.len + 1);
    if (path.len) memcpy(out, path.at, path.len);
    out[path.len] = 0;
    return out;
}
#endif

/* Where a path leads: absolute, with links followed as far as it exists. */
FGX bool fgx_settled(fgx_str path, fgx_str *settled, fgx_str *why) {
    fgx_fault fault = 0;
    if (!path.len) { *why = fgx_path_error(path, "cannot make an empty path absolute"); return false; }
    if (memchr(path.at, 0, path.len)) { *why = fgx_path_error(path, FGX_NUL_IN_PATH); return false; }
#ifdef _WIN32
    wchar_t *wide = fgx_to_wide(path), *at = fgx_full_path(wide);
    fgx_free(wide);
    if (!at) { *why = fgx_file_error(path, FGX_FAULT()); return false; }
    size_t whole = wcslen(at), end = whole;
    for (;;) {
        wchar_t cut = at[end];
        at[end] = 0;
        HANDLE file = CreateFileW(at, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
        fault = FGX_FAULT();
        at[end] = cut;
        if (file != INVALID_HANDLE_VALUE) {
            DWORD size = GetFinalPathNameByHandleW(file, NULL, 0, 0);
            if (!size) {
                /* A device, which is in no folder. */
                fault = FGX_FAULT();
                CloseHandle(file);
                break;
            }
            wchar_t *found = fgx_take(((size_t)size + whole + 3) * sizeof(wchar_t));
            size = GetFinalPathNameByHandleW(file, found, size + 1, 0);
            CloseHandle(file);
            size_t len = size;
            while (end < whole && fgx_is_slash(at[end])) end++;
            if (end < whole) {
                if (len && found[len - 1] != L'\\') found[len++] = L'\\';
                memcpy(found + len, at + end, (whole - end) * sizeof(wchar_t));
                len += whole - end;
            }
            *settled = fgx_from_wide(found, len);
            fgx_free(found);
            fgx_free(at);
            return true;
        }
        while (end && fgx_is_slash(at[end - 1])) end--;
        while (end && !fgx_is_slash(at[end - 1])) end--;
        /* `C:\` itself is not there. */
        if (!fgx_is_missing(fault) || end < 3) break;
        while (end > 3 && fgx_is_slash(at[end - 1])) end--;
    }
    fgx_free(at);
#else
    char *at, *found = NULL;
    if (path.at[0] == '/') {
        at = fgx_system_path(path);
    } else {
        char *here = getcwd(NULL, 0);
        if (!here) { *why = fgx_file_error(path, FGX_FAULT()); return false; }
        size_t len = strlen(here);
        at = fgx_take(len + path.len + 2);
        memcpy(at, here, len);
        at[len] = '/';
        memcpy(at + len + 1, path.at, path.len);
        at[len + 1 + path.len] = 0;
        free(here);
    }
    size_t whole = strlen(at), end = whole;
    for (;;) {
        char cut = at[end];
        at[end] = 0;
        found = realpath(end ? at : "/", NULL);
        fault = FGX_FAULT();
        at[end] = cut;
        if (found) {
            fgx_buffer out = {0};
            fgx_put_words(&out, found);
            free(found);
            /* What is not there yet, part by part. */
            while (end < whole) {
                while (at[end] == '/') end++;
                size_t start = end;
                while (end < whole && at[end] != '/') end++;
                if (end == start || (end - start == 1 && at[start] == '.')) continue;
                if (out.at[sizeof(fgx_chars) + out.len - 1] != '/') fgx_put(&out, "/", 1);
                fgx_put(&out, at + start, end - start);
            }
            *settled = fgx_finish(&out);
            fgx_free(at);
            return true;
        }
        while (end && at[end - 1] == '/') end--;
        size_t last = end;
        while (end && at[end - 1] != '/') end--;
        /* A way back out of what is not there leads nowhere. */
        if (!fgx_is_missing(fault) || !last || (last - end == 2 && !memcmp(at + end, "..", 2))) break;
    }
    fgx_free(at);
#endif
    *why = fgx_file_error(path, fault);
    return false;
}

FGX bool fgx_is_inside(fgx_str place, fgx_str folder) {
    if (!fgx_starts(place, folder)) return false;
    char last = folder.at[folder.len - 1];
    return place.len == folder.len || last == '/' || last == '\\' || place.at[folder.len] == '/' || place.at[folder.len] == '\\';
}

/* Stop the program if a path is outside what it was built to reach. */
FGX void fgx_check_path(fgx_str path, bool write) {
    const fgx_grant *grants = write ? fgx_may_write : fgx_may_read;
    fgx_str place, folder, why;
    for (const fgx_grant *grant = grants; grant->at; grant++)
        if (!grant->len) return;
    if (!fgx_settled(path, &place, &why)) fgx_trap_text("io_denied", why);
    for (const fgx_grant *grant = grants; grant->at; grant++) {
        if (!fgx_settled((fgx_str){NULL, grant->at, grant->len}, &folder, &why)) { drop_str(why); continue; }
        bool inside = fgx_is_inside(place, folder);
        drop_str(folder);
        if (inside) { drop_str(place); return; }
    }
    const char *named = write ? "fs.write" : "fs.read";
    fgx_trap("io_denied", "%.*s is outside the %s this program was built with; build it with `--allow %s:%.*s`", (int)path.len, path.at, named, named, (int)path.len, path.at);
}

/* The path as the system takes it, once the program may use it. */
FGX fgx_path_char *fgx_allowed_path(fgx_str path, bool write, fgx_str *why) {
    fgx_check_path(path, write);
    if (path.len && memchr(path.at, 0, path.len)) { *why = fgx_path_error(path, FGX_NUL_IN_PATH); return NULL; }
    return fgx_system_path(path);
}

FGX bool fgx_read_whole(fgx_str path, fgx_buffer *out, fgx_str *why) {
    fgx_path_char *at = fgx_allowed_path(path, false, why);
    if (!at) return false;
    fgx_fault fault = 0;
    memset(out, 0, sizeof *out);
#ifdef _WIN32
    HANDLE file = CreateFileW(at, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING, 0, NULL);
    if (file == INVALID_HANDLE_VALUE) fault = FGX_FAULT();
    else {
        LARGE_INTEGER size;
        if (GetFileSizeEx(file, &size) && size.QuadPart > 0) fgx_room(out, (size_t)size.QuadPart + 1);
        for (;;) {
            DWORD got = 0;
            if (!ReadFile(file, fgx_room(out, 65536), 65536, &got, NULL)) { fault = FGX_FAULT(); break; }
            if (!got) break;
            out->len += got;
        }
        CloseHandle(file);
    }
#else
    int file = open(at, O_RDONLY | O_CLOEXEC);
    if (file < 0) fault = FGX_FAULT();
    else {
        for (;;) {
            ssize_t got = read(file, fgx_room(out, 65536), 65536);
            if (got < 0 && errno == EINTR) continue;
            if (got < 0) fault = FGX_FAULT();
            if (got <= 0) break;
            out->len += (size_t)got;
        }
        close(file);
    }
#endif
    fgx_free(at);
    if (!fault) return true;
    fgx_free(out->at);
    *why = fgx_file_error(path, fault);
    return false;
}

FGX bool fgx_read_file(fgx_str path, fgx_str *text, fgx_str *why) {
    fgx_buffer out;
    if (!fgx_read_whole(path, &out, why)) return false;
    if (out.len && !fgx_is_utf8((uint8_t *)out.at + sizeof(fgx_chars), out.len)) {
        fgx_free(out.at);
        *why = fgx_path_error(path, "not UTF-8 text");
        return false;
    }
    *text = fgx_finish(&out);
    return true;
}

FGX bool fgx_write_file(fgx_str path, const void *from, size_t len, bool append, fgx_str *why) {
    fgx_path_char *at = fgx_allowed_path(path, true, why);
    if (!at) return false;
    fgx_fault fault = 0;
    const char *next = from;
#ifdef _WIN32
    HANDLE file = CreateFileW(at, append ? FILE_APPEND_DATA : GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, append ? OPEN_ALWAYS : CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (file == INVALID_HANDLE_VALUE) fault = FGX_FAULT();
    else {
        while (len && !fault) {
            DWORD put = 0;
            if (!WriteFile(file, next, len > 1 << 30 ? 1 << 30 : (DWORD)len, &put, NULL)) fault = FGX_FAULT();
            next += put;
            len -= put;
        }
        CloseHandle(file);
    }
#else
    int file = open(at, O_WRONLY | O_CREAT | O_CLOEXEC | (append ? O_APPEND : O_TRUNC), 0666);
    if (file < 0) fault = FGX_FAULT();
    else {
        while (len && !fault) {
            ssize_t put = write(file, next, len);
            if (put < 0 && errno == EINTR) continue;
            if (put < 0) { fault = FGX_FAULT(); break; }
            next += put;
            len -= (size_t)put;
        }
        close(file);
    }
#endif
    fgx_free(at);
    if (fault) *why = fgx_file_error(path, fault);
    return !fault;
}

FGX int fgx_in_order(const void *a, const void *b) { return fgx_text_order(*(const fgx_str *)a, *(const fgx_str *)b); }

/* The names in a folder, sorted. */
FGX bool fgx_list_dir(fgx_str path, fgx_str **names, size_t *count, fgx_str *why) {
    size_t room = 0;
    fgx_fault fault = 0;
    *names = NULL;
    *count = 0;
#ifdef _WIN32
    fgx_check_path(path, false);
    if (path.len && memchr(path.at, 0, path.len)) { *why = fgx_path_error(path, FGX_NUL_IN_PATH); return false; }
    /* Nothing is not the folder the program is in. */
    if (!path.len) { *why = fgx_file_error(path, ERROR_PATH_NOT_FOUND); return false; }
    /* Made whole before anything is added to it: `C:` is the folder this
     * runs in, and `C:\*` would be the whole disk. */
    wchar_t *wide = fgx_to_wide(path), *full = fgx_full_path(wide);
    fgx_free(wide);
    if (!full) { *why = fgx_file_error(path, FGX_FAULT()); return false; }
    fgx_str folder_of = fgx_from_wide(full, wcslen(full));
    fgx_free(full);
    char last = folder_of.at[folder_of.len - 1];
    fgx_str all = fgx_join(folder_of, last == '\\' ? FGX_TEXT("*") : FGX_TEXT("\\*"));
    wchar_t *at = fgx_system_path(all);
    drop_str(folder_of);
    drop_str(all);
    WIN32_FIND_DATAW entry;
    HANDLE folder = FindFirstFileW(at, &entry);
    fgx_free(at);
    if (folder == INVALID_HANDLE_VALUE) fault = FGX_FAULT();
    else {
        do {
            const wchar_t *name = entry.cFileName;
            if (!wcscmp(name, L".") || !wcscmp(name, L"..")) continue;
            if (*count == room) { room = room ? room * 2 : 16; *names = fgx_grow(*names, room * sizeof(fgx_str)); }
            (*names)[(*count)++] = fgx_from_wide(name, wcslen(name));
        } while (FindNextFileW(folder, &entry));
        fault = FGX_FAULT();
        if (fault == ERROR_NO_MORE_FILES) fault = 0;
        FindClose(folder);
    }
#else
    char *at = fgx_allowed_path(path, false, why);
    if (!at) return false;
    DIR *folder = opendir(at);
    fgx_free(at);
    if (!folder) fault = FGX_FAULT();
    else {
        struct dirent *entry;
        while (errno = 0, (entry = readdir(folder))) {
            if (!strcmp(entry->d_name, ".") || !strcmp(entry->d_name, "..")) continue;
            if (*count == room) { room = room ? room * 2 : 16; *names = fgx_grow(*names, room * sizeof(fgx_str)); }
            (*names)[(*count)++] = fgx_whole_text(entry->d_name, strlen(entry->d_name));
        }
        fault = FGX_FAULT();
        closedir(folder);
    }
#endif
    if (*count) qsort(*names, *count, sizeof(fgx_str), fgx_in_order);
    if (!fault) return true;
    for (size_t name = 0; name < *count; name++) drop_str((*names)[name]);
    fgx_free(*names);
    *why = fgx_file_error(path, fault);
    return false;
}

/* 0 for nothing, 1 for a file, 2 for a folder, where links lead. */
FGX int fgx_kind_of(const fgx_path_char *at) {
#ifdef _WIN32
    HANDLE file = CreateFileW(at, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    BY_HANDLE_FILE_INFORMATION about;
    if (file == INVALID_HANDLE_VALUE) return 0;
    bool known = GetFileInformationByHandle(file, &about);
    CloseHandle(file);
    return !known ? 0 : about.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY ? 2 : 1;
#else
    struct stat about;
    return stat(at, &about) ? 0 : S_ISDIR(about.st_mode) ? 2 : S_ISREG(about.st_mode) ? 1 : 0;
#endif
}

FGX bool fgx_is_there(fgx_str path, bool folder) {
    fgx_str why;
    fgx_path_char *at = fgx_allowed_path(path, false, &why);
    if (!at) { drop_str(why); return false; }
    int kind = fgx_kind_of(at);
    fgx_free(at);
    return kind == (folder ? 2 : 1);
}

FGX fgx_fault fgx_make_one(const fgx_path_char *at) {
#ifdef _WIN32
    return CreateDirectoryW(at, NULL) ? 0 : FGX_FAULT();
#else
    return mkdir(at, 0777) ? FGX_FAULT() : 0;
#endif
}

/* A folder and those it is in. */
FGX fgx_fault fgx_make_all(fgx_path_char *at, size_t len) {
    while (len > 1 && (at[len - 1] == '/' || at[len - 1] == '\\')) len--;
    fgx_path_char cut = at[len];
    at[len] = 0;
    fgx_fault fault = len ? fgx_make_one(at) : 0;
    if (fault && fgx_is_missing(fault)) {
        size_t up = len;
        while (up && at[up - 1] != '/' && at[up - 1] != '\\') up--;
        if (up) {
            fault = fgx_make_all(at, up);
            if (!fault) fault = fgx_make_one(at);
        }
    }
    if (fault && fgx_kind_of(at) == 2) fault = 0;
    at[len] = cut;
    return fault;
}

FGX bool fgx_make_dir(fgx_str path, fgx_str *why) {
    fgx_path_char *at = fgx_allowed_path(path, true, why);
    if (!at) return false;
    size_t len = 0;
    while (at[len]) len++;
    fgx_fault fault = fgx_make_all(at, len);
    fgx_free(at);
    if (fault) *why = fgx_file_error(path, fault);
    return !fault;
}

FGX bool fgx_remove_file(fgx_str path, fgx_str *why) {
    fgx_path_char *at = fgx_allowed_path(path, true, why);
    if (!at) return false;
#ifdef _WIN32
    fgx_fault fault = DeleteFileW(at) ? 0 : FGX_FAULT();
#else
    fgx_fault fault = unlink(at) ? FGX_FAULT() : 0;
#endif
    fgx_free(at);
    if (fault) *why = fgx_file_error(path, fault);
    return !fault;
}
