//! Shared movement timing for Canvas and guided practice.
use crate::MAX_COUNTER;

pub const STEP_SECONDS: f32 = 0.140;
pub const MAX_TRAVEL_SECONDS: f32 = 1.4;

/// Duration in seconds for the longest axis of a move, measured in cells.
pub fn travel_duration(distance: f32) -> f32 {
    let stretch = ((distance - 9.0).max(0.0) / (MAX_COUNTER - 9) as f32)
        .sqrt()
        .min(1.0);
    STEP_SECONDS + (MAX_TRAVEL_SECONDS - STEP_SECONDS) * stretch
}
