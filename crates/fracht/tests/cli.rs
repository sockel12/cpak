use fracht_testkit::fakecc;
use fracht_testkit::package;

#[test]
fn closed_output_neither_hangs_nor_fails_a_build_and_releases_the_build_directory() {
    let p = package("app").file("src/two.cpp", "int two() { return 2; }\n").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    for jobs in ["-j1", "-j4"] {
        p.fracht("clean").assert().success();
        p.fracht(&format!("build {jobs}")).toolchain(&gcc).assert_with_closed_output().success();
        // Ends in time; its exit code is that of the test program, which writes to the same pipe.
        p.fracht(&format!("test {jobs}")).toolchain(&gcc).assert_with_closed_output();
    }
    p.fracht("build").toolchain(&gcc).assert().success().stderr_lacks("Blocking");
    p.fracht("build --dry-run").toolchain(&gcc).assert_with_closed_output().success();
    p.fracht("tree").assert_with_closed_output().success();
    p.fracht("package --list").assert_with_closed_output().success();
}

#[test]
fn closed_output_keeps_the_exit_code_of_a_failure() {
    let p = package("app").file("src/broken.cpp", "#error broken\n").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let failed = p.fracht("build -j4").toolchain(&gcc).assert_with_closed_output().failure();
    assert_eq!(failed.code(), Some(1));
}
