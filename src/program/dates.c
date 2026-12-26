
/* ---- Dates: an instant is milliseconds since 1970, and every date is UTC */

static const char *const fgx_weekdays[] = {"Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"};
static const char *const fgx_months[] = {"January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"};
#define FGX_DAY_MS 86400000

FGX int64_t fgx_floor_div(int64_t a, int64_t b) { return a / b - (a % b < 0); }

FGX void fgx_date_of(int64_t days, int64_t *year, int *month, int *day) {
    /* Counted from 0000-03-01, so a leap day is the last of its year. */
    int64_t shifted = days + 719468, era = fgx_floor_div(shifted, 146097), in_era = shifted - era * 146097;
    int64_t of_era = (in_era - in_era / 1460 + in_era / 36524 - in_era / 146096) / 365;
    int64_t in_year = in_era - (365 * of_era + of_era / 4 - of_era / 100), index = (5 * in_year + 2) / 153;
    *day = (int)(in_year - (153 * index + 2) / 5 + 1);
    *month = (int)(index < 10 ? index + 3 : index - 9);
    *year = of_era + era * 400 + (*month <= 2);
}

FGX int64_t fgx_days_to(int64_t year, int month, int day) {
    year -= month <= 2;
    int64_t era = fgx_floor_div(year, 400), of_era = year - era * 400;
    int64_t in_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    return era * 146097 + of_era * 365 + of_era / 4 - of_era / 100 + in_year - 719468;
}

/* Stop at a layout with a field that is none. */
FGX void fgx_check_layout(fgx_str layout, bool reading) {
    const char *known = reading ? "YmdHMSLaAbBs%" : "YmdHMSLaAbBjs%";
    for (size_t at = 0; at < layout.len; at++) {
        if (layout.at[at] != '%') continue;
        if (++at == layout.len) fgx_trap("invalid_layout", "a '%%' at the end names no field; write %%%% for a percent sign");
        char field = layout.at[at];
        if (field && strchr(known, field)) continue;
        if (field == 'j') fgx_trap("invalid_layout", "%%j is written, not read; use %%m and %%d");
        fgx_trap("invalid_layout", "%%%.*s is not a field; use %%Y %%m %%d %%H %%M %%S %%L %%a %%A %%b %%B %%j %%s, or %%%% for a percent sign", (int)fgx_char_len(&layout.at[at]), &layout.at[at]);
    }
}

FGX fgx_str fgx_time_format(int64_t ms, fgx_str layout) {
    fgx_check_layout(layout, false);
    int64_t days = fgx_floor_div(ms, FGX_DAY_MS), in_day = ms - days * FGX_DAY_MS, year;
    int month, day;
    fgx_date_of(days, &year, &month, &day);
    const char *weekday = fgx_weekdays[((days + 4) % 7 + 7) % 7], *month_name = fgx_months[month - 1];
    fgx_buffer out = {0};
    for (size_t at = 0; at < layout.len; at++) {
        char text[40];
        if (layout.at[at] != '%') { fgx_put(&out, &layout.at[at], 1); continue; }
        switch (layout.at[++at]) {
            case 'Y': snprintf(text, sizeof text, "%04" PRId64, year); break;
            case 'm': snprintf(text, sizeof text, "%02d", month); break;
            case 'd': snprintf(text, sizeof text, "%02d", day); break;
            case 'H': snprintf(text, sizeof text, "%02d", (int)(in_day / 3600000)); break;
            case 'M': snprintf(text, sizeof text, "%02d", (int)(in_day / 60000 % 60)); break;
            case 'S': snprintf(text, sizeof text, "%02d", (int)(in_day / 1000 % 60)); break;
            case 'L': snprintf(text, sizeof text, "%03d", (int)(in_day % 1000)); break;
            case 'a': snprintf(text, sizeof text, "%.3s", weekday); break;
            case 'A': snprintf(text, sizeof text, "%s", weekday); break;
            case 'b': snprintf(text, sizeof text, "%.3s", month_name); break;
            case 'B': snprintf(text, sizeof text, "%s", month_name); break;
            case 'j': snprintf(text, sizeof text, "%03" PRId64, days - fgx_days_to(year, 1, 1) + 1); break;
            case 's': snprintf(text, sizeof text, "%" PRId64, fgx_floor_div(ms, 1000)); break;
            default: strcpy(text, "%");
        }
        fgx_put_words(&out, text);
    }
    return fgx_finish(&out);
}

FGX bool fgx_take_name(fgx_str *rest, const char *name, size_t len) {
    if (rest->len < len) return false;
    for (size_t at = 0; at < len; at++)
        if ((rest->at[at] | 32) != (name[at] | 32)) return false;
    rest->at += len;
    rest->len -= len;
    return true;
}

/* The instant a text names, or false if it fits no real date. */
FGX bool fgx_time_parse(fgx_str text, fgx_str layout, int64_t *ms) {
    fgx_check_layout(layout, true);
    static const struct { char field; int most, slot; } numbers[] = {{'Y', 4, 0}, {'m', 2, 1}, {'d', 2, 2}, {'H', 2, 3}, {'M', 2, 4}, {'S', 2, 5}, {'L', 3, 6}, {'s', 15, 7}};
    int64_t parts[8] = {1970, 1, 1, 0, 0, 0, 0, 0};
    bool whole = false;
    for (size_t at = 0; at < layout.len; at++) {
        char field = layout.at[at];
        if (field != '%' || (field = layout.at[++at]) == '%') {
            if (!text.len || text.at[0] != field) return false;
            text.at++;
            text.len--;
            continue;
        }
        bool read = false;
        if (field == 'a' || field == 'A' || field == 'b' || field == 'B') {
            bool month = field == 'b' || field == 'B';
            for (int index = 0; !read && index < (month ? 12 : 7); index++) {
                const char *name = month ? fgx_months[index] : fgx_weekdays[index];
                read = fgx_take_name(&text, name, field >= 'a' ? 3 : strlen(name));
                if (read && month) parts[1] = index + 1;
            }
        } else {
            size_t which = 0;
            while (numbers[which].field != field) which++;
            int64_t value = 0;
            for (int digit = 0; digit < numbers[which].most && text.len && text.at[0] >= '0' && text.at[0] <= '9'; digit++) {
                value = value * 10 + (text.at[0] - '0');
                text.at++;
                text.len--;
                read = true;
            }
            parts[numbers[which].slot] = value;
            whole |= field == 's';
        }
        if (!read) return false;
    }
    if (text.len) return false;
    if (whole) { *ms = parts[7] * 1000 + parts[6]; return true; }
    static const int most[] = {31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31};
    int64_t year = parts[0], month = parts[1], day = parts[2];
    bool leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    if (month < 1 || month > 12 || day < 1 || day > most[month - 1] + (leap && month == 2) || parts[3] > 23 || parts[4] > 59 || parts[5] > 59)
        return false;
    *ms = fgx_days_to(year, (int)month, (int)day) * FGX_DAY_MS + ((parts[3] * 60 + parts[4]) * 60 + parts[5]) * 1000 + parts[6];
    return true;
}
