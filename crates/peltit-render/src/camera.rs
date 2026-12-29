// SPDX-License-Identifier: Apache-2.0

//! The camera of the viewport. The world is right-handed with Y up, in
//! metres. The camera orbits a target point; its state is kept in
//! `f64` so models far from the origin stay steady, and matrices handed to
//! the GPU are made relative to the eye.

use glam::dcamera::rh::{proj::directx, view};
use glam::{DMat4, DVec2, DVec3, Mat4};

/// How the scene is projected.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Projection {
    /// Vertical field of view in radians.
    Perspective {
        fov_y: f64,
    },
    Orthographic,
}

/// Standard views, as in the orientation cube.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StandardView {
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
    Isometric,
}

impl StandardView {
    pub const ALL: [StandardView; 7] = [
        StandardView::Front,
        StandardView::Back,
        StandardView::Left,
        StandardView::Right,
        StandardView::Top,
        StandardView::Bottom,
        StandardView::Isometric,
    ];

    /// Yaw and pitch of the view. Front looks along −Z (from +Z), Right
    /// looks along −X, Top looks down −Y.
    pub fn angles(self) -> (f64, f64) {
        use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
        match self {
            StandardView::Front => (-FRAC_PI_2, 0.0),
            StandardView::Back => (FRAC_PI_2, 0.0),
            StandardView::Right => (0.0, 0.0),
            StandardView::Left => (PI, 0.0),
            StandardView::Top => (-FRAC_PI_2, FRAC_PI_2),
            StandardView::Bottom => (-FRAC_PI_2, -FRAC_PI_2),
            // The classic isometric view from front-right-top.
            StandardView::Isometric => (-FRAC_PI_4, (1.0f64 / 2f64.sqrt()).atan()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// The point the camera orbits around.
    pub target: DVec3,
    /// Distance from the target to the eye, in metres.
    pub distance: f64,
    /// Angle around Y, from +X towards −Z, of the direction from the target to the eye.
    pub yaw: f64,
    /// Angle above the ground of the direction from the target to the eye.
    pub pitch: f64,
    pub projection: Projection,
}

/// Pitch stays a hair off the poles so "up" is always defined.
const PITCH_LIMIT: f64 = std::f64::consts::FRAC_PI_2 - 1e-6;
pub const MIN_DISTANCE: f64 = 1e-4;
pub const MAX_DISTANCE: f64 = 1e6;

impl Default for Camera {
    fn default() -> Self {
        let (yaw, pitch) = StandardView::Isometric.angles();
        Self {
            target: DVec3::ZERO,
            distance: 4.0,
            yaw,
            pitch,
            projection: Projection::Perspective {
                fov_y: 40f64.to_radians(),
            },
        }
    }
}

impl Camera {
    /// Unit vector from the target towards the eye.
    pub fn back(&self) -> DVec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        DVec3::new(cp * cy, sp, -cp * sy)
    }

    pub fn eye(&self) -> DVec3 {
        self.target + self.back() * self.distance
    }

    /// Screen right and up as world vectors.
    pub fn right_up(&self) -> (DVec3, DVec3) {
        let forward = -self.back();
        let right = forward.cross(DVec3::Y).try_normalize().unwrap_or_else(|| {
            // Looking straight down or up: right follows the yaw.
            DVec3::new(-self.yaw.sin(), 0.0, -self.yaw.cos())
        });
        let up = right.cross(forward);
        (right, up)
    }

    pub fn set_view(&mut self, view: StandardView) {
        let (yaw, pitch) = view.angles();
        self.yaw = yaw;
        self.pitch = pitch.clamp(-PITCH_LIMIT, PITCH_LIMIT);
    }

    /// Turns the camera around the target by a drag of `delta` points.
    pub fn orbit(&mut self, delta: DVec2) {
        const SPEED: f64 = 0.008;
        self.yaw -= delta.x * SPEED;
        self.pitch = (self.pitch + delta.y * SPEED).clamp(-PITCH_LIMIT, PITCH_LIMIT);
        self.yaw = self.yaw.rem_euclid(std::f64::consts::TAU);
    }

    /// Turns as [`Camera::orbit`] does, but round `pivot`: what is under
    /// the pointer stays where it is on screen.
    pub fn orbit_about(&mut self, pivot: DVec3, delta: DVec2) {
        let (right, up) = self.right_up();
        let back = self.back();
        let off = self.target - pivot;
        let parts = [off.dot(right), off.dot(up), off.dot(back)];
        self.orbit(delta);
        let (right, up) = self.right_up();
        self.target = pivot + right * parts[0] + up * parts[1] + self.back() * parts[2];
    }

    /// The camera a fraction `t` of the way from `self` to `to`, turning
    /// the short way round.
    pub fn toward(&self, to: &Camera, t: f64) -> Camera {
        use std::f64::consts::{PI, TAU};
        let t = t.clamp(0.0, 1.0);
        let turn = (to.yaw - self.yaw + PI).rem_euclid(TAU) - PI;
        Camera {
            target: self.target.lerp(to.target, t),
            distance: self.distance + (to.distance - self.distance) * t,
            yaw: self.yaw + turn * t,
            pitch: self.pitch + (to.pitch - self.pitch) * t,
            projection: to.projection,
        }
    }

    /// World size of one point at the target, for a viewport `height`
    /// points tall.
    pub fn units_per_point(&self, height: f64) -> f64 {
        self.view_height() / height.max(1.0)
    }

    /// Height of the visible area at the target, in metres.
    pub fn view_height(&self) -> f64 {
        match self.projection {
            Projection::Perspective { fov_y } => 2.0 * self.distance * (fov_y / 2.0).tan(),
            // The orthographic view shows what the perspective one would
            // show at the target, so switching keeps the size.
            Projection::Orthographic => 2.0 * self.distance * (20f64.to_radians()).tan(),
        }
    }

    /// Moves the view so the scene follows a drag of `delta` points.
    pub fn pan(&mut self, delta: DVec2, viewport_height: f64) {
        let scale = self.units_per_point(viewport_height);
        let (right, up) = self.right_up();
        self.target += (-right * delta.x + up * delta.y) * scale;
    }

    /// Zooms by `factor` (> 1 comes closer) keeping the point under the
    /// cursor in place. `cursor` is relative to the viewport centre, in
    /// points, y down.
    pub fn zoom(&mut self, factor: f64, cursor: DVec2, viewport_height: f64) {
        if !(factor.is_finite() && factor > 0.0) {
            return;
        }
        let before = self.units_per_point(viewport_height);
        let distance = (self.distance / factor).clamp(MIN_DISTANCE, MAX_DISTANCE);
        let after = before * distance / self.distance;
        self.distance = distance;
        // The world point under the cursor on the target plane moved by
        // cursor × (before − after); move the target the same way.
        let (right, up) = self.right_up();
        self.target += (right * cursor.x - up * cursor.y) * (before - after);
    }

    /// Fits a sphere of `radius` around `center` into the view.
    pub fn frame(&mut self, center: DVec3, radius: f64) {
        self.target = center;
        let radius = radius.max(MIN_DISTANCE);
        self.distance = match self.projection {
            Projection::Perspective { fov_y } => radius / (fov_y / 2.0).sin(),
            Projection::Orthographic => radius / (20f64.to_radians()).tan(),
        }
        .clamp(MIN_DISTANCE, MAX_DISTANCE);
    }

    pub fn toggle_projection(&mut self) {
        self.projection = match self.projection {
            Projection::Perspective { .. } => Projection::Orthographic,
            Projection::Orthographic => Projection::Perspective {
                fov_y: 40f64.to_radians(),
            },
        };
    }

    /// Near and far planes: wide enough for the grid to reach the horizon,
    /// tight enough for depth precision around the target.
    fn clip(&self) -> (f64, f64) {
        let near = (self.distance * 0.01).max(MIN_DISTANCE * 0.1);
        (near, self.distance * 1000.0 + 1.0)
    }

    /// View matrix with the eye at the origin.
    pub fn view_rotation(&self) -> DMat4 {
        let (_, up) = self.right_up();
        view::look_to_mat4(DVec3::ZERO, -self.back(), up)
    }

    /// Projection matrix for a viewport of `aspect` = width / height, with
    /// depth from 0 (near) to 1 (far) as wgpu expects.
    pub fn projection_matrix(&self, aspect: f64) -> DMat4 {
        let (near, far) = self.clip();
        match self.projection {
            Projection::Perspective { fov_y } => {
                directx::perspective(fov_y, aspect.max(1e-6), near, far)
            }
            Projection::Orthographic => {
                let h = self.view_height() / 2.0;
                let w = h * aspect;
                // The ortho eye sits far back so nothing in front of the
                // target is cut off.
                directx::orthographic(-w, w, -h, h, -far, far)
            }
        }
    }

    /// The matrix the GPU gets: world positions relative to the eye go in,
    /// clip coordinates come out. Subtracting the eye on the CPU in `f64`
    /// keeps precision far from the origin.
    pub fn eye_relative_view_projection(&self, aspect: f64) -> Mat4 {
        (self.projection_matrix(aspect) * self.view_rotation()).as_mat4()
    }

    /// The full world-to-clip matrix, in `f64`.
    pub fn view_projection(&self, aspect: f64) -> DMat4 {
        self.projection_matrix(aspect) * self.view_rotation() * DMat4::from_translation(-self.eye())
    }

    /// Where `point` lands in the viewport, relative to its centre in
    /// points (y down), or `None` behind the eye.
    pub fn project(&self, point: DVec3, width: f64, height: f64) -> Option<DVec2> {
        self.projector(width, height)(point)
    }

    /// [`Self::project`] for many points: the camera's matrix is made once.
    pub fn projector(&self, width: f64, height: f64) -> impl Fn(DVec3) -> Option<DVec2> + use<> {
        let matrix = self.view_projection(width / height.max(1.0));
        move |point: DVec3| {
            let clip = matrix * point.extend(1.0);
            if clip.w <= 0.0 {
                return None;
            }
            let ndc = clip.truncate() / clip.w;
            Some(DVec2::new(ndc.x * width / 2.0, -ndc.y * height / 2.0))
        }
    }

    /// The ray under a viewport position (centre-relative points, y down):
    /// origin and unit direction.
    pub fn ray(&self, at: DVec2, width: f64, height: f64) -> (DVec3, DVec3) {
        let inverse = self.view_projection(width / height.max(1.0)).inverse();
        let ndc = DVec2::new(at.x * 2.0 / width, -at.y * 2.0 / height);
        let near = inverse.project_point3(ndc.extend(0.0));
        let far = inverse.project_point3(ndc.extend(1.0));
        (near, (far - near).normalize_or_zero())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_is_right_and_up_is_up_in_every_view() {
        for (view, right, up) in [
            (StandardView::Front, DVec3::X, DVec3::Y),
            (StandardView::Back, DVec3::NEG_X, DVec3::Y),
            (StandardView::Right, DVec3::NEG_Z, DVec3::Y),
            (StandardView::Left, DVec3::Z, DVec3::Y),
            (StandardView::Top, DVec3::X, DVec3::NEG_Z),
            (StandardView::Bottom, DVec3::X, DVec3::Z),
        ] {
            let mut camera = Camera::default();
            camera.set_view(view);
            let (r, u) = camera.right_up();
            assert!(r.distance(right) < 1e-4, "{view:?} {r}");
            assert!(u.distance(up) < 1e-4, "{view:?} {u}");
        }
    }

    #[test]
    fn a_ray_goes_through_what_is_drawn_there() {
        let mut camera = Camera::default();
        camera.frame(DVec3::new(1.0, 2.0, 3.0), 2.0);
        let point = DVec3::new(1.5, 2.2, 2.0);
        for _ in 0..2 {
            if let Some(at) = camera.project(point, 800.0, 600.0) {
                let (from, along) = camera.ray(at, 800.0, 600.0);
                assert!((point - from).cross(along).length() < 1e-6);
            }
            camera.toggle_projection();
        }
    }
}
