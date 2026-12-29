//! Checks the modeled environment kit against the colliders and walkways it dresses.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ashbound::arena::scenery::{
    MAX_LOOSE_RUBBLE_HEIGHT, Placement, SCENERY_MODELS, WALL_FACE_RADIUS, arena_placements,
    pillar_placements, rubble_placements, wall_ivy_anchors, wall_placements,
};
use ashbound::arena::sky::{DUSK_SUN_DIRECTION, HDRI_AZIMUTH_ALIGN_RAD};
use ashbound::arena::{ARENA_RADIUS, PILLAR_HEIGHT, PILLAR_RADIUS, pillar_positions};
use ashbound::world::level::{LevelDef, StoneKind};
use bevy::asset::RenderAssetUsages;
use bevy::image::{CompressedImageFormats, Image, ImageSampler, ImageType};
use bevy::prelude::*;
use serde_json::Value;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn model_file(name: &str) -> PathBuf {
    root().join(format!("assets/models/environment/{name}.glb"))
}

/// Vertex positions of each primitive of the first mesh in a kit file.
fn primitives(name: &str) -> Vec<Vec<Vec3>> {
    let bytes = std::fs::read(model_file(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    assert_eq!(&bytes[..4], b"glTF", "{name} must be binary glTF");
    let json: Value = serde_json::from_slice(&bytes[20..20 + word(12)]).unwrap();
    let bin = 20 + word(12) + 8;
    let index = |v: &Value| v.as_u64().unwrap_or(0) as usize;
    json["meshes"][0]["primitives"]
        .as_array()
        .unwrap()
        .iter()
        .map(|primitive| {
            let accessor = &json["accessors"][index(&primitive["attributes"]["POSITION"])];
            let view = &json["bufferViews"][index(&accessor["bufferView"])];
            let start = bin + index(&view["byteOffset"]) + index(&accessor["byteOffset"]);
            let stride = view["byteStride"].as_u64().unwrap_or(12) as usize;
            (0..index(&accessor["count"]))
                .map(|i| {
                    let at = start + i * stride;
                    let float = |o: usize| f32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
                    Vec3::new(float(at), float(at + 4), float(at + 8))
                })
                .collect()
        })
        .collect()
}

fn load_models(placed: &[Placement]) -> BTreeMap<&'static str, Vec<Vec3>> {
    let mut models = BTreeMap::new();
    for piece in placed {
        models
            .entry(piece.model)
            .or_insert_with(|| primitives(piece.model).concat());
    }
    models
}

fn flat_radius(p: Vec3) -> f32 {
    Vec2::new(p.x, p.z).length()
}

#[test]
fn the_kit_is_complete_and_its_licenses_are_recorded() {
    let dir = root().join("assets/models/environment");
    let licenses = std::fs::read_to_string(dir.join("LICENSES.md")).unwrap();
    for name in SCENERY_MODELS {
        assert!(!primitives(name).is_empty(), "{name}");
        assert!(
            licenses.contains(&format!("`{name}.glb`")),
            "{name} license"
        );
    }
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "glb") {
            let stem = path.file_stem().unwrap().to_str().unwrap();
            assert!(SCENERY_MODELS.contains(&stem), "{stem} ships but is unused");
        }
    }
    let sky = std::fs::read_to_string(root().join("assets/environment/LICENSES.md")).unwrap();
    assert!(sky.contains("`dusk_sky.hdr`") && sky.contains("CC0"));
}

#[test]
fn walls_stand_on_the_faces_of_their_colliders() {
    let walls = wall_placements();
    assert_eq!(walls.len(), 22, "every segment except the two gates");
    let models = load_models(&walls);
    for wall in &walls {
        let points: Vec<Vec3> = models[wall.model]
            .iter()
            .map(|&p| wall.transform.transform_point(p))
            .collect();
        // Within reach of the player, the face matches the collider to a hand's width.
        let face = wall.transform.rotation * Vec3::Z;
        let nearest = points
            .iter()
            .filter(|p| p.y < 1.8)
            .map(|p| p.dot(face))
            .fold(f32::INFINITY, f32::min);
        assert!(
            (nearest - WALL_FACE_RADIUS).abs() < 0.2,
            "{} face at {nearest:.2} m, collider at {WALL_FACE_RADIUS:.2} m",
            wall.model
        );
    }
}

#[test]
fn pillars_match_their_colliders() {
    let pillars = pillar_placements();
    let models = load_models(&pillars);
    for (pillar, at) in pillars.iter().zip(pillar_positions()) {
        assert_eq!(pillar.transform.translation, at);
        let points: Vec<Vec3> = models[pillar.model]
            .iter()
            .map(|&p| pillar.transform.transform_point(p) - at)
            .collect();
        let top = points.iter().map(|p| p.y).fold(0.0, f32::max);
        assert!(top >= PILLAR_HEIGHT - 0.6, "{} is {top:.2} m", pillar.model);
        let shaft = points
            .iter()
            .filter(|p| (1.6..4.0).contains(&p.y))
            .map(|p| flat_radius(*p))
            .fold(0.0, f32::max);
        assert!(
            (shaft - PILLAR_RADIUS).abs() < 0.2,
            "{} shaft radius {shaft:.2} m",
            pillar.model
        );
    }
}

