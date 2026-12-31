//! The trusted side: given an event, what the kernel is to write (`pidroid_trusted_iface`). It keeps nothing between
//! events.

use pidroid_trusted_iface::{Event, Kernel, Reply, Trusted, Unavailable, What};

mod spending;

pub struct TrustedSide;

impl Trusted for TrustedSide {
    fn handle(&self, event: Event, _kernel: &dyn Kernel) -> Result<Reply, Unavailable> {
        Ok(match event.what {
            What::SpendingReached {
                metric,
                percent,
                cap,
                day,
            } => spending::reached(metric, percent, cap, day),
            What::SetLimits { limits } => spending::set_limits(limits),
        })
    }
}
