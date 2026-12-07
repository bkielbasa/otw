//! The decoders against reference decodings (Pillow's BCn decoder, for
//! pseudo-random blocks: every BC7 mode twice, BC1's three-colour mode,
//! BC3's and BC4's six-value mode), and hand-made blocks.

use super::*;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap()).collect()
}

/// (format, block, RGBA8 of its 16 texels as Pillow decodes them).
const REFERENCE: &[(u32, &str, &str)] = &[
    (BC1_UNORM, "a58820120f58de4f", "39340dff39340dff8c1429ff8c1429ff8c1429ff62241bff104500ff104500ff62241bff39340dff104500ff39340dff39340dff39340dff8c1429ff104500ff"),
    (BC1_UNORM, "1020304022427dec", "310284ff210084ff310284ff210084ff310284ff210084ff210084ff420484ff420484ff0000000000000000420484ff210084ff00000000310284ff00000000"),
    (BC1_UNORM, "84390a3fd5cc75c9", "39e352ff39e352ff39e352ff00000000393021ff00000000393021ff0000000039e352ff39e352ff0000000039e352ff39e352ff398939ff393021ff00000000"),
    (BC2_UNORM, "c8761872a848464b9af88e41f5d37afa", "42307388423073cc812594668125947781259488ff10d6114230732281259477c01ab588c01ab5aa8125948842307344c01ab566c01ab544812594bb81259444"),
    (BC2_UNORM, "a45d8adc853286c89baf788fa55e5e18", "8cefc6448cefc6aaa2f1d6dda2f1d655a2f1d6aa97f0ce888cefc6cc8cefc6dda2f1d65597f0ce888cefc6228cefc633adf3de66a2f1d6888cefc688adf3decc"),
    (BC3_UNORM, "d16489be3ed2a2dddf8e30ede4b4ebd7", "8cdbff64efa68464adc9d6c1ceb7ad738cdbffb1efa68492ceb7ad73adc9d664ceb7adc1adc9d6c1adc9d6b1ceb7ad64ceb7adc1efa684b1efa68473ceb7ad83"),
    (BC3_UNORM, "1ec8b27ea5bd292fad16f277b77bc785", "52f1864073ff940052f1864031e478ff52f186ff31e4784052f186c873ff94a652f186a673ff94ff10d76b0052f1868473ff944073ff940010d76b6231e478c8"),
    (BC4_UNORM, "e3cdc120897dc9ea", "cdcdcdffe3e3e3ffdcdcdcffe3e3e3ffdfdfdfffdfdfdfffdfdfdfffd9d9d9ffd6d6d6ffd0d0d0ffd6d6d6ffd9d9d9ffd9d9d9ffd6d6d6ffdfdfdfffd0d0d0ff"),
    (BC4_UNORM, "28dcc6c85d464fb7", "000000ff282828ff707070ff949494ff949494ff707070ffffffffff4c4c4cff000000ff282828ffb8b8b8ffffffffff949494ff000000ffb8b8b8ffb8b8b8ff"),
    (BC5_UNORM, "59bbca1125b6e6b69ae0065d08cc68ba", "6c0000ffbb9a00ffffc400ff590000ffbbd200ff6c9a00ffbba800ffbb9a00ff00c400ff00e000ff6cb600ff80c400ff000000ffa7c400ffa70000ffa7d200ff"),
    (BC7_UNORM, "a734cf2a14774b689cf469ba804f73b4", "662d2eff5c8b6cff5e995eff5c8b6cff968341ff5a1829ff63b542ff546097ffadad4aff8a6e3cff80b6d5ff89a8a2ff7d5737ff89a8a2ff80b6d5ff939a6cff"),
    (BC7_UNORM, "45e13b75f72583a3991b42817b6def07", "a5b5c6ff77b593ff8eb5acffa5b5c6ffa424d5ff2eb543ff00b510ffeebbd2ffa061d1ffa424d5ffdb3fc8ffe99dcfffa510d6ffa510d6fff7f7d6fff7f7d6ff"),
    (BC7_UNORM, "86f14187a8a8bf1cd2bec7d7e20f5262", "afa067ff659544ff1e8b22ff4e9239ff92c5beffbedfb9ffa7d2bcff87bfbfff1e8b22ffc7a372ff659544ff659544ffbedfb9ffbedfb9ffa7d2bcffc8e5b8ff"),
    (BC7_UNORM, "4224d7fa8574bc2235c6d15ed4c71a06", "93168bff7b3b62ff7b3b62ff724a52ffc8499dff80346aff8a257bff724a52ffd260a5ffdc79adffe690b5ff77435affb51c8dffefa6bdffb51c8dffb51c8dff"),
    (BC7_UNORM, "44c962e1c8d96c023535c1b52285c734", "219c4aff477b60ff63b510ff459257ff459257ff63b510ff3900d6ff94ad52ff94ad52ff3900d6ff477b60ff348c55ff477b60ff477b60ff459257ff63b510ff"),
    (BC7_UNORM, "ccf77eb2925bd07770ba28fa392c7c9d", "de8c8fffde2973ffad73efffad73efffde2973ffde5a80ff7b428cff7b428cffde2973ffde2973ff838063ff8cc139ffde5a80ffde2973ffad73efff7f79b3ff"),
    (BC7_UNORM, "f8ac9a34832b2dab6d4e8551f4099b9a", "6d833fff84ac46ff9ad24eff9ad24eff575d37ff6d833fff575d37ff84ac46ff6d833fff9ad24eff575d37ff6d833fff4a661eff0c6a46ff68640aff4a661eff"),
    (BC7_UNORM, "68d3a37b5fe929f38bcd6d4e86b18833", "d266c7fff664dafff664daffb983caffd266c7ffe94bc5ff7dfd39ffa5cb6efff664daffb983caffe94bc5ffa5cb6eff7dfd39fff664daffa29eccffe94bc5ff"),
    (BC7_UNORM, "7041864a14e3cf1196f109338d25d9c1", "363e3031363e4d316677a54294ad4d520808862166776942080886210808a52194adc2526677a5420808a52194ada5520808c2216677864294ad305294adde52"),
    (BC7_UNORM, "f0c9d8eb8d190252398368f8206bb3aa", "4ab59af738bb9a6946b69adb3cba9a8531bd933146b68ddb4ab58df746b68ddb3fb89aa338bb866938bb936946b68ddb3fb893a338bb9a6943b79abf38bb9369"),
    (BC7_UNORM, "60455fe037bc675a59f02ccb105722f5", "9902878b997eef7c8355cd819902878b5602878b8355cd81837eef7c832ba9866c55cd81992ba9866c2ba9869955cd81832ba986832ba9865655cd81562ba986"),
    (BC7_UNORM, "207bfb67b8ccd613688e784ff9385a16", "f73e97f5f456a053ed87b304f73e9704ed87b3f5f456a053f73e9704f456a0f5f73e9753ed87b353ed87b3a6f06faaa6ed87b353f456a0a6f06faaa6f06faaf5"),
    (BC7_UNORM, "c0804e67e0eef5452e4e69047a95559c", "3743d5c21265c1e56d13f2912058c8d84636ddb5304ad1c92058c8d80274b8f44f2ee2ad3743d5c22752ccd14636ddb52752ccd12752ccd15d21e9a04636ddb5"),
    (BC7_UNORM, "40022c1e00fccb59d83247799c95ac9a", "1fa743c45422dab514c324c71ab534c5317977bf1fa743c43c5d97bc317977bf4e30cab73c5d97bc259953c23c5d97bc4e30cab7434cabba434cabba3c5d97bc"),
    (BC7_UNORM, "80293d6a66217f0eb3be55a7c513ea65", "818f8c70a2cbcb795d504b669afbaa9a818f8c705d504b6655969eae55969eae6cb7a2a783daa6a15d504b663c140c5d6cb7a2a7818f8c705d504b66818f8c70"),
    (BC7_UNORM, "80a38c8f14b214b45b547b1940a562bd", "922882aa922882aa3d54537e3d54537e8d23a2af922882aa5c56989d5c56989d5c56989d7959dbba8d23a2af8f2592ad5c56989d205110618a20b2b28d23a2af"),
];

