//! A codemode script's child process on desktop (pidroid-core's `codemode::ChildSpawner`): frames
//! in on stdin, frames out on stdout ([`pidroid_codemode::child::serve`]). It links only this
//! crate, never pidroid-core.

fn main() {
    pidroid_codemode::child::serve(std::io::stdin(), std::io::stdout())
}
