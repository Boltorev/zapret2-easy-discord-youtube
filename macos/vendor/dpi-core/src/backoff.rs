#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Backoff {
    pub base_ms: u64,
    pub factor: f64,
    pub max_ms: u64,
}

impl Backoff {
    pub fn new(base_ms: u64, factor: f64, max_ms: u64) -> Self {
        Self {
            base_ms,
            factor: factor.max(1.0),
            max_ms: max_ms.max(base_ms),
        }
    }

    pub fn delay_ms(&self, attempt: u32) -> u64 {
        let exponent = attempt.saturating_sub(1) as i32;
        ((self.base_ms as f64) * self.factor.powi(exponent)).min(self.max_ms as f64) as u64
    }

    pub fn schedule(&self, attempts: u32) -> Vec<u64> {
        (1..=attempts).map(|a| self.delay_ms(a)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_is_bounded() {
        let b = Backoff::new(100, 2.0, 1000);
        assert_eq!(b.schedule(5), vec![100, 200, 400, 800, 1000]);
    }
}
