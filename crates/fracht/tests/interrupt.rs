#![cfg(unix)]

use std::time::{Duration, Instant};

use fracht_testkit::fakecc::{self, Toolchain};
use fracht_testkit::{Project, interrupt, machine, package, process_exists, waiting_program};

fn project_with_three_test_programs() -> (Project, Toolchain) {
    let p = package("app")
        .file("tests/second/second.cpp", "\n")
        .file("tests/third/third.cpp", "\n")
        .build();
    let tables = "\n[[test]]\nname = \"second\"\nsources = [\"tests/second/**\"]\n\
                  \n[[test]]\nname = \"third\"\nsources = [\"tests/third/**\"]\n";
    p.write("Fracht.toml", &(p.read("Fracht.toml") + tables));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    (p, gcc)
}

#[test]
fn ctrl_c_waits_for_the_running_test_program_and_starts_no_other() {
    if !machine::shell() {
        return;
    }
    let (p, gcc) = project_with_three_test_programs();
    let mut running = p
        .fracht("test")
        .toolchain(&gcc)
        .env(fakecc::WAITING_PROGRAMS, "app-tests,app-second-tests,app-third-tests")
        .spawn();
    let program = waiting_program(&p.root(), "app-tests");

    interrupt(&[running.id()]);
    running.wait_for_stderr("waiting for the running test program to end");
    std::thread::sleep(Duration::from_millis(300));
    assert!(process_exists(running.id()), "fracht ended before its test program did");

    interrupt(&[program]);
    let ended = running.finish();
    assert_eq!(ended.code(), Some(130), "{}", ended.stderr());
    ended
        .stderr_has("error: interrupted: 0 of 3 test programs ran to the end")
        .stderr_has("  build/dev/bin/app-tests: interrupted (signal: 2[..])")
        .stderr_has("  build/dev/bin/app-second-tests: not run")
        .stderr_has("  build/dev/bin/app-third-tests: not run")
        .stdout_lacks("fake program app-second-tests");
    assert!(!p.root().join("app-second-tests.pid").exists());
    assert!(!process_exists(program), "the test program is still running");
}

#[test]
fn ctrl_c_keeps_the_results_of_the_programs_that_ended() {
    if !machine::shell() {
        return;
    }
    let (p, gcc) = project_with_three_test_programs();
    let running =
        p.fracht("test").toolchain(&gcc).env(fakecc::WAITING_PROGRAMS, "app-second-tests").spawn();
    let program = waiting_program(&p.root(), "app-second-tests");

    interrupt(&[running.id(), program]);
    let ended = running.finish();
    assert_eq!(ended.code(), Some(130), "{}", ended.stderr());
    ended
        .stderr_has("error: interrupted: 1 of 3 test programs ran to the end")
        .stderr_has("  build/dev/bin/app-tests: passed")
        .stderr_has("  build/dev/bin/app-second-tests: interrupted (signal: 2[..])")
        .stderr_has("  build/dev/bin/app-third-tests: not run");
}

#[test]
fn a_second_ctrl_c_ends_fracht_at_once() {
    if !machine::shell() {
        return;
    }
    let (p, gcc) = project_with_three_test_programs();
    let mut running =
        p.fracht("test").toolchain(&gcc).env(fakecc::WAITING_PROGRAMS, "app-tests").spawn();
    let program = waiting_program(&p.root(), "app-tests");

    interrupt(&[running.id()]);
    running.wait_for_stderr("waiting for the running test program to end");
    interrupt(&[running.id()]);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !running.has_ended() {
        let waiting = Instant::now() < deadline;
        if !waiting {
            interrupt(&[program]);
        }
        assert!(waiting, "fracht went on waiting for its test program");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(process_exists(program), "the test program was ended with fracht");
    interrupt(&[program]);
    let ended = running.finish();
    assert_eq!(ended.code(), Some(130), "{}", ended.stderr());
}
