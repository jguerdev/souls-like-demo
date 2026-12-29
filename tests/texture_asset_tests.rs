//! Checks the shipped KTX2 texture sets and the foliage atlas layout without a GPU.

use std::path::Path;

use ashbound::arena::foliage::{
    FoliageCard, build_grass_tuft_mesh, build_hanging_ivy_vine_mesh, build_withered_fern_mesh,
    make_foliage_card_images,
};
use bevy::image::ImageSampler;
use bevy::mesh::{Mesh, VertexAttributeValues};

const VK_FORMAT_R8_UNORM: u32 = 9;
const VK_FORMAT_BC5_UNORM: u32 = 141;
const VK_FORMAT_BC7_UNORM: u32 = 145;
const VK_FORMAT_BC7_SRGB: u32 = 146;

/// Texture sets the game loads, with the longest side of each.
const TEXTURE_SETS: [(&str, u32); 14] = [
    ("floor", 2048),
    ("pillars", 2048),
    ("dark_stone", 2048),
    ("metal", 1024),
    ("cloth", 1024),
    ("leather", 1024),
    ("wood", 1024),
    ("foliage", 2048),
    ("banner", 2048),
    ("fort_wall", 2048),
    ("fort_trim", 1024),
    ("cliff", 1024),
    ("rock", 1024),
    ("statue", 1024),
];

/// `(vk_format, width, height, mip_levels)` from a KTX2 header.
fn read_ktx2_header(rel_path: &str) -> (u32, u32, u32, u32) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/textures")
        .join(rel_path);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert_eq!(&bytes[1..7], b"KTX 20", "{rel_path} must be KTX2");
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    (word(12), word(20), word(24), word(40))
}

#[test]
fn shipped_texture_sets_are_complete_compressed_and_fully_mipmapped() {
    for (set, longest_side) in TEXTURE_SETS {
        for (map, format) in [
            ("diffuse", VK_FORMAT_BC7_SRGB),
            ("normal", VK_FORMAT_BC5_UNORM),
            ("arm", VK_FORMAT_BC7_UNORM),
        ] {
            let name = format!("{set}/{map}.ktx2");
            let (vk_format, width, height, levels) = read_ktx2_header(&name);
            assert_eq!(vk_format, format, "{name} format");
            assert!(width.is_power_of_two() && height.is_power_of_two());
            assert_eq!(width.max(height), longest_side, "{name} size");
            assert_eq!(levels, longest_side.ilog2() + 1, "{name} mip chain");
        }
    }
    let (format, width, _, levels) = read_ktx2_header("floor/depth.ktx2");
    assert_eq!(
        (format, levels),
        (VK_FORMAT_R8_UNORM, width.ilog2() + 1),
        "parallax depth map"
    );
}

#[test]
fn every_texture_set_has_its_source_and_license_recorded() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/textures");
    let licenses = std::fs::read_to_string(root.join("LICENSES.md")).unwrap();
    for entry in std::fs::read_dir(&root).unwrap() {
        let entry = entry.unwrap();
        if entry.path().is_dir() {
            let folder = entry.file_name().into_string().unwrap();
            assert!(
                licenses.contains(&format!("`{folder}/`")),
                "assets/textures/{folder} is missing from LICENSES.md"
            );
        }
    }
}

fn uvs(mesh: &Mesh) -> Vec<[f32; 2]> {
    match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
        Some(VertexAttributeValues::Float32x2(uvs)) => uvs.clone(),
        other => panic!("expected 2D UVs, found {other:?}"),
    }
}

#[test]
fn foliage_cards_stay_in_their_atlas_column_with_roots_at_v_zero() {
    for (card, mesh) in [
        (FoliageCard::Grass, build_grass_tuft_mesh(0.42, 0.5, 4, 1)),
        (FoliageCard::Fern, build_withered_fern_mesh(0.7, 0.5, 7, 3)),
        (FoliageCard::Ivy, build_hanging_ivy_vine_mesh(0.58, 2.5, 5)),
    ] {
        let (left, right) = card.u_range();
        let uvs = uvs(&mesh);
        assert!(
            uvs.iter().all(|uv| (left..=right).contains(&uv[0])),
            "{card:?} samples outside its column"
        );
        // The wind shader reads v as the distance from the root, so it must span 0 to 1.
        let min_v = uvs.iter().map(|uv| uv[1]).fold(f32::INFINITY, f32::min);
        let max_v = uvs.iter().map(|uv| uv[1]).fold(0.0, f32::max);
        assert_eq!((min_v, max_v), (0.0, 1.0), "{card:?}");
    }
}

#[test]
fn foliage_columns_cover_the_atlas_without_overlap() {
    let mut edge = 0.0;
    for card in FoliageCard::ALL {
        let (left, right) = card.u_range();
        assert_eq!(left, edge);
        assert!(right > left);
        edge = right;
    }
    assert_eq!(edge, 1.0);
}

#[test]
fn fallback_foliage_atlas_is_rooted_at_the_first_row() {
    let (albedo, _) = make_foliage_card_images();
    let width = albedo.width() as usize;
    let height = albedo.height() as usize;
    let data = albedo.data.as_ref().unwrap();
    let opaque = |row: usize| {
        (0..width)
            .filter(|x| data[(row * width + x) * 4 + 3] > 107)
            .count()
    };
    assert!(
        opaque(8) > opaque(height - 8) * 2,
        "blades must be widest at v = 0, where the mesh is rooted"
    );
    assert!(matches!(albedo.sampler, ImageSampler::Descriptor(_)));
}
