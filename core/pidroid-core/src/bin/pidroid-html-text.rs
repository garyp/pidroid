//! The HTML converter's child process (`html_text::ChildRunner`): `pidroid-html-text <max_out>`
//! reads HTML on stdin and writes its text on stdout. It uses only the converter crate, never
//! pidroid-core: the code that parses untrusted HTML stays out of the security boundary.

fn main() -> std::process::ExitCode {
    pidroid_html_text::child_main()
}
