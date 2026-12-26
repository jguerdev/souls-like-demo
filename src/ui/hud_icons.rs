use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

/// High-resolution square pixel dimension for all procedural Dark Souls–style HUD equipment icons,
/// ensuring razor-sharp anti-aliased silhouettes at 3× slot sizes and up to 160% HUD UI scale.
pub const HUD_ICON_SIZE: u32 = 256;

/// Pre-generated RGBA8 texture handles for the bottom-right Dark Souls equipment HUD cluster.
#[derive(Resource, Debug, Clone)]
pub struct HudEquipmentIcons {
    pub shield: Handle<Image>,
    pub prayer_filled: Handle<Image>,
    pub prayer_empty: Handle<Image>,
    pub battleaxe: Handle<Image>,
}

/// Evaluates signed distance to a line segment `ab` in 2D.
fn sd_segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let denom = ba.length_squared().max(1e-6);
    let h = (pa.dot(ba) / denom).clamp(0.0, 1.0);
    (pa - ba * h).length()
}

/// Evaluates signed distance to an axis-aligned rounded box centered at `center` with half-size `half`.
fn sd_rounded_box(p: Vec2, center: Vec2, half: Vec2, radius: f32) -> f32 {
    let q = (p - center).abs() - half + Vec2::splat(radius);
    q.max(Vec2::ZERO).length() + q.x.max(q.y).min(0.0) - radius
}

/// Smoothstep interpolation from `edge0` to `edge1`.
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Alpha-composites foreground RGBA (`[0..1]`) over destination RGBA (`[0..1]`).
fn blend_over(dst: [f32; 4], src: [f32; 4]) -> [f32; 4] {
    let sa = src[3].clamp(0.0, 1.0);
    let da = dst[3].clamp(0.0, 1.0);
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-5 {
        return [0.0; 4];
    }
    let inv = 1.0 / out_a;
    [
        (src[0] * sa + dst[0] * da * (1.0 - sa)) * inv,
        (src[1] * sa + dst[1] * da * (1.0 - sa)) * inv,
        (src[2] * sa + dst[2] * da * (1.0 - sa)) * inv,
        out_a,
    ]
}

