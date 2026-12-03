pub(crate) struct EvalStats {
    pub total: usize,
    pub first_pass: usize,
    pub converged: usize,
    pub total_attempts: usize,
}

impl EvalStats {
    pub(crate) fn new(total: usize) -> Self {
        Self {
            total,
            first_pass: 0,
            converged: 0,
            total_attempts: 0,
        }
    }

    pub(crate) fn record(&mut self, converged: bool, attempts: usize) {
        self.total_attempts += attempts;
        if converged {
            self.converged += 1;
            if attempts == 1 {
                self.first_pass += 1;
            }
        }
    }

    pub(crate) fn all_converged(&self) -> bool {
        self.converged == self.total
    }

    pub(crate) fn summary(&self) -> String {
        let avg = if self.total == 0 {
            0.0
        } else {
            attempts_as_f64(self.total_attempts) / attempts_as_f64(self.total)
        };
        format!(
            "Summary: {}/{} converged ({}/{} first-pass, avg attempts {avg:.2})",
            self.converged, self.total, self.first_pass, self.total
        )
    }
}

fn attempts_as_f64(count: usize) -> f64 {
    u32::try_from(count).map_or(f64::from(u32::MAX), f64::from)
}