#[test]
fn rubble_without_colliders_stays_low_and_out_of_the_fight() {
    let rubble = rubble_placements();
    let models = load_models(&rubble);
    assert!(rubble.iter().filter(|r| r.loose).count() > 40);
    for piece in &rubble {
        for &p in &models[piece.model] {
            let p = piece.transform.transform_point(p);
            let r = flat_radius(p);
            assert!(r > 12.5, "{} reaches the duel circle", piece.model);
            assert!(
                !(p.x.abs() < 2.6 && p.z.abs() > 18.0 && p.y > 0.05),
                "{} blocks a gateway at {p}",
                piece.model
            );
            if r < WALL_FACE_RADIUS - 0.9 {
                assert!(
                    p.y <= MAX_LOOSE_RUBBLE_HEIGHT + 0.02,
                    "{} stands {:.2} m tall in the open",
                    piece.model,
                    p.y
                );
            }
        }
    }
}

#[test]
fn neighboring_pillars_and_walls_differ() {
    for placed in [pillar_placements(), wall_placements()] {
        for pair in placed.windows(2) {
            assert!(
                pair[0].model != pair[1].model
                    || pair[0].transform.scale != pair[1].transform.scale,
                "{} repeats",
                pair[0].model
            );
        }
    }
}

#[test]
fn wall_ivy_hangs_on_intact_walls() {
    let anchors = wall_ivy_anchors();
    assert!(anchors.len() >= 8);
    for ivy in anchors {
        let r = flat_radius(ivy.translation);
        assert!((WALL_FACE_RADIUS - 0.1..WALL_FACE_RADIUS + 0.3).contains(&r));
        let inward = ivy.rotation * Vec3::Z;
        assert!(inward.dot(-ivy.translation.with_y(0.0).normalize()) > 0.95);
    }
}

#[test]
fn distant_scenery_stays_off_the_arena_and_the_walkways() {
    let level = LevelDef::embedded();
    let walkable: Vec<_> = level
        .solids()
        .filter(|s| s.stone != StoneKind::Wall)
        .collect();
    for p in primitives("vista").concat() {
        assert!(
            flat_radius(p) > ARENA_RADIUS || p.y < 0.0,
            "vista inside the arena at {p}"
        );
        for solid in &walkable {
            let local = solid.transform.rotation.inverse() * (p - solid.transform.translation);
            let half = solid.size * 0.5;
            let above = local.y - half.y;
            assert!(
                local.x.abs() > half.x || local.z.abs() > half.z || !(0.02..3.0).contains(&above),
                "vista stands on a walkway at {p}"
            );
        }
    }
}

#[test]
fn every_placed_model_ships_and_is_finite() {
    for piece in arena_placements() {
        assert!(SCENERY_MODELS.contains(&piece.model));
        assert!(piece.transform.is_finite());
    }
}

/// The sun light has to come from the bright break in the shipped sky.
#[test]
fn sunlight_matches_the_brightest_part_of_the_sky() {
    let bytes = std::fs::read(root().join("assets/environment/dusk_sky.hdr")).unwrap();
    let sky = Image::from_buffer(
        &bytes,
        ImageType::Extension("hdr"),
        CompressedImageFormats::NONE,
        false,
        ImageSampler::Default,
        RenderAssetUsages::default(),
    )
    .unwrap();
    let (w, h) = (sky.width() as usize, sky.height() as usize);
    let texels = sky.data.as_ref().unwrap();
    let mut lit: Vec<(f32, Vec3)> = Vec::with_capacity(w * h / 2);
    for y in 0..h / 2 {
        let lat = (0.5 - y as f32 / h as f32) * std::f32::consts::PI;
        for x in 0..w {
            let at = (y * w + x) * 16;
            let channel =
                |c: usize| f32::from_le_bytes(texels[at + c * 4..][..4].try_into().unwrap());
            let lum = 0.2126 * channel(0) + 0.7152 * channel(1) + 0.0722 * channel(2);
            let lon = (x as f32 / w as f32 - 0.5) * std::f32::consts::TAU - HDRI_AZIMUTH_ALIGN_RAD;
            let dir = Vec3::new(lat.cos() * lon.cos(), lat.sin(), lat.cos() * lon.sin());
            lit.push((lum, dir));
        }
    }
    lit.sort_by(|a, b| b.0.total_cmp(&a.0));
    let brightest: Vec3 = lit[..lit.len() / 500].iter().map(|(l, d)| *d * *l).sum();
    let off = brightest
        .normalize()
        .angle_between(DUSK_SUN_DIRECTION.normalize())
        .to_degrees();
    assert!(off < 12.0, "sun is {off:.1} deg from the bright clouds");
}
