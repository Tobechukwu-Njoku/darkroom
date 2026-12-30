use zune_core::{
    bit_depth::BitDepth,
    colorspace::{ColorCharacteristics, ColorPrimaries, ColorSpace, SingleColorPrimary},
    options::EncoderOptions,
};
use zune_jpegxl::JxlSimpleEncoder;

pub(super) fn encode(
    data: &[u8],
    options: EncoderOptions,
    transfer: ColorCharacteristics,
    p3: bool,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = JxlSimpleEncoder::new(data, options);
    encoder.set_color_characteristics(transfer);
    if p3 {
        let primary = |x, y| SingleColorPrimary {
            x,
            y,
            z: 1. - x - y,
        };
        encoder.set_color_primaries(ColorPrimaries {
            red: primary(0.68, 0.32),
            green: primary(0.265, 0.69),
            blue: primary(0.15, 0.06),
            white_point: primary(0.3127, 0.329),
        });
    }
    encoder.encode(&mut bytes).expect("synthetic still");
    bytes
}

pub(crate) fn blue(width: usize, height: usize) -> Vec<u8> {
    encode(
        &[0, 0, 255].repeat(width * height),
        EncoderOptions::new(width, height, ColorSpace::RGB, BitDepth::Eight),
        ColorCharacteristics::sRGB,
        false,
    )
}

pub(super) fn append(bytes: &mut Vec<u8>, tag: [u8; 4], data: &[u8]) {
    bytes.extend(
        u32::try_from(data.len() + 8)
            .expect("fixture size")
            .to_be_bytes(),
    );
    bytes.extend(tag);
    bytes.extend(data);
}

pub(super) fn container(data: &[u8], split: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    append(&mut bytes, *b"JXL ", b"\r\n\x87\n");
    append(&mut bytes, *b"ftyp", b"jxl \0\0\0\0jxl ");
    if split {
        append(&mut bytes, *b"jxlp", &[&[0; 4][..], &data[..3]].concat());
        append(
            &mut bytes,
            *b"jxlp",
            &[&[128, 0, 0, 1][..], &data[3..]].concat(),
        );
    } else {
        append(&mut bytes, *b"jxlc", data);
    }
    bytes
}

pub(crate) fn private_blue() -> Vec<u8> {
    let mut bytes = container(&blue(2500, 100), true);
    append(&mut bytes, *b"xml ", b"PRIVATE");
    bytes
}
