//! The trusted process (`pidroid-runtime trusted`): it loads its embedded bundle and echoes.

use std::fs::File;
use std::os::fd::OwnedFd;
use std::process::{Command, Stdio};

use pidroid_runtime::trusted_wire::{TrustedChild, TrustedCore, TRUSTED_VERSION};
use pidroid_runtime::wire::{read_frame, write_frame};

#[test]
fn it_loads_its_bundle_and_echoes_a_ping() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pidroid-runtime"))
        .arg("trusted")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut to = File::from(OwnedFd::from(child.stdin.take().unwrap()));
    let mut from = File::from(OwnedFd::from(child.stdout.take().unwrap()));

    let (ready, _) = read_frame::<TrustedChild>(&mut from).unwrap();
    assert_eq!(
        ready,
        TrustedChild::Ready {
            version: TRUSTED_VERSION,
            pid: child.id()
        }
    );
    let payload = "x".repeat(4096);
    for id in [1, 2] {
        write_frame(
            &mut to,
            &TrustedCore::Ping { id },
            &[payload.clone().into_bytes()],
        )
        .unwrap();
        let (pong, bufs) = read_frame::<TrustedChild>(&mut from).unwrap();
        let TrustedChild::Pong {
            id: got,
            pss_kb,
            private_kb,
            swap_pss_kb,
        } = pong
        else {
            panic!("{pong:?}");
        };
        assert_eq!(got, id);
        assert_eq!(bufs, vec![payload.clone().into_bytes()]);
        if cfg!(target_os = "linux") {
            assert!(pss_kb.unwrap() > 0 && private_kb.unwrap() > 0);
            assert!(swap_pss_kb.is_some());
        }
    }
    drop(to);
    assert!(child.wait().unwrap().success());
}
