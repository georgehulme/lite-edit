//! The plate's CAD camera: orbits a target point, pans in the view plane, zooms towards the
//! cursor, and switches between perspective and orthographic projection.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::camera::rh::{proj::opengl, view};
use glam::{Mat4, Vec3, Vec4};

/// Pitch stops just short of straight up/down so the view never flips.
const PITCH_LIMIT: f32 = FRAC_PI_2 - 0.001;
const MIN_DISTANCE: f32 = 0.5;
const MAX_DISTANCE: f32 = 4096.0;
const NEAR: f32 = 0.05;
const FAR_PER_DISTANCE: f32 = 64.0;
const MIN_FAR: f32 = 1024.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Projection {
    Perspective {
        vertical_fov: f32,
    },
    /// Orthographic, sized so the target plane matches what perspective would show.
    Orthographic {
        vertical_fov: f32,
    },
}

impl Projection {
    const fn vertical_fov(self) -> f32 {
        match self {
            Self::Perspective { vertical_fov } | Self::Orthographic { vertical_fov } => {
                vertical_fov
            }
        }
    }
}

/// Axis-aligned and isometric views (DESIGN.md: the plate's standard views).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StandardView {
    Top,
    Bottom,
    North,
    South,
    East,
    West,
    Isometric,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// The point the camera orbits around and looks at.
    pub target: Vec3,
    /// Rotation around +Y, radians. 0 looks towards -Z (north).
    pub yaw: f32,
    /// Elevation, radians. Positive looks down on the target.
    pub pitch: f32,
    pub distance: f32,
    pub projection: Projection,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            target: Vec3::ZERO,
            yaw: PI / 4.0,
            pitch: 0.6,
            distance: 48.0,
            projection: Projection::Perspective {
                vertical_fov: 50_f32.to_radians(),
            },
        }
    }
}

impl Camera {
    /// Unit vector from the target towards the eye.
    #[must_use]
    pub fn back(&self) -> Vec3 {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        Vec3::new(sin_yaw * cos_pitch, sin_pitch, cos_yaw * cos_pitch)
    }

    #[must_use]
    pub fn eye(&self) -> Vec3 {
        self.target + self.back() * self.distance
    }

    #[must_use]
    pub fn view(&self) -> Mat4 {
        view::look_at_mat4(self.eye(), self.target, Vec3::Y)
    }

    #[must_use]
    pub fn projection_matrix(&self, aspect: f32) -> Mat4 {
        let aspect = aspect.max(f32::EPSILON);
        let far = (self.distance * FAR_PER_DISTANCE).max(MIN_FAR);
        match self.projection {
            Projection::Perspective { vertical_fov } => {
                opengl::perspective(vertical_fov, aspect, NEAR, far)
            }
            Projection::Orthographic { .. } => {
                let half_height = self.half_height_at_target();
                let half_width = half_height * aspect;
                // The near plane sits behind the eye so geometry between eye and target is kept.
                opengl::orthographic(
                    -half_width,
                    half_width,
                    -half_height,
                    half_height,
                    -far,
                    far,
                )
            }
        }
    }