#[test]
fn blocks_decode_as_the_reference_decoder_does() {
    for &(format, block, expected) in REFERENCE {
        let (block, expected) = (hex(block), hex(expected));
        let texels = decode(format, &block);
        for (i, texel) in texels.iter().enumerate() {
            let got: Vec<i32> = texel.iter().map(|c| (c * 255.0).round() as i32).collect();
            let mut want: Vec<i32> = expected[i * 4..i * 4 + 4].iter().map(|&b| i32::from(b)).collect();
            // Pillow decodes BC4 as grey; Direct3D reads it as red alone.
            if matches!(format, BC4_UNORM | BC4_SNORM) {
                want = vec![want[0], 0, 0, 255];
            }
            // BC7 is integer arithmetic: exact. BC1-BC5 interpolate in
            // floats here (as Direct3D specifies), in integers in Pillow.
            let tolerance = if format == BC7_UNORM { 0 } else { 1 };
            for c in 0..4 {
                assert!(
                    (got[c] - want[c]).abs() <= tolerance,
                    "format {format} block {:02x?} texel {i}: {got:?} != {want:?}",
                    &block
                );
            }
        }
    }
}

#[test]
fn every_bc7_mode_is_covered() {
    let modes: Vec<u32> = REFERENCE.iter().filter(|r| r.0 == BC7_UNORM).map(|r| hex(r.1)[0].trailing_zeros()).collect();
    for mode in 0..8 {
        assert!(modes.contains(&mode), "mode {mode}");
    }
}

