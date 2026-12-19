//! The fake compiler for end-to-end tests. It is an example so that cargo
//! builds it together with the tests but never installs it with the product.

fn main() -> std::process::ExitCode {
    fracht_testkit::fakecc::main()
}