    #[must_use]
    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        self.projection_matrix(aspect).mul_mat4(&self.view())
    }

    /// Half the visible height at the target's depth, in world units.
    fn half_height_at_target(&self) -> f32 {
        self.distance * (self.projection.vertical_fov() * 0.5).tan()
    }

    /// Rotates around the target. Positive `yaw` turns the view right; positive `pitch` tilts it
    /// to look further down.
    pub fn orbit(&mut self, yaw: f32, pitch: f32) {
        self.yaw = (self.yaw + yaw).rem_euclid(TAU);
        self.pitch = (self.pitch + pitch).clamp(-PITCH_LIMIT, PITCH_LIMIT);
    }

    /// Moves the target in the view plane so the scene follows a drag of (`dx`, `dy`) pixels on a
    /// viewport `viewport_height` pixels tall.
    pub fn pan(&mut self, dx: f32, dy: f32, viewport_height: f32) {
        if viewport_height <= 0.0 {
            return;
        }
        let world_per_pixel = self.half_height_at_target() * 2.0 / viewport_height;
        let forward = -self.back();
        let right = forward.cross(Vec3::Y).normalize_or_zero();
        let up = right.cross(forward).normalize_or_zero();
        self.target += (up * dy - right * dx) * world_per_pixel;
    }

    /// Scales the distance by `factor` (< 1 zooms in), keeping `anchor` fixed on screen when given
    /// (zoom towards the cursor).
    pub fn zoom(&mut self, factor: f32, anchor: Option<Vec3>) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let distance = (self.distance * factor).clamp(MIN_DISTANCE, MAX_DISTANCE);
        let applied = distance / self.distance;
        if let Some(anchor) = anchor {
            self.target = anchor + (self.target - anchor) * applied;
        }
        self.distance = distance;
    }

    /// A world-space ray through a point in normalised device coordinates (x, y in -1..=1, y up).
    #[must_use]
    pub fn ray(&self, ndc_x: f32, ndc_y: f32, aspect: f32) -> (Vec3, Vec3) {
        let inverse = self.view_projection(aspect).inverse();
        let unproject = |z: f32| {
            let point = inverse * Vec4::new(ndc_x, ndc_y, z, 1.0);
            point.truncate() / point.w
        };
        let near = unproject(-1.0);
        // Mid-depth rather than the far plane: unprojecting a point kilometres away loses f32
        // precision in the direction.
        let middle = unproject(0.0);
        (near, (middle - near).normalize_or_zero())
    }

    /// Points the camera at a standard view of the box `min..max`, framed to fit.
    pub fn standard_view(&mut self, view: StandardView, min: Vec3, max: Vec3, aspect: f32) {
        let (yaw, pitch) = match view {
            StandardView::Top => (0.0, PITCH_LIMIT),
            StandardView::Bottom => (0.0, -PITCH_LIMIT),
            StandardView::North => (PI, 0.0),
            StandardView::South => (0.0, 0.0),
            StandardView::East => (FRAC_PI_2, 0.0),
            StandardView::West => (-FRAC_PI_2, 0.0),
            // True isometric: 45° around, arctan(1/√2) ≈ 35.26° down.
            StandardView::Isometric => (PI / 4.0, (1.0 / 2_f32.sqrt()).atan()),
        };
        self.yaw = yaw.rem_euclid(TAU);
        self.pitch = pitch;
        self.frame(min, max, aspect);
    }

    /// Centres the box `min..max` and sets the distance so its bounding sphere fits the view.
    pub fn frame(&mut self, min: Vec3, max: Vec3, aspect: f32) {
        let centre = (min + max) * 0.5;
        let radius = ((max - min).length() * 0.5).max(MIN_DISTANCE);
        let half_fov = self.projection.vertical_fov() * 0.5;
        // Fit against the narrower of the vertical and horizontal fields of view.
        let horizontal = (half_fov.tan() * aspect.max(f32::EPSILON)).atan();
        let limiting = half_fov.min(horizontal).max(f32::EPSILON);
        self.target = centre;
        self.distance = (radius / limiting.sin()).clamp(MIN_DISTANCE, MAX_DISTANCE);
    }

    /// Interpolates towards `to` by `t` (0..=1), taking the short way round in yaw.
    #[must_use]
    pub fn lerp(&self, to: &Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let mut yaw_delta = (to.yaw - self.yaw).rem_euclid(TAU);
        if yaw_delta > PI {
            yaw_delta -= TAU;
        }
        Self {
            target: self.target.lerp(to.target, t),
            yaw: yaw_delta.mul_add(t, self.yaw).rem_euclid(TAU),
            pitch: (to.pitch - self.pitch).mul_add(t, self.pitch),
            distance: (to.distance - self.distance).mul_add(t, self.distance),
            projection: if t < 1.0 {
                self.projection
            } else {
                to.projection
            },
        }
    }

    /// Switches between perspective and orthographic, keeping the same apparent scale.
    pub const fn toggle_projection(&mut self) {
        self.projection = match self.projection {
            Projection::Perspective { vertical_fov } => Projection::Orthographic { vertical_fov },
            Projection::Orthographic { vertical_fov } => Projection::Perspective { vertical_fov },
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASPECT: f32 = 16.0 / 9.0;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-3
    }

    #[test]
    fn eye_sits_at_distance_from_target() {
        let camera = Camera {
            target: Vec3::new(3.0, 4.0, 5.0),
            ..Camera::default()
        };
        assert!((camera.eye().distance(camera.target) - camera.distance).abs() < 1e-3);
    }

    #[test]
    fn orbit_never_flips_over_the_poles() {
        let mut camera = Camera::default();
        camera.orbit(0.0, 10.0);
        assert!(camera.pitch < FRAC_PI_2);
        camera.orbit(0.0, -20.0);
        assert!(camera.pitch > -FRAC_PI_2);
    }

    #[test]
    fn centre_ray_passes_through_target_in_both_projections() {
        for projection in [
            Projection::Perspective { vertical_fov: 0.9 },
            Projection::Orthographic { vertical_fov: 0.9 },
        ] {
            let camera = Camera {
                target: Vec3::new(10.0, 2.0, -7.0),
                projection,
                ..Camera::default()
            };
            let (origin, direction) = camera.ray(0.0, 0.0, ASPECT);
            let along = (camera.target - origin).dot(direction);
            let hit = origin + direction * along;
            // Inverting the view-projection in f32 costs about 1e-5 of the distance.
            assert!(
                hit.distance(camera.target) < camera.distance * 1e-4,
                "{projection:?}: origin {origin} direction {direction} eye {} hit {hit}",
                camera.eye()
            );
        }
    }

    #[test]
    fn zoom_towards_anchor_keeps_anchor_on_its_ray() {
        let mut camera = Camera::default();
        let anchor = Vec3::new(4.0, 0.0, 2.0);
        let before = (anchor - camera.eye()).normalize();
        camera.zoom(0.5, Some(anchor));
        let after = (anchor - camera.eye()).normalize();
        assert!(close(before, after));
    }

    #[test]
    fn pan_moves_target_but_not_orientation_or_distance() {
        let mut camera = Camera::default();
        let (yaw, pitch, distance) = (camera.yaw, camera.pitch, camera.distance);
        camera.pan(120.0, -40.0, 900.0);
        assert_ne!(camera.target, Vec3::ZERO);
        assert_eq!(
            (camera.yaw, camera.pitch, camera.distance),
            (yaw, pitch, distance)
        );
    }

    #[test]
    fn framing_keeps_every_box_corner_in_view() {
        let (min, max) = (Vec3::new(-5.0, 0.0, -30.0), Vec3::new(40.0, 25.0, 12.0));
        for view in [
            StandardView::Top,
            StandardView::North,
            StandardView::Isometric,
        ] {
            let mut camera = Camera::default();
            camera.standard_view(view, min, max, ASPECT);
            let matrix = camera.view_projection(ASPECT);
            for corner in 0..8_u8 {
                let pick =
                    |bit: u8, low: f32, high: f32| if corner & bit == 0 { low } else { high };
                let point = Vec3::new(
                    pick(1, min.x, max.x),
                    pick(2, min.y, max.y),
                    pick(4, min.z, max.z),
                );
                let clip = matrix * point.extend(1.0);
                let ndc = clip.truncate() / clip.w;
                assert!(ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0, "{view:?} {point}");
            }
        }
    }

    #[test]
    fn lerp_takes_the_short_way_round() {
        let from = Camera {
            yaw: 0.1,
            ..Camera::default()
        };
        let to = Camera {
            yaw: TAU - 0.1,
            ..Camera::default()
        };
        let halfway = from.lerp(&to, 0.5);
        assert!(halfway.yaw < 0.01 || halfway.yaw > TAU - 0.01);
    }
}
