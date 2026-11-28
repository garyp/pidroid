//! The converter's child process (`convert::ChildRunner`): `pidroid-convert <op> <params…>`
//! reads its input on stdin and writes the wire format on stdout. It uses only the converter
//! crate, never pidroid-core: the code that parses untrusted HTML and images stays out of the
//! security boundary.

fn main() -> std::process::ExitCode {
    pidroid_convert::child_main()
}