#[test]
fn a_reserved_bc7_mode_is_transparent_black() {
    let mut block = [0x5Au8; 16];
    block[0] = 0;
    assert_eq!(decode(BC7_UNORM, &block), [[0.0; 4]; 16]);
}

/// A BC7 mode 6 block of one colour: endpoints of 7 bits and a P-bit.
fn bc7_mode6(rgba7: [u32; 4], p: u32) -> [u8; 16] {
    let mut v: u128 = 1 << 6;
    let mut at = 7;
    for c in rgba7 {
        v |= u128::from(c) << at;
        v |= u128::from(c) << (at + 7);
        at += 14;
    }
    v |= u128::from(p) << 63 | u128::from(p) << 64;
    v.to_le_bytes()
}

#[test]
fn bc7_endpoints_take_their_p_bits() {
    let texels = bc7_bytes(&bc7_mode6([127, 0, 64, 127], 1));
    assert!(texels.iter().all(|t| *t == [255, 1, 129, 255]), "{:?}", texels[0]);
    let texels = bc7_bytes(&bc7_mode6([127, 0, 64, 127], 0));
    assert!(texels.iter().all(|t| *t == [254, 0, 128, 254]), "{:?}", texels[0]);
}

#[test]
fn bc1_has_three_colours_and_transparency_when_its_endpoints_are_ordered_so() {
    // c0 = white, c1 = black; indices 0, 1, 2, 3 in the first row.
    let four = [0xFF, 0xFF, 0x00, 0x00, 0b1110_0100, 0, 0, 0];
    let t = decode(BC1_UNORM, &four);
    assert_eq!(t[0], [1.0, 1.0, 1.0, 1.0]);
    assert_eq!(t[1], [0.0, 0.0, 0.0, 1.0]);
    assert!((t[2][0] - 2.0 / 3.0).abs() < 1e-6 && t[2][3] == 1.0);
    assert!((t[3][0] - 1.0 / 3.0).abs() < 1e-6);
    // Swapped: three colours, the fourth transparent black.
    let three = [0x00, 0x00, 0xFF, 0xFF, 0b1110_0100, 0, 0, 0];
    let t = decode(BC1_UNORM, &three);
    assert!((t[2][1] - 0.5).abs() < 1e-6 && t[2][3] == 1.0);
    assert_eq!(t[3], [0.0; 4]);
    // BC3's colour block has four colours whatever the order.
    let mut bc3 = [0u8; 16];
    bc3[0] = 0xFF;
    bc3[1] = 0xFF;
    bc3[8..16].copy_from_slice(&three);
    let t = decode(BC3_UNORM, &bc3);
    assert!((t[3][0] - 2.0 / 3.0).abs() < 1e-6 && t[3][3] == 1.0, "{:?}", t[3]);
}

