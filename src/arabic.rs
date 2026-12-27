#[derive(Clone, Copy, PartialEq, Eq)]
enum Join {
    None,
    Right,
    Dual,
    Transparent,
}

pub fn is_combining_mark(c: char) -> bool {
    matches!(c as u32, 0x064B..=0x065F | 0x0670 | 0x0300..=0x036F)
}

fn joining(c: char) -> Join {
    if is_combining_mark(c) {
        return Join::Transparent;
    }
    if c == '\u{0640}' {
        return Join::Dual;
    }
    match arabic_forms(c) {
        Some([_, 0, 0, 0]) => Join::None,
        Some([_, _, 0, 0]) => Join::Right,
        Some(_) => Join::Dual,
        None => Join::None,
    }
}

fn arabic_forms(c: char) -> Option<[u32; 4]> {
    Some(match c as u32 {
        0x0621 => [0xFE80, 0, 0, 0],
        0x0622 => [0xFE81, 0xFE82, 0, 0],
        0x0623 => [0xFE83, 0xFE84, 0, 0],
        0x0624 => [0xFE85, 0xFE86, 0, 0],
        0x0625 => [0xFE87, 0xFE88, 0, 0],
        0x0626 => [0xFE89, 0xFE8A, 0xFE8B, 0xFE8C],
        0x0627 => [0xFE8D, 0xFE8E, 0, 0],
        0x0628 => [0xFE8F, 0xFE90, 0xFE91, 0xFE92],
        0x0629 => [0xFE93, 0xFE94, 0, 0],
        0x062A => [0xFE95, 0xFE96, 0xFE97, 0xFE98],
        0x062B => [0xFE99, 0xFE9A, 0xFE9B, 0xFE9C],
        0x062C => [0xFE9D, 0xFE9E, 0xFE9F, 0xFEA0],
        0x062D => [0xFEA1, 0xFEA2, 0xFEA3, 0xFEA4],
        0x062E => [0xFEA5, 0xFEA6, 0xFEA7, 0xFEA8],
        0x062F => [0xFEA9, 0xFEAA, 0, 0],
        0x0630 => [0xFEAB, 0xFEAC, 0, 0],
        0x0631 => [0xFEAD, 0xFEAE, 0, 0],
        0x0632 => [0xFEAF, 0xFEB0, 0, 0],
        0x0633 => [0xFEB1, 0xFEB2, 0xFEB3, 0xFEB4],
        0x0634 => [0xFEB5, 0xFEB6, 0xFEB7, 0xFEB8],
        0x0635 => [0xFEB9, 0xFEBA, 0xFEBB, 0xFEBC],
        0x0636 => [0xFEBD, 0xFEBE, 0xFEBF, 0xFEC0],
        0x0637 => [0xFEC1, 0xFEC2, 0xFEC3, 0xFEC4],
        0x0638 => [0xFEC5, 0xFEC6, 0xFEC7, 0xFEC8],
        0x0639 => [0xFEC9, 0xFECA, 0xFECB, 0xFECC],
        0x063A => [0xFECD, 0xFECE, 0xFECF, 0xFED0],
        0x0641 => [0xFED1, 0xFED2, 0xFED3, 0xFED4],
        0x0642 => [0xFED5, 0xFED6, 0xFED7, 0xFED8],
        0x0643 => [0xFED9, 0xFEDA, 0xFEDB, 0xFEDC],
        0x0644 => [0xFEDD, 0xFEDE, 0xFEDF, 0xFEE0],
        0x0645 => [0xFEE1, 0xFEE2, 0xFEE3, 0xFEE4],
        0x0646 => [0xFEE5, 0xFEE6, 0xFEE7, 0xFEE8],
        0x0647 => [0xFEE9, 0xFEEA, 0xFEEB, 0xFEEC],
        0x0648 => [0xFEED, 0xFEEE, 0, 0],
        0x0649 => [0xFEEF, 0xFEF0, 0, 0],
        0x064A => [0xFEF1, 0xFEF2, 0xFEF3, 0xFEF4],
        _ => return None,
    })
}

