//! Only formatted, allowlisted fields from the primary image reach the viewer.
use std::fs::File;

use exif::{Exif, In, Tag, Value};

use super::inspection;

pub(super) fn settings(file: &File) -> String {
    let Ok(inspection::Metadata {
        exif: Some(data), ..
    }) = inspection::extract(file)
    else {
        return String::new();
    };
    let field = |tag| data.get_field(tag, In::PRIMARY).map(|f| &f.value);
    [
        field(Tag::Model).and_then(model),
        field(Tag::LensModel).and_then(model),
        field(Tag::FocalLength)
            .and_then(number)
            .map(|n| format!("{n} mm")),
        field(Tag::FNumber)
            .and_then(number)
            .map(|n| format!("f/{n}")),
        field(Tag::ExposureTime).and_then(shutter),
        iso(&data).map(|n| format!("ISO {n}")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

fn model(value: &Value) -> Option<String> {
    let Value::Ascii(parts) = value else {
        return None;
    };
    let (name, padding) = parts.split_first()?;
    if !padding.iter().all(Vec::is_empty) || !name.iter().all(|b| matches!(b, b' '..=b'~')) {
        return None;
    }
    let name = std::str::from_utf8(name).ok()?.trim();
    (!name.is_empty() && name.len() <= 80).then(|| name.to_owned())
}

fn ratio(value: &Value) -> Option<(u32, u32)> {
    let Value::Rational(values) = value else {
        return None;
    };
    let [v] = values.as_slice() else { return None };
    (v.num > 0 && v.denom > 0).then_some((v.num, v.denom))
}

fn number(value: &Value) -> Option<String> {
    let (n, d) = ratio(value)?;
    let n = f64::from(n) / f64::from(d);
    (0.01..=100_000.).contains(&n).then(|| {
        format!("{n:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    })
}

fn shutter(value: &Value) -> Option<String> {
    let (n, d) = ratio(value)?;
    if n >= d {
        number(value).map(|seconds| format!("{seconds} s"))
    } else if d.is_multiple_of(n) {
        Some(format!("1/{} s", d / n))
    } else {
        Some(format!("{n}/{d} s"))
    }
}

fn iso(data: &Exif) -> Option<u32> {
    if let Some(Value::Short(values)) = data
        .get_field(Tag::PhotographicSensitivity, In::PRIMARY)
        .map(|f| &f.value)
        && let &[n @ 1..=65534] = values.as_slice()
    {
        return Some(u32::from(n));
    }
    // 65535 signals that the sensitivity may need the wider ISO Speed tag.
    let Value::Long(values) = &data.get_field(Tag::ISOSpeed, In::PRIMARY)?.value else {
        return None;
    };
    let &[n] = values.as_slice() else { return None };
    (n > 0).then_some(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_accepts_padding_but_never_extra_text_or_binary_data() {
        let padded = Value::Ascii(vec![b"  Model A  ".to_vec(), vec![]]);
        assert_eq!(model(&padded).as_deref(), Some("Model A"));
        for invalid in [
            Value::Ascii(vec![b"Model A".to_vec(), b"PRIVATE".to_vec()]),
            Value::Ascii(vec![vec![b'x'; 81]]),
            Value::Ascii(vec![vec![0xff]]),
            Value::Undefined(b"PRIVATE".to_vec(), 0),
        ] {
            assert_eq!(model(&invalid), None);
        }
    }
}