#[test]
fn signed_bc4_and_bc5() {
    // e0 = 127 (1.0) > e1 = -127 (-1.0): eight values; -128 reads as -1.
    let block = [0x7F, 0x81, 0b1000_1000, 0, 0, 0, 0, 0];
    let t = decode(BC4_SNORM, &block);
    assert_eq!(t[0][0], 1.0);
    assert_eq!(t[1][0], -1.0);
    assert!((t[2][0] - 5.0 / 7.0).abs() < 1e-6, "{}", t[2][0]);
    let six = [0x80, 0x10, 0b0000_0110, 0, 0, 0, 0, 0];
    let t = decode(BC4_SNORM, &six);
    assert_eq!(t[0][0], -1.0); // index 6 of the six-value mode: -1
    assert_eq!(t[1][0], -1.0); // e0 = -128 clamped
    let mut bc5 = [0u8; 16];
    bc5[0] = 0x7F;
    bc5[8] = 0x81;
    bc5[9] = 0x81;
    let t = decode(BC5_SNORM, &bc5);
    assert_eq!(t[5], [1.0, -1.0, 0.0, 1.0]);
}

#[test]
fn srgb_blocks_are_linear_to_shaders() {
    // BC1 of one colour: 565 red 16/31 (about 0.52 sRGB).
    let c: u16 = 16 << 11;
    let block = [c as u8, (c >> 8) as u8, c as u8, (c >> 8) as u8, 0, 0, 0, 0];
    let unorm = decode(BC1_UNORM, &block)[0][0];
    let srgb = decode(BC1_UNORM_SRGB, &block)[0][0];
    assert!((unorm - 16.0 / 31.0).abs() < 1e-6);
    assert!((srgb - 0.2307).abs() < 0.01, "{srgb}");
    assert_eq!(decode(BC1_UNORM_SRGB, &block)[0][3], 1.0);
}

#[test]
fn images_are_decoded_block_by_block_with_partial_blocks_cut() {
    // 6 x 5 texels: 2 x 2 blocks of BC4, each block one value.
    let mut data = Vec::new();
    for value in [10u8, 20, 30, 40] {
        data.extend([value, value, 0, 0, 0, 0, 0, 0]);
    }
    let image = decode_image(BC4_UNORM, &data, 6, 5, 1);
    assert_eq!(image.len(), 30);
    let at = |x: usize, y: usize| (image[y * 6 + x][0] * 255.0).round() as u8;
    assert_eq!((at(0, 0), at(3, 3), at(4, 0), at(5, 3), at(0, 4), at(5, 4)), (10, 10, 20, 20, 30, 40));
}

#[test]
fn block_sizes() {
    assert_eq!(block_bytes(BC1_UNORM), Some(8));
    assert_eq!(block_bytes(BC4_SNORM), Some(8));
    assert_eq!(block_bytes(BC2_UNORM_SRGB), Some(16));
    assert_eq!(block_bytes(BC3_TYPELESS), Some(16));
    assert_eq!(block_bytes(BC5_UNORM), Some(16));
    assert_eq!(block_bytes(BC7_UNORM_SRGB), Some(16));
    assert_eq!(block_bytes(28), None);
    assert_eq!(block_bytes(95), None); // BC6H is not decoded
}