fn lam_alef_ligature(alef: char) -> Option<[u32; 2]> {
    Some(match alef as u32 {
        0x0622 => [0xFEF5, 0xFEF6],
        0x0623 => [0xFEF7, 0xFEF8],
        0x0625 => [0xFEF9, 0xFEFA],
        0x0627 => [0xFEFB, 0xFEFC],
        _ => return None,
    })
}

pub fn has_arabic(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c as u32, 0x0600..=0x06FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF))
}

pub fn shape_arabic_forms(s: &str) -> String {
    shape(s, true)
}

pub fn shape_for_typing(s: &str) -> String {
    shape(s, false)
}

pub fn is_unshaped(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x0621..=0x063A | 0x0641..=0x064A))
}

fn shape(s: &str, ligatures: bool) -> String {
    if !has_arabic(s) {
        return s.to_owned();
    }
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    let mut out = String::with_capacity(s.len());
    let mut prev_joins_left = false;
    let mut i = 0;

    while i < n {
        let c = chars[i];
        if is_combining_mark(c) {
            out.push(c);
            i += 1;
            continue;
        }
        if ligatures && c == '\u{0644}' {
            let mut j = i + 1;
            while j < n && is_combining_mark(chars[j]) {
                j += 1;
            }
            if j < n {
                if let Some([isolated, final_form]) = lam_alef_ligature(chars[j]) {
                    let cp = if prev_joins_left { final_form } else { isolated };
                    out.push(char::from_u32(cp).unwrap_or(c));
                    for &mark in &chars[(i + 1)..j] {
                        out.push(mark);
                    }
                    prev_joins_left = false;
                    i = j + 1;
                    continue;
                }
            }
        }
        if c == '\u{0640}' {
            out.push(c);
            prev_joins_left = true;
            i += 1;
            continue;
        }
        if let Some([isolated, final_form, initial, medial]) = arabic_forms(c) {
            let mut j = i + 1;
            while j < n && is_combining_mark(chars[j]) {
                j += 1;
            }
            let next_joins_right =
                j < n && matches!(joining(chars[j]), Join::Right | Join::Dual);
            let can_join_left = initial != 0;
            let can_join_right = final_form != 0;
            let join_r = prev_joins_left && can_join_right;
            let join_l = next_joins_right && can_join_left;
            let cp = match (join_r, join_l) {
                (true, true) => medial,
                (true, false) => final_form,
                (false, true) => initial,
                (false, false) => isolated,
            };
            out.push(char::from_u32(cp).unwrap_or(c));
            prev_joins_left = can_join_left;
            i += 1;
            continue;
        }
        out.push(c);
        prev_joins_left = false;
        i += 1;
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bidi {
    Al,
    R,
    L,
    En,
    An,
    Es,
    Et,
    Cs,
    Ws,
    On,
}

struct Cluster {
    at: usize,
    len: usize,
    base: char,
    cls: Bidi,
    mirrored: bool,
}

fn bidi_class(c: char) -> Bidi {
    let cp = c as u32;
    if matches!(cp, 0x0660..=0x0669) {
        return Bidi::An;
    }
    if matches!(cp, 0x060C | 0x061B | 0x061F) {
        return Bidi::On;
    }
    if matches!(cp, 0x0600..=0x06FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF) {
        return Bidi::Al;
    }
    if matches!(cp, 0x0590..=0x05FF) {
        return Bidi::R;
    }
    if c.is_ascii_digit() {
        return Bidi::En;
    }
    if c.is_alphabetic() {
        return Bidi::L;
    }
    match c {
        '+' | '-' => Bidi::Es,
        '%' | '$' | '#' | '~' | '°' => Bidi::Et,
        ',' | '.' | ':' | '/' | '×' => Bidi::Cs,
        ' ' | '\t' => Bidi::Ws,
        _ => Bidi::On,
    }
}

fn mirror_char(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        _ => c,
    }
}

fn is_key_prefix(clusters: &[Cluster], end: usize) -> bool {
    let mut start = end;
    while start > 0 && clusters[start - 1].cls == Bidi::L {
        start -= 1;
    }
    let word: String = clusters[start..end].iter().map(|c| c.base).collect();
    matches!(word.as_str(), "Ctrl" | "Alt" | "Shift" | "Win")
}

pub fn left_to_right_text(s: &str) -> String {
    if !has_arabic(s) {
        return s.to_owned();
    }
    let shaped: Vec<char> = shape_arabic_forms(s).chars().collect();
    visual_order(&shaped)
        .into_iter()
        .map(|(i, mirrored)| if mirrored { mirror_char(shaped[i]) } else { shaped[i] })
        .collect()
}

pub fn visual_order(shaped: &[char]) -> Vec<(usize, bool)> {
    let mut clusters: Vec<Cluster> = Vec::with_capacity(shaped.len());
    for (at, &c) in shaped.iter().enumerate() {
        if is_combining_mark(c) {
            if let Some(last) = clusters.last_mut() {
                last.len += 1;
                continue;
            }
        }
        clusters.push(Cluster {
            at,
            len: 1,
            base: c,
            cls: bidi_class(c),
            mirrored: false,
        });
    }
    let n = clusters.len();

    for i in 0..n {
        if clusters[i].base == '%' && i + 1 < n && clusters[i + 1].cls == Bidi::L {
            let mut j = i + 1;
            while j < n && (clusters[j].cls == Bidi::L || clusters[j].cls == Bidi::En || clusters[j].base == '_') {
                j += 1;
            }
            if j < n && clusters[j].base == '%' {
                clusters[i].cls = Bidi::L;
            }
        }
        if matches!(clusters[i].base, '<' | '>')
            && i + 1 < n
            && clusters[i + 1].base == '='
        {
            let mut k = i + 2;
            while k < n && clusters[k].cls == Bidi::Ws {
                k += 1;
            }
            if k < n && clusters[k].cls == Bidi::En {
                for c in &mut clusters[i..k] {
                    c.cls = Bidi::Et;
                }
            }
        } else if clusters[i].base == '<' && i + 1 < n && clusters[i + 1].cls == Bidi::En {
            clusters[i].cls = Bidi::Et;
        }
        if clusters[i].base == '–'
            && i > 0
            && i + 1 < n
            && clusters[i - 1].cls == Bidi::En
            && clusters[i + 1].cls == Bidi::En
        {
            clusters[i].cls = Bidi::Cs;
        }
        if clusters[i].cls == Bidi::Ws
            && i > 0
            && i + 1 < n
            && matches!(clusters[i + 1].base, '+' | '-')
            && (i + 2 >= n || !matches!(clusters[i + 2].cls, Bidi::L | Bidi::En))
            && is_key_prefix(&clusters, i)
        {
            clusters[i].cls = Bidi::L;
            clusters[i + 1].cls = Bidi::L;
        }
    }

    for i in 1..n.saturating_sub(1) {
        let prev = clusters[i - 1].cls;
        let next = clusters[i + 1].cls;
        if matches!(clusters[i].cls, Bidi::Es | Bidi::Cs) && prev == Bidi::En && next == Bidi::En {
            clusters[i].cls = Bidi::En;
        } else if clusters[i].cls == Bidi::Cs && prev == Bidi::An && next == Bidi::An {
            clusters[i].cls = Bidi::An;
        }
    }

    let mut i = 0;
    while i < n {
        if clusters[i].cls == Bidi::Et {
            let start = i;
            while i < n && clusters[i].cls == Bidi::Et {
                i += 1;
            }
            let touches_en = (start > 0 && clusters[start - 1].cls == Bidi::En)
                || (i < n && clusters[i].cls == Bidi::En);
            if touches_en {
                for c in &mut clusters[start..i] {
                    c.cls = Bidi::En;
                }
            }
        } else {
            i += 1;
        }
    }

    for c in &mut clusters {
        if matches!(c.cls, Bidi::Es | Bidi::Et | Bidi::Cs) {
            c.cls = Bidi::On;
        }
    }

    let mut last_strong = Bidi::R;
    for c in &mut clusters {
        match c.cls {
            Bidi::L => last_strong = Bidi::L,
            Bidi::Al | Bidi::R => last_strong = Bidi::R,
            Bidi::En if last_strong == Bidi::L => c.cls = Bidi::L,
            _ => {}
        }
    }

    let mut i = 0;
    while i < n {
        if clusters[i].cls == Bidi::En {
            let start = i;
            while i < n && clusters[i].cls == Bidi::En {
                i += 1;
            }
            if i + 1 < n && clusters[i].cls == Bidi::Ws && clusters[i + 1].cls == Bidi::L {
                for c in &mut clusters[start..i] {
                    c.cls = Bidi::L;
                }
            }
        } else {
            i += 1;
        }
    }

    for c in &mut clusters {
        if c.cls == Bidi::Al {
            c.cls = Bidi::R;
        }
    }

    let mut stack: Vec<(usize, char)> = Vec::new();
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (idx, c) in clusters.iter().enumerate() {
        if c.cls != Bidi::On {
            continue;
        }
        match c.base {
            '(' => stack.push((idx, ')')),
            '[' => stack.push((idx, ']')),
            ')' | ']' => {
                if let Some(pos) = stack.iter().rposition(|&(_, want)| want == c.base) {
                    let (open, _) = stack.remove(pos);
                    stack.truncate(pos);
                    pairs.push((open, idx));
                }
            }
            _ => {}
        }
    }
    pairs.sort_by_key(|&(open, _)| open);
    for (open, close) in pairs {
        let mut has_r = false;
        let mut has_l = false;
        for c in &clusters[(open + 1)..close] {
            match c.cls {
                Bidi::R => has_r = true,
                Bidi::L => has_l = true,
                _ => {}
            }
        }
        let resolved = if has_r {
            Some(Bidi::R)
        } else if has_l {
            let mut ctx_dir = Bidi::R;
            for c in clusters[..open].iter().rev() {
                match c.cls {
                    Bidi::L => {
                        ctx_dir = Bidi::L;
                        break;
                    }
                    Bidi::R => {
                        ctx_dir = Bidi::R;
                        break;
                    }
                    _ => {}
                }
            }
            Some(ctx_dir)
        } else {
            None
        };
        if let Some(dir) = resolved {
            clusters[open].cls = dir;
            clusters[close].cls = dir;
        }
    }

    let mut i = 0;
    while i < n {
        if matches!(clusters[i].cls, Bidi::On | Bidi::Ws) {
            let start = i;
            while i < n && matches!(clusters[i].cls, Bidi::On | Bidi::Ws) {
                i += 1;
            }
            let prev = if start == 0 {
                Bidi::R
            } else if clusters[start - 1].cls == Bidi::L {
                Bidi::L
            } else {
                Bidi::R
            };
            let next = if i >= n {
                Bidi::R
            } else if clusters[i].cls == Bidi::L {
                Bidi::L
            } else {
                Bidi::R
            };
            let fill = if prev == next { prev } else { Bidi::R };
            for c in &mut clusters[start..i] {
                c.cls = fill;
            }
        } else {
            i += 1;
        }
    }

    let mut levels: Vec<u8> = clusters
        .iter()
        .map(|c| match c.cls {
            Bidi::L | Bidi::En | Bidi::An => 2,
            _ => 1,
        })
        .collect();

    for (c, &lvl) in clusters.iter_mut().zip(&levels) {
        if lvl == 1 {
            c.mirrored = mirror_char(c.base) != c.base;
        }
    }

    let mut i = 0;
    while i < n {
        if levels[i] >= 2 {
            let start = i;
            while i < n && levels[i] >= 2 {
                i += 1;
            }
            clusters[start..i].reverse();
            levels[start..i].reverse();
        } else {
            i += 1;
        }
    }
    clusters.reverse();

    clusters
        .iter()
        .flat_map(|c| (c.at..c.at + c.len).map(|i| (i, c.mirrored)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_keeps_one_form_per_letter() {
        let typed = "سجّل الكليبات لا";
        assert_eq!(shape_for_typing(typed).chars().count(), typed.chars().count());
        assert!(is_unshaped(typed));
        assert!(!is_unshaped(&shape_for_typing(typed)));
        assert!(!is_unshaped(&shape_arabic_forms(typed)));
    }

    #[test]
    fn non_arabic_text_passes_through_unchanged() {
        for s in ["Rewind", "H.264", "1080p 60fps", "Discord <20 MB", "Ctrl+Shift+S"] {
            assert_eq!(left_to_right_text(s), s);
        }
    }

    #[test]
    fn arabic_joining_and_lam_alef_ligature_produce_presentation_forms() {
        let shaped = shape_arabic_forms("سلام");
        let chars: Vec<char> = shaped.chars().collect();
        assert_eq!(chars, vec!['\u{FEB3}', '\u{FEFC}', '\u{FEE1}']);

        let isolated_la = shape_arabic_forms("لا");
        assert_eq!(isolated_la, "\u{FEFB}");

        let joined_la = shape_arabic_forms("بلا");
        assert_eq!(joined_la, "\u{FE91}\u{FEFC}");
    }

    #[test]
    fn diacritics_do_not_break_joining_and_stay_after_base_when_reordered() {
        let shaped = shape_arabic_forms("سجّل");
        let forms: Vec<char> = shaped.chars().collect();
        assert_eq!(forms, vec!['\u{FEB3}', '\u{FEA0}', '\u{0651}', '\u{FEDE}']);

        let visual = left_to_right_text("سجّل");
        let vis: Vec<char> = visual.chars().collect();
        assert_eq!(vis, vec!['\u{FEDE}', '\u{FEA0}', '\u{0651}', '\u{FEB3}']);
    }

    #[test]
    fn tatweel_joins_with_preceding_letter() {
        let shaped = shape_arabic_forms("لـ");
        let forms: Vec<char> = shaped.chars().collect();
        assert_eq!(forms, vec!['\u{FEDF}', '\u{0640}']);
    }

    #[test]
    fn mixed_ltr_runs_paths_numbers_and_brackets_preserve_order() {
        let desktop = left_to_right_text("الديسكتوب (DXGI / WGC)");
        assert!(desktop.starts_with("(DXGI / WGC) "));

        let env_path = left_to_right_text("التصديرات بتتحفظ في %APPDATA%\\Rewind\\exports وبتتنسخ على الـ Clipboard.");
        assert!(env_path.contains("%APPDATA%\\Rewind\\exports"));
        assert!(env_path.contains("Clipboard"));
        assert!(env_path.starts_with(".Clipboard"));

        let cqp = left_to_right_text("CQP (~18–20) بيخلي الحركة السريعة واضحة");
        assert!(cqp.ends_with(" CQP (~18–20)"));

        let fps = left_to_right_text("التسجيل اتحوّل لـ 60 fps");
        assert!(fps.starts_with("60 fps "));

        let range = left_to_right_text("كمّل تسجيل 5–15 ثانية");
        assert!(range.contains("5–15"));

        let le = left_to_right_text("قصّه لـ <= 10 دقايق");
        assert!(le.contains("<= 10"));

        let mouse = left_to_right_text("خليك دايس على الزرار ده أو Mouse 3/4/5 عشان تسجل المايك");
        assert!(mouse.contains("Mouse 3/4/5"));

        let keys = left_to_right_text("التلقائي بيتظبط على شاشتك. Ctrl + و Ctrl - شغالين كمان");
        assert!(keys.contains("Ctrl +"));
        assert!(keys.contains("Ctrl -"));

        let lang_label = left_to_right_text("العربية (مصري)");
        let expected: String = shape_arabic_forms("العربية (مصري)").chars().rev().collect();
        assert_eq!(lang_label, expected.replace(')', "<").replace('(', ")").replace('<', "("));
    }
}
