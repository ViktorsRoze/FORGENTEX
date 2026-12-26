//! Upper and lower case, as Unicode has it and Rust's `to_uppercase` and
//! `to_lowercase` give it: a letter may become several, and a Greek capital
//! sigma at the end of a word becomes `ς`. The tables are made from Rust's
//! own when a program that needs them is built.

use std::sync::OnceLock;

/// The C function `lib_str_to_upper` or `lib_str_to_lower`, and its table.
pub(super) fn code(upper: bool) -> String {
    let name = if upper { "upper" } else { "lower" };
    let mut rows = String::new();
    let mut count = 0;
    for ch in every_char().filter(|ch| !ch.is_ascii()) {
        let mapped: Vec<char> = match upper {
            true => ch.to_uppercase().collect(),
            false => ch.to_lowercase().collect(),
        };
        if mapped == [ch] {
            continue;
        }
        let part = |index: usize| mapped.get(index).map_or(0, |ch| u32::from(*ch));
        rows.push_str(&format!(
            "{{{},{{{},{},{}}}}},",
            u32::from(ch),
            part(0),
            part(1),
            part(2)
        ));
        count += 1;
        if count % 8 == 0 {
            rows.push('\n');
        }
    }
    let sigma = match upper {
        true => String::new(),
        false => {
            let (cased, skipped) = around_sigma();
            format!(
                "static const uint32_t fgx_cased[][2] = {{{}}};\nstatic const uint32_t fgx_case_skipped[][2] = {{{}}};\n{SIGMA}",
                ranges(cased),
                ranges(skipped)
            )
        }
    };
    CASE.replace("@NAME@", name)
        .replace("@ROWS@", &rows)
        .replace("@SIGMA@", &sigma)
        .replace("@FROM@", if upper { "a" } else { "A" })
        .replace("@TO@", if upper { "z" } else { "Z" })
        .replace("@BY@", if upper { "-32" } else { "+32" })
        .replace(
            "@FINAL@",
            match upper {
                true => "",
                false => "if (code == 0x3a3) { len += fgx_encode(fgx_ends_word(text, at, at + size) ? 0x3c2 : 0x3c3, to + len); at += size; continue; }",
            },
        )
}

fn every_char() -> impl Iterator<Item = char> {
    (0..=0x10ffff).filter_map(char::from_u32)
}

/// The characters a sigma's neighbours are looked at by: the ones with case,
/// and the ones looked past. Rust keeps both to itself, so they are found by
/// what it does with a sigma before each.
fn around_sigma() -> &'static (Vec<u32>, Vec<u32>) {
    static FOUND: OnceLock<(Vec<u32>, Vec<u32>)> = OnceLock::new();
    FOUND.get_or_init(|| {
        let (mut cased, mut skipped) = (Vec::new(), Vec::new());
        let mut text = String::new();
        let mut inside = |ch: char, after: &str| {
            text.clear();
            text.push_str("aΣ");
            text.push(ch);
            text.push_str(after);
            text.to_lowercase().starts_with("aσ")
        };
        for ch in every_char() {
            if inside(ch, "") {
                cased.push(u32::from(ch));
            } else if inside(ch, "a") {
                skipped.push(u32::from(ch));
            }
        }
        (cased, skipped)
    })
}

pub(super) fn ranges(codes: &[u32]) -> String {
    let mut out = String::new();
    let mut open: Option<(u32, u32)> = None;
    for code in codes {
        open = match open {
            Some((from, to)) if to + 1 == *code => Some((from, *code)),
            Some((from, to)) => {
                out.push_str(&format!("{{{from},{to}}},"));
                Some((*code, *code))
            }
            None => Some((*code, *code)),
        };
    }
    if let Some((from, to)) = open {
        out.push_str(&format!("{{{from},{to}}}"));
    }
    out
}

const SIGMA: &str = r#"
FGX bool fgx_in_ranges(uint32_t code, const uint32_t ranges[][2], size_t count) {
    size_t low = 0;
    while (low < count) {
        size_t middle = low + (count - low) / 2;
        if (code > ranges[middle][1]) low = middle + 1;
        else if (code < ranges[middle][0]) count = middle;
        else return true;
    }
    return false;
}
#define FGX_IN(code, ranges) fgx_in_ranges(code, ranges, sizeof(ranges) / sizeof(ranges[0]))
/* Whether a letter is before what is at `start` and none after `end`. */
FGX bool fgx_ends_word(fgx_str text, size_t start, size_t end) {
    bool before = false;
    while (start > 0) {
        do start--; while (((uint8_t)text.at[start] & 0xc0) == 0x80);
        uint32_t code = fgx_decode(text.at + start);
        if (FGX_IN(code, fgx_case_skipped)) continue;
        before = FGX_IN(code, fgx_cased);
        break;
    }
    while (before && end < text.len) {
        uint32_t code = fgx_decode(text.at + end);
        end += fgx_char_len(text.at + end);
        if (FGX_IN(code, fgx_case_skipped)) continue;
        return !FGX_IN(code, fgx_cased);
    }
    return before;
}
"#;

const CASE: &str = r#"
static const struct { uint32_t from, to[3]; } fgx_@NAME@[] = {
@ROWS@
};
@SIGMA@
FGX fgx_str lib_str_to_@NAME@(fgx_str text) {
    fgx_buffer out = {0};
    if (!text.len) return FGX_TEXT("");
    /* A letter becomes at most three, of three bytes each. */
    char *to = fgx_room(&out, text.len * 9);
    size_t len = 0;
    for (size_t at = 0; at < text.len;) {
        char ch = text.at[at];
        if ((uint8_t)ch < 0x80) {
            to[len++] = ch >= '@FROM@' && ch <= '@TO@' ? (char)(ch @BY@) : ch;
            at++;
            continue;
        }
        uint32_t code = fgx_decode(text.at + at);
        size_t size = fgx_char_len(text.at + at), low = 0, high = sizeof fgx_@NAME@ / sizeof fgx_@NAME@[0];
        @FINAL@
        while (low < high) {
            size_t middle = low + (high - low) / 2;
            if (fgx_@NAME@[middle].from < code) low = middle + 1;
            else high = middle;
        }
        if (low < sizeof fgx_@NAME@ / sizeof fgx_@NAME@[0] && fgx_@NAME@[low].from == code) {
            for (int part = 0; part < 3 && fgx_@NAME@[low].to[part]; part++) len += fgx_encode(fgx_@NAME@[low].to[part], to + len);
        } else {
            memcpy(to + len, text.at + at, size);
            len += size;
        }
        at += size;
    }
    out.len = len;
    return fgx_finish(&out);
}
"#;