/// Converts normalized RGBA floats `[0..1]` into clamped `u8` RGBA bytes.
fn rgba_to_u8(c: [f32; 4]) -> [u8; 4] {
    [
        (c[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

/// Packages a `HUD_ICON_SIZE x HUD_ICON_SIZE` RGBA8 buffer into a clamped, linearly filtered sRGB [`Image`].
fn make_icon_image(data: Vec<u8>) -> Image {
    let mut img = Image::new(
        Extent3d {
            width: HUD_ICON_SIZE,
            height: HUD_ICON_SIZE,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        address_mode_w: ImageAddressMode::ClampToEdge,
        ..ImageSamplerDescriptor::linear()
    });
    img
}

/// Evaluates an approximate signed distance for a classic medieval Heater Shield in normalized
/// `[-1, 1]^2` icon coordinates (`-Y` = top, `+Y` = bottom).
fn sd_heater_shield(p: Vec2) -> f32 {
    let top_y = -0.74 + 0.055 * (p.x * p.x);
    let d_top = top_y - p.y;
    let d_bot = p.y - 0.80;

    // Upper parallel cheeks transitioning smoothly into a pointed Gothic lower curve
    let t = ((p.y + 0.74) / 1.54).clamp(0.0, 1.0);
    let half_w = if t < 0.34 {
        0.64 - 0.04 * (t / 0.34)
    } else {
        let u = (t - 0.34) / 0.66;
        (0.60 * (1.0 - u.powf(1.62))).max(0.0)
    };
    let d_side = p.x.abs() - half_w;

    d_top.max(d_bot).max(d_side)
}

/// Generates a crisp procedural RGBA8 **Paladin Heater Shield** icon: beveled metallic silver
/// plate silhouette with dark-iron rim, diagonal brushed sheen, and inlaid golden Paladin cross.
pub fn build_heater_shield_icon() -> Image {
    let size = HUD_ICON_SIZE as usize;
    let mut data = vec![0_u8; size * size * 4];
    let aa = 2.4 / HUD_ICON_SIZE as f32;

    for py in 0..size {
        for px in 0..size {
            let p = Vec2::new(
                ((px as f32 + 0.5) / size as f32) * 2.0 - 1.0,
                ((py as f32 + 0.5) / size as f32) * 2.0 - 1.0,
            );
            let mut col = [0.0_f32; 4];

            // Soft contact drop shadow behind shield
            let d_shadow = sd_heater_shield(p - Vec2::new(0.03, 0.05));
            let shadow_a = (1.0 - smoothstep(-0.02, 0.14, d_shadow)) * 0.45;
            col = blend_over(col, [0.02, 0.02, 0.03, shadow_a]);

            let d_outer = sd_heater_shield(p);
            let mask_outer = 1.0 - smoothstep(-aa, aa, d_outer);
            if mask_outer > 0.001 {
                // Dark forged iron outer border + bright beveled steel trim
                let rim_light = ((-p.x * 0.55 - p.y * 0.72) * 0.5 + 0.5).clamp(0.0, 1.0);
                let rim_rgb = [
                    0.26 + 0.24 * rim_light,
                    0.28 + 0.24 * rim_light,
                    0.33 + 0.26 * rim_light,
                ];
                col = blend_over(col, [rim_rgb[0], rim_rgb[1], rim_rgb[2], mask_outer]);

                // Inner metallic silver shield plate
                let d_inner = d_outer + 0.095;
                let mask_inner = 1.0 - smoothstep(-aa, aa, d_inner);
                if mask_inner > 0.001 {
                    let ridge = 1.0 - (p.x.abs() * 0.42).clamp(0.0, 0.35);
                    let diag_sheen = (-(p.x * 0.72 + p.y * 0.58 - 0.12).powi(2) * 14.0).exp();
                    let top_grad = (0.5 - p.y * 0.42).clamp(0.15, 1.0);
                    let steel_r = (0.42 * top_grad + 0.24 * ridge + 0.24 * diag_sheen).min(0.95);
                    let steel_g = (0.45 * top_grad + 0.25 * ridge + 0.25 * diag_sheen).min(0.96);
                    let steel_b = (0.51 * top_grad + 0.27 * ridge + 0.27 * diag_sheen).min(0.99);
                    col = blend_over(col, [steel_r, steel_g, steel_b, mask_inner]);

                    // Subtle dark engraved inner hairline groove
                    let groove = 1.0 - smoothstep(0.0, 0.032, (d_inner + 0.04).abs());
                    col = blend_over(col, [0.10, 0.11, 0.14, groove * mask_inner * 0.55]);

                    // Golden Paladin cross emblem (with flared heraldic arms and dark bronze bevel)
                    let v_half = 0.072 + 0.022 * smoothstep(0.25, 0.55, (p.y + 0.06).abs());
                    let h_half = 0.072 + 0.022 * smoothstep(0.22, 0.48, p.x.abs());
                    let d_cross_v =
                        sd_rounded_box(p, Vec2::new(0.0, -0.04), Vec2::new(v_half, 0.46), 0.02);
                    let d_cross_h =
                        sd_rounded_box(p, Vec2::new(0.0, -0.17), Vec2::new(0.36, h_half), 0.02);
                    let d_cross = d_cross_v.min(d_cross_h);

                    let cross_outline = (1.0 - smoothstep(-aa, aa, d_cross - 0.028)) * mask_inner;
                    col = blend_over(col, [0.22, 0.14, 0.04, cross_outline * 0.78]);

                    let cross_mask = (1.0 - smoothstep(-aa, aa, d_cross)) * mask_inner;
                    if cross_mask > 0.001 {
                        let gold_hi = ((-p.x * 0.4 - p.y * 0.8) * 0.5 + 0.5).clamp(0.0, 1.0);
                        let center_gem =
                            1.0 - smoothstep(0.04, 0.12, (p - Vec2::new(0.0, -0.17)).length());
                        let g_r = (0.76 + 0.22 * gold_hi + 0.08 * center_gem).min(1.0);
                        let g_g = (0.56 + 0.28 * gold_hi + 0.12 * center_gem).min(0.96);
                        let g_b = (0.16 + 0.22 * gold_hi + 0.18 * center_gem).min(0.75);
                        col = blend_over(col, [g_r, g_g, g_b, cross_mask]);
                    }
                }

                // Bright specular upper-left bevel catchlight
                let bevel = (1.0 - smoothstep(0.0, 0.045, (d_outer + 0.035).abs()))
                    * smoothstep(-0.2, 0.9, -p.x * 0.65 - p.y * 0.75);
                col = blend_over(col, [0.95, 0.97, 1.0, bevel * 0.55]);
            }

            let idx = (py * size + px) * 4;
            data[idx..idx + 4].copy_from_slice(&rgba_to_u8(col));
        }
    }

    make_icon_image(data)
}

/// Evaluates signed distance to one mirrored half (`ax = |x|`) of slender clasped praying hands
/// pressed palm-to-palm along `x = 0.0`, with tapered fingertips at `y = -0.36`, curved palm
/// cheeks, and heels meeting at `y = 0.36`.
fn sd_praying_hand_half(p: Vec2) -> f32 {
    let q = Vec2::new(p.x.abs(), p.y);
    // Slender tapered fingers rising straight to a graceful fingertip apex
    let t_f = ((q.y + 0.36) / 0.44).clamp(0.0, 1.0);
    let r_f = 0.045 + 0.088 * t_f.powf(0.75);
    let d_fingers = sd_segment(q, Vec2::new(0.028, -0.33), Vec2::new(0.095, 0.08)) - r_f;

    // Rounded palm body & heel curving gently down to the wrist join
    let t_p = ((q.y - 0.02) / 0.38).clamp(0.0, 1.0);
    let r_p = 0.125 - 0.018 * t_p;
    let d_palm = sd_segment(q, Vec2::new(0.095, 0.06), Vec2::new(0.165, 0.34)) - r_p;

    // Subtle secondary outer finger contour step for unmistakable hand anatomy
    let d_outer_finger = sd_segment(q, Vec2::new(0.095, -0.22), Vec2::new(0.155, 0.06)) - 0.056;

    // Smooth-min union of fingers + palm for organic silhouette
    let k = 0.045;
    let h = (0.5 + 0.5 * (d_palm - d_fingers) / k).clamp(0.0, 1.0);
    let d_main = d_palm * (1.0 - h) + d_fingers * h - k * h * (1.0 - h);
    let h2 = (0.5 + 0.5 * (d_outer_finger - d_main) / 0.03).clamp(0.0, 1.0);
    let d_hand = d_outer_finger * (1.0 - h2) + d_main * h2 - 0.03 * h2 * (1.0 - h2);

    // Keep the outer cuff separation clean below the heels of the palms
    d_hand.max(p.y - 0.43)
}

/// Evaluates signed distance to two distinctly separated outward-angled Paladin gauntlet cuffs
/// (`/ \`) emerging from the left and right wrists, leaving a clean open arch underneath.
fn sd_prayer_gauntlet_cuffs(p: Vec2) -> f32 {
    let q = Vec2::new(p.x.abs(), p.y);
    let a = Vec2::new(0.19, 0.35);
    let b = Vec2::new(0.49, 0.74);
    let ba = b - a;
    let t = ((q - a).dot(ba) / ba.length_squared()).clamp(0.0, 1.0);
    let radius = 0.095 + 0.038 * t;
    sd_segment(q, a, b) - radius
}

/// Generates a crisp procedural RGBA8 **Paladin Prayer** icon: unmistakable clasped praying hands
/// with two outward-angled armored gauntlet cuffs backed by a radiant sanctuary halo and hallowed
/// cross — rendered in **warm ivory-gold** (`filled = true`, charges remaining) or a **dimmed
/// weathered slate silhouette** (`filled = false`, when `charges == 0`).
pub fn build_prayer_icon(filled: bool) -> Image {
    let size = HUD_ICON_SIZE as usize;
    let mut data = vec![0_u8; size * size * 4];
    let aa = 2.4 / HUD_ICON_SIZE as f32;
    let halo_center = Vec2::new(0.0, -0.18);

    for py in 0..size {
        for px in 0..size {
            let p = Vec2::new(
                ((px as f32 + 0.5) / size as f32) * 2.0 - 1.0,
                ((py as f32 + 0.5) / size as f32) * 2.0 - 1.0,
            );
            let mut col = [0.0_f32; 4];

            // 1. Radiant sanctuary aura, delicate halo ring, and subtle divine rays (filled only)
            let rel_halo = p - halo_center;
            let halo_r = rel_halo.length();
            if filled {
                let soft_aura = (1.0 - smoothstep(0.06, 0.88, halo_r)) * 0.42;
                col = blend_over(col, [1.0, 0.78, 0.30, soft_aura]);

                // 8 subtle golden sanctuary light rays radiating from behind the clasped hands
                let ang = rel_halo.y.atan2(rel_halo.x);
                let ray_wave = (ang * 8.0).cos().max(0.0).powf(4.5);
                let ray_radial =
                    smoothstep(0.16, 0.32, halo_r) * (1.0 - smoothstep(0.42, 0.84, halo_r));
                col = blend_over(col, [1.0, 0.89, 0.54, ray_wave * ray_radial * 0.38]);

                // Crisp circular sanctuary halo ring framing the upper hands & cross
                let d_ring = (halo_r - 0.54).abs() - 0.020;
                let ring_mask = 1.0 - smoothstep(-aa, aa, d_ring);
                if ring_mask > 0.001 {
                    let top_glow = (0.68 - rel_halo.y * 0.45).clamp(0.32, 1.0);
                    col = blend_over(col, [0.98, 0.85, 0.44, ring_mask * 0.76 * top_glow]);
                }
            } else {
                // Dim weathered halo outline when out of charges
                let d_ring = (halo_r - 0.54).abs() - 0.016;
                let ring_mask = 1.0 - smoothstep(-aa, aa, d_ring);
                if ring_mask > 0.001 {
                    col = blend_over(col, [0.28, 0.29, 0.32, ring_mask * 0.30]);
                }
            }

            // 2. Hallowed sanctuary cross crowning above the pressed fingertips
            let d_cross_v = sd_rounded_box(p, Vec2::new(0.0, -0.60), Vec2::new(0.036, 0.19), 0.014);
            let d_cross_h = sd_rounded_box(p, Vec2::new(0.0, -0.64), Vec2::new(0.14, 0.035), 0.014);
            let d_cross = d_cross_v.min(d_cross_h);
            let cross_outline = 1.0 - smoothstep(-aa, aa, d_cross - 0.018);
            if cross_outline > 0.001 {
                let oc = if filled {
                    [0.22, 0.14, 0.04, cross_outline * 0.72]
                } else {
                    [0.06, 0.07, 0.08, cross_outline * 0.65]
                };
                col = blend_over(col, oc);
            }
            let cross_mask = 1.0 - smoothstep(-aa, aa, d_cross);
            if cross_mask > 0.001 {
                let hi = ((-p.x * 0.5 - (p.y + 0.60) * 1.1) * 0.5 + 0.5).clamp(0.0, 1.0);
                let c = if filled {
                    [
                        (0.86 + 0.14 * hi).min(1.0),
                        (0.70 + 0.25 * hi).min(0.98),
                        (0.30 + 0.34 * hi).min(0.85),
                    ]
                } else {
                    [0.25 + 0.09 * hi, 0.26 + 0.09 * hi, 0.29 + 0.10 * hi]
                };
                col = blend_over(col, [c[0], c[1], c[2], cross_mask]);
            }

            // 3. Soft contact drop shadow behind hands & separated angled gauntlet cuffs
            let p_sh = p - Vec2::new(0.03, 0.045);
            let d_sh = sd_praying_hand_half(p_sh).min(sd_prayer_gauntlet_cuffs(p_sh));
            let sh_a = (1.0 - smoothstep(-0.02, 0.12, d_sh)) * 0.46;
            col = blend_over(col, [0.02, 0.02, 0.03, sh_a]);

            // 4. Separated outward-angled armored Paladin gauntlet cuffs (rendered beneath hands)
            let d_cuffs = sd_prayer_gauntlet_cuffs(p);
            let cuff_outline = 1.0 - smoothstep(-aa, aa, d_cuffs - 0.022);
            if cuff_outline > 0.001 {
                col = blend_over(col, [0.06, 0.06, 0.08, cuff_outline * 0.82]);
            }
            let cuff_mask = 1.0 - smoothstep(-aa, aa, d_cuffs);
            if cuff_mask > 0.001 {
                let q = Vec2::new(p.x.abs(), p.y);
                let axis = Vec2::new(0.30, 0.39).normalize();
                let perp = Vec2::new(-axis.y, axis.x);
                let along = (q - Vec2::new(0.19, 0.35)).dot(axis);
                let across = (q - Vec2::new(0.19, 0.35)).dot(perp);
                let cyl = (0.58 - across * 3.8).clamp(0.0, 1.0);
                let cuff_rgb = if filled {
                    [0.32 + 0.34 * cyl, 0.34 + 0.34 * cyl, 0.40 + 0.36 * cyl]
                } else {
                    [0.15 + 0.11 * cyl, 0.16 + 0.11 * cyl, 0.19 + 0.12 * cyl]
                };
                col = blend_over(col, [cuff_rgb[0], cuff_rgb[1], cuff_rgb[2], cuff_mask]);

                // Gilded Paladin wrist trim band wrapping each cuff near the hand join
                let trim_band = 1.0 - smoothstep(0.028, 0.052, (along - 0.085).abs());
                if trim_band > 0.001 {
                    let b_rgb = if filled {
                        [0.74 + 0.24 * cyl, 0.56 + 0.24 * cyl, 0.18 + 0.18 * cyl]
                    } else {
                        [0.24 + 0.08 * cyl, 0.24 + 0.08 * cyl, 0.26 + 0.08 * cyl]
                    };
                    col = blend_over(col, [b_rgb[0], b_rgb[1], b_rgb[2], trim_band * cuff_mask]);
                }
            }

            // 5. Clasped Praying Hands (pressed palms, sculpted thumbs, finger seams & center cleft)
            let d_hands = sd_praying_hand_half(p);
            let hands_outline = 1.0 - smoothstep(-aa, aa, d_hands - 0.024);
            if hands_outline > 0.001 {
                let border_c = if filled {
                    [0.22, 0.15, 0.06, hands_outline * 0.88]
                } else {
                    [0.06, 0.07, 0.09, hands_outline * 0.85]
                };
                col = blend_over(col, border_c);
            }

            let hands_mask = 1.0 - smoothstep(-aa, aa, d_hands);
            if hands_mask > 0.001 {
                let q = Vec2::new(p.x.abs(), p.y);
                let palm_round = (1.0 - ((q.x - 0.09) / 0.18).powi(2)).clamp(0.0, 1.0);
                let top_light = (0.64 - p.y * 0.62 - p.x * 0.34).clamp(0.16, 1.0);
                let rim_sheen = (1.0 - (-d_hands / 0.075).clamp(0.0, 1.0)).powf(1.65);

                // Sculpted front-facing thumb pad resting along the lower-inner edge of each hand
                let d_thumb =
                    sd_segment(q, Vec2::new(0.068, 0.29), Vec2::new(0.082, -0.02)) - 0.044;
                let thumb_mask = (1.0 - smoothstep(-0.015, 0.032, d_thumb)) * hands_mask;
                let thumb_crease = (1.0 - smoothstep(0.0, 0.024, (d_thumb + 0.006).abs()))
                    * smoothstep(0.05, 0.10, q.x)
                    * hands_mask;

                // Subtle finger separation grooves on the outer upper fingers
                let d_f1 = sd_segment(q, Vec2::new(0.075, -0.24), Vec2::new(0.115, 0.02));
                let d_f2 = sd_segment(q, Vec2::new(0.125, -0.14), Vec2::new(0.168, 0.10));
                let finger_groove = ((1.0 - smoothstep(0.006, 0.022, d_f1))
                    .max(1.0 - smoothstep(0.006, 0.022, d_f2)))
                    * hands_mask;

                let shade =
                    (0.42 + 0.36 * top_light + 0.18 * palm_round + 0.12 * thumb_mask).min(1.0);
                let hand_rgb = if filled {
                    [
                        (0.72 * shade + 0.28 * rim_sheen + 0.08).min(1.0),
                        (0.61 * shade + 0.25 * rim_sheen + 0.06).min(0.97),
                        (0.41 * shade + 0.18 * rim_sheen + 0.04).min(0.86),
                    ]
                } else {
                    [
                        0.21 * shade + 0.10 * rim_sheen,
                        0.22 * shade + 0.10 * rim_sheen,
                        0.25 * shade + 0.12 * rim_sheen,
                    ]
                };
                col = blend_over(col, [hand_rgb[0], hand_rgb[1], hand_rgb[2], hands_mask]);

                // Sculpted thumb & finger contour crease shading
                let crease_col = if filled {
                    [
                        0.34,
                        0.23,
                        0.09,
                        (thumb_crease * 0.52 + finger_groove * 0.42).min(0.68),
                    ]
                } else {
                    [
                        0.08,
                        0.09,
                        0.11,
                        (thumb_crease * 0.55 + finger_groove * 0.45).min(0.68),
                    ]
                };
                col = blend_over(col, crease_col);

                // Crisp central cleft seam separating the left and right pressed palms & fingertips
                let d_seam = sd_segment(p, Vec2::new(0.0, -0.34), Vec2::new(0.0, 0.40));
                let seam_mask = (1.0 - smoothstep(0.009, 0.026, d_seam)) * hands_mask;
                let seam_col = if filled {
                    [0.24, 0.16, 0.06, seam_mask * 0.86]
                } else {
                    [0.05, 0.06, 0.08, seam_mask * 0.88]
                };
                col = blend_over(col, seam_col);

                // Warm sanctuary catchlight running along the left fingertips & thumb ridge
                if filled {
                    let d_hi = sd_segment(p, Vec2::new(-0.055, -0.26), Vec2::new(-0.105, 0.14));
                    let hi_a = (1.0 - smoothstep(0.012, 0.045, d_hi)) * hands_mask;
                    col = blend_over(col, [1.0, 0.96, 0.82, hi_a * 0.46]);
                }
            }

            let idx = (py * size + px) * 4;
            data[idx..idx + 4].copy_from_slice(&rgba_to_u8(col));
        }
    }

    make_icon_image(data)
}

/// Evaluates the bearded battleaxe blade SDF in shaft-aligned local space (`u` along haft from
/// pommel `-1` to head `+1`, `v` perpendicular: `+v` toward the bearded cutting edge).
fn sd_bearded_axe_blade(uv: Vec2) -> f32 {
    // Sweeping bearded crescent blade spanning `u in [0.06, 0.72]`, curving outward to `v = 0.58`
    let arc_center = Vec2::new(0.42, -0.02);
    let d_outer_arc = (uv - arc_center).length() - 0.56;

    // Upper neck cutout & lower beard sweep
    let d_upper_cut = -(uv - Vec2::new(0.76, 0.34)).length() + 0.24;
    let d_lower_cut = -(uv - Vec2::new(0.02, 0.28)).length() + 0.26;

    // Keep blade strictly on the cutting side of the haft (`v >= 0.02`) and bounded in `u`
    let d_min_v = 0.02 - uv.y;
    let d_min_u = 0.02 - uv.x;
    let d_max_u = uv.x - 0.74;

    d_outer_arc
        .max(d_upper_cut)
        .max(d_lower_cut)
        .max(d_min_v)
        .max(d_min_u)
        .max(d_max_u)
}

/// Generates a crisp procedural RGBA8 **Paladin Bearded Battleaxe** icon: diagonal dark hardwood
/// haft with golden collar/pommel, forged steel socket, rear poll spike, and razor-beveled
/// crescent bearded steel blade.
pub fn build_battleaxe_icon() -> Image {
    let size = HUD_ICON_SIZE as usize;
    let mut data = vec![0_u8; size * size * 4];
    let aa = 2.4 / HUD_ICON_SIZE as f32;

    // Diagonal shaft basis from bottom-left (-0.68, 0.68) to top-right (0.62, -0.62)
    let axis_u = Vec2::new(1.0, -1.0).normalize();
    let axis_v = Vec2::new(1.0, 1.0).normalize(); // points down-right (bearded cutting edge)
    let to_uv = |p: Vec2| Vec2::new(p.dot(axis_u), p.dot(axis_v));

    for py in 0..size {
        for px in 0..size {
            let p = Vec2::new(
                ((px as f32 + 0.5) / size as f32) * 2.0 - 1.0,
                ((py as f32 + 0.5) / size as f32) * 2.0 - 1.0,
            );
            let uv = to_uv(p);
            let uv_sh = to_uv(p - Vec2::new(0.03, 0.045));
            let mut col = [0.0_f32; 4];

            // Soft drop shadow beneath haft and blade
            let d_sh_haft = sd_segment(uv_sh, Vec2::new(-0.84, 0.0), Vec2::new(0.68, 0.0)) - 0.055;
            let d_sh_blade = sd_bearded_axe_blade(uv_sh);
            let d_sh = d_sh_haft.min(d_sh_blade);
            let sh_a = (1.0 - smoothstep(-0.02, 0.12, d_sh)) * 0.44;
            col = blend_over(col, [0.02, 0.02, 0.03, sh_a]);

            // Hardwood haft
            let d_haft = sd_segment(uv, Vec2::new(-0.82, 0.0), Vec2::new(0.68, 0.0)) - 0.052;
            let haft_mask = 1.0 - smoothstep(-aa, aa, d_haft);
            if haft_mask > 0.001 {
                let cyl = (0.5 - uv.y / 0.11).clamp(0.0, 1.0);
                let wrap = if (-0.64..-0.18).contains(&uv.x) {
                    ((uv.x * 46.0).sin() * 0.5 + 0.5) * 0.10
                } else {
                    0.0
                };
                let r = 0.24 + 0.20 * cyl - wrap;
                let g = 0.14 + 0.13 * cyl - wrap * 0.7;
                let b = 0.08 + 0.07 * cyl - wrap * 0.4;
                col = blend_over(col, [r, g, b, haft_mask]);
            }

            // Rear forged-iron poll spike (opposite the cutting blade, `-v` side)
            let d_spike = sd_segment(uv, Vec2::new(0.44, -0.02), Vec2::new(0.46, -0.27))
                - (0.085 * (1.0 - ((-uv.y) / 0.30).clamp(0.0, 0.85)));
            let spike_mask = 1.0 - smoothstep(-aa, aa, d_spike);
            if spike_mask > 0.001 {
                let hi = (0.5 + (uv.x - 0.44) * 5.0).clamp(0.0, 1.0);
                col = blend_over(
                    col,
                    [
                        0.34 + 0.30 * hi,
                        0.37 + 0.31 * hi,
                        0.43 + 0.33 * hi,
                        spike_mask,
                    ],
                );
            }

            // Sweeping bearded steel axe blade
            let d_blade = sd_bearded_axe_blade(uv);
            let blade_mask = 1.0 - smoothstep(-aa, aa, d_blade);
            if blade_mask > 0.001 {
                // Distance from razor cutting edge (`d_outer_arc` near 0)
                let dist_to_edge = ((uv - Vec2::new(0.42, -0.02)).length() - 0.56).abs();
                let edge_bevel = 1.0 - smoothstep(0.01, 0.11, dist_to_edge);
                let fuller = smoothstep(0.08, 0.24, uv.y) * (1.0 - smoothstep(0.32, 0.48, uv.y));
                let sheen = (-(uv.x - 0.40 - uv.y * 0.32).powi(2) * 18.0).exp();

                let body_r = 0.34 - 0.08 * fuller + 0.48 * edge_bevel + 0.18 * sheen;
                let body_g = 0.38 - 0.08 * fuller + 0.49 * edge_bevel + 0.20 * sheen;
                let body_b = 0.44 - 0.07 * fuller + 0.50 * edge_bevel + 0.22 * sheen;
                col = blend_over(
                    col,
                    [
                        body_r.min(0.98),
                        body_g.min(0.99),
                        body_b.min(1.0),
                        blade_mask,
                    ],
                );

                // Dark iron outline along inner throat
                let throat_edge = 1.0 - smoothstep(0.0, 0.032, (d_blade + 0.015).abs());
                col = blend_over(
                    col,
                    [0.10, 0.11, 0.14, throat_edge * (1.0 - edge_bevel) * 0.55],
                );
            }

            // Golden upper socket collar, head ferrule, and bottom pommel cap
            let d_collar = sd_rounded_box(uv, Vec2::new(0.44, 0.0), Vec2::new(0.14, 0.088), 0.025);
            let d_ferrule = sd_rounded_box(uv, Vec2::new(0.68, 0.0), Vec2::new(0.055, 0.065), 0.02);
            let d_pommel = (uv - Vec2::new(-0.84, 0.0)).length() - 0.088;
            let d_gold = d_collar.min(d_ferrule).min(d_pommel);
            let gold_mask = 1.0 - smoothstep(-aa, aa, d_gold);
            if gold_mask > 0.001 {
                let hi = (0.55 - uv.y * 3.5).clamp(0.0, 1.0);
                let g_r = (0.68 + 0.30 * hi).min(1.0);
                let g_g = (0.48 + 0.30 * hi).min(0.95);
                let g_b = (0.14 + 0.20 * hi).min(0.72);
                col = blend_over(col, [g_r, g_g, g_b, gold_mask]);
            }

            let idx = (py * size + px) * 4;
            data[idx..idx + 4].copy_from_slice(&rgba_to_u8(col));
        }
    }

    make_icon_image(data)
}
