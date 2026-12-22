//! Mic level meter helpers matching the Python footer meter.

pub const METER_DB_FLOOR: f32 = -60.0;
pub const METER_DB_YELLOW: f32 = -12.0;
pub const METER_DB_RED: f32 = -3.0;
pub const METER_PEAK_HOLD_S: f32 = 1.0;

pub fn block_dbfs(data: &[f32]) -> f32 {
    if data.is_empty() {
        return METER_DB_FLOOR;
    }
    let mut sum = 0.0f64;
    for sample in data {
        let v = *sample as f64;
        sum += v * v;
    }
    let rms = (sum / data.len() as f64).sqrt();
    if rms <= 1e-10 {
        return METER_DB_FLOOR;
    }
    let db = 20.0 * rms.log10() as f32;
    db.clamp(METER_DB_FLOOR, 0.0)
}

#[derive(Debug, Clone)]
pub struct MeterState {
    pub level_db: f32,
    pub peak_db: f32,
    peak_mono: f32,
}

impl Default for MeterState {
    fn default() -> Self {
        Self {
            level_db: METER_DB_FLOOR,
            peak_db: METER_DB_FLOOR,
            peak_mono: 0.0,
        }
    }
}

impl MeterState {
    pub fn set_level_db(&mut self, db: f32, now_s: f32) {
        let db = db.clamp(METER_DB_FLOOR, 0.0);
        self.level_db = db;
        if db >= self.peak_db || (now_s - self.peak_mono) >= METER_PEAK_HOLD_S {
            self.peak_db = db;
            self.peak_mono = now_s;
        }
    }

    pub fn fill_fraction(&self) -> f32 {
        (self.level_db - METER_DB_FLOOR) / (0.0 - METER_DB_FLOOR)
    }

    pub fn peak_fraction(&self) -> f32 {
        (self.peak_db - METER_DB_FLOOR) / (0.0 - METER_DB_FLOOR)
    }

    pub fn fill_rgb(&self) -> [u8; 3] {
        if self.level_db >= METER_DB_RED {
            [0xD9, 0x30, 0x25]
        } else if self.level_db >= METER_DB_YELLOW {
            [0xE0, 0xA8, 0x00]
        } else {
            [0x2E, 0xAA, 0x2E]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_floor_and_full_scale_is_near_zero() {
        assert_eq!(block_dbfs(&[0.0; 32]), METER_DB_FLOOR);
        let loud = block_dbfs(&[1.0; 32]);
        assert!(loud > -0.1);
    }
}
