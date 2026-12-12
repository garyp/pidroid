//! `pidroid-prefill <base-dir> <out-dir>`: builds the base at `<base-dir>` (`runtime-js/dist/base`) as the phone does
//! and writes the bytecode cache entry for it to `<out-dir>/base-cache/`, which `build.rs` packs into the
//! base archive (Phase 7 Task 9). Host tool of the APK build (`scripts/build-android-libs.sh`, `scripts/test.sh`); it
//! needs Rolldown and the JS engine, so it is built with `--features convert-child,in-process-runtime` and is
//! in no Android library.

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [base, out] = args.as_slice() else {
        eprintln!("usage: pidroid-prefill <base-dir> <out-dir>");
        return ExitCode::from(2);
    };
    let started = std::time::Instant::now();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("a Tokio runtime");
    match runtime.block_on(pidroid_core::jsbuild::prefill::prefill(
        Path::new(base),
        Path::new(out),
    )) {
        Ok(done) => {
            eprintln!(
                "pidroid-prefill: {} {} ({} s)",
                done.dir.display(),
                if done.changed { "written" } else { "unchanged" },
                started.elapsed().as_secs()
            );
            println!("{}", done.key.dir_name());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("pidroid-prefill: {e}");
            ExitCode::FAILURE
        }
    }
}
