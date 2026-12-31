//! Replays the recorded exchanges: the same event and the same services give the same reply.

use std::cell::RefCell;
use std::collections::VecDeque;

use pidroid_trusted::TrustedSide;
use pidroid_trusted_iface::{Exchange, Kernel, Served, Service, Trusted};

/// Answers services from an exchange, in the order recorded.
struct Recorded(RefCell<VecDeque<(Service, Served)>>);

impl Kernel for Recorded {
    fn serve(&self, call: Service) -> Served {
        let (recorded, served) = self
            .0
            .borrow_mut()
            .pop_front()
            .expect("a service call that was not recorded");
        assert_eq!(call, recorded);
        served
    }
}

fn replay(file: &str) {
    let exchanges: Vec<Exchange> = serde_json::from_str(file).expect("exchanges are JSON");
    assert!(!exchanges.is_empty());
    for x in exchanges {
        let kernel = Recorded(RefCell::new(x.services.into()));
        let reply = TrustedSide.handle(x.event, &kernel);
        assert_eq!(reply.as_ref(), Ok(&x.reply), "{}", x.name);
        assert!(
            kernel.0.borrow().is_empty(),
            "{}: services not called",
            x.name
        );
    }
}

#[test]
fn spending() {
    replay(include_str!("exchanges/spending.json"));
}
