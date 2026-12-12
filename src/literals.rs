//! Interpret a single integral token without trying to evaluate expressions.
//! Unsized fill patterns and four-state values have no unique integer value.
use super::*;
use views::{copy, finish, row};
use vtcode_extension_api::language::Row;

fn format_value(label: &str, value: String) -> Row {
    let mut r = row("number", value.clone(), label, None);
    r.actions.push(copy(&format!("{label} value"), value));
    r
}

fn rows(text: &str) -> Option<Vec<Row>> {
    if text.len() > 256 || !text.starts_with(|c: char| c.is_ascii_digit() || c == '\'') {
        return None;
    }
    let token = text.replace('_', "").to_ascii_lowercase();
    let mut signed = false;
    let (size, radix, digits) = if let Some((size, rest)) = token.split_once('\'') {
        if size.is_empty() && matches!(rest, "0" | "1" | "x" | "z") {
            return Some(vec![
                row("number", text, "fill", None),
                row("info", "Width from context", "", None),
            ]);
        }
        let size = if size.is_empty() {
            None
        } else {
            Some(size.parse::<usize>().ok()?)
        };
        let rest = if let Some(rest) = rest.strip_prefix('s') {
            signed = true;
            rest
        } else {
            rest
        };
        let base = match rest.as_bytes().first()? {
            b'h' => 16,
            b'd' => 10,
            b'o' => 8,
            b'b' => 2,
            _ => return None,
        };
        (size, base, &rest[1..])
    } else {
        (None, 10, token.as_str())
    };
    if size == Some(0) || digits.is_empty() {
        return None;
    }
    let caption = size.map_or_else(|| "unsized".into(), |w| format!("{w} bits"));
    let mut result = vec![row("number", text, caption, None)];
    if digits.contains(['x', 'z']) {
        if !digits
            .chars()
            .all(|c| matches!(c, 'x' | 'z') || c.is_digit(radix))
        {
            return None;
        }
        if digits.contains('x') {
            result.push(row("info", "Unknown bits", "X", None));
        }
        if digits.contains('z') {
            result.push(row("info", "High impedance", "Z", None));
        }
        return Some(result);
    }
    let n = u128::from_str_radix(digits, radix).ok()?;
    let width = size.unwrap_or((128 - n.leading_zeros() as usize).max(32));
    if width > 128 {
        return None;
    }
    let bits = n & (u128::MAX >> (128 - width));
    let hex = format!("{:01$X}", bits, width.div_ceil(4));
    let binary = format!("{bits:0width$b}");
    if signed {
        let v = ((bits << (128 - width)) as i128) >> (128 - width);
        result.push(format_value("signed", v.to_string()));
    }
    result.push(format_value("decimal", bits.to_string()));
    result.push(format_value("hex", format!("0x{hex}")));
    result.push(format_value("binary", binary));
    result.push(row("info", "Set bits", bits.count_ones().to_string(), None));
    if n != bits {
        result.push(row("warning", "High bits truncated", "", None));
    }
    Some(result)
}

pub(super) fn describe(text: &str, method: &str) -> Option<Value> {
    let rows = rows(text)?;
    if method == "textDocument/hover" {
        let content = rows
            .iter()
            .map(|r| format!("{}  {}", r.label, r.detail))
            .collect::<Vec<_>>()
            .join("\n");
        Some(json!({"contents":content,"vtcodeRows":rows}))
    } else {
        Some(finish(rows))
    }
}
