use fracht_testkit::{fakecc, project};

#[test]
fn version_names_the_tool() {
    let expected = format!("fracht {}", fracht_core::brand::version());
    project().build().fracht("--version").assert().success().stdout_has(&expected);
}

#[test]
fn no_command_prints_usage_and_fails() {
    project().build().fracht("").assert().failure().stderr_has("Usage: fracht");
}

#[test]
fn self_test_passes_on_this_machine() {
    project().build().fracht("self-test").assert().success().stdout_has("self-test: PASS");
}

#[test]
fn fake_compiler_answers_as_configured_and_records_calls() {
    let p = project().file("src/main.cpp", "int main() {}\n").build();
    let gcc = p.install(fakecc::gcc("4.4.7"));

    p.command(gcc.cxx()).args("--version").assert().success().stdout_has("g++ (GCC) 4.4.7");
    p.command(gcc.cxx()).args("-c src/main.cpp -o build/main.o").assert().success();

    assert!(p.root().join("build/main.o").is_file());
    let calls = gcc.invocations();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].program, "g++");
    assert_eq!(calls[1].args, ["-c", "src/main.cpp", "-o", "build/main.o"]);
    assert_eq!(calls[1].cwd, p.root());
}
