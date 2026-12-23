//! What `fracht test` says and returns when Ctrl-C ends a run of several
//! test programs early.

use std::fmt::Write;

/// 128 plus the number of `SIGINT`, as a shell reports a program it ended.
pub const EXIT_CODE: u8 = 130;

/// Said when the first Ctrl-C arrives, while the running program ends.
pub const WAITING: &str = "interrupted: waiting for the running test program to end; \
                           press Ctrl-C again to end fracht at once";

/// How a test program that ran to its end, or was ended, turned out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    /// Failed, with the text of its exit status.
    Failed(String),
    /// Ended while Ctrl-C was waited for, with the text of its exit status.
    Interrupted(String),
    NotRun,
}

/// The test programs in the order they were to run, with what became of each.
pub fn summary(programs: &[(String, Outcome)]) -> String {
    let ended = programs
        .iter()
        .filter(|(_, result)| matches!(result, Outcome::Passed | Outcome::Failed(_)))
        .count();
    let mut text =
        format!("interrupted: {ended} of {} test programs ran to the end", programs.len());
    for (name, result) in programs {
        let outcome = match result {
            Outcome::Passed => "passed".to_owned(),
            Outcome::Failed(status) => format!("failed ({status})"),
            Outcome::Interrupted(status) => format!("interrupted ({status})"),
            Outcome::NotRun => "not run".to_owned(),
        };
        let _ = write!(text, "\n  {name}: {outcome}");
    }
    text
}

/// What became of a program that ended. One that failed after Ctrl-C is not
/// counted as a failure of its tests, and one that passed all the same is not
/// blamed on the interruption.
pub fn outcome(interrupted: bool, success: bool, status: &str) -> Outcome {
    match (success, interrupted) {
        (true, _) => Outcome::Passed,
        (false, true) => Outcome::Interrupted(status.to_owned()),
        (false, false) => Outcome::Failed(status.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str, result: Outcome) -> (String, Outcome) {
        (name.to_owned(), result)
    }

    #[test]
    fn summary_names_each_program_in_order() {
        let programs = [
            named("build/dev/bin/a-tests", Outcome::Passed),
            named("build/dev/bin/b-tests", Outcome::Failed("exit status: 1".into())),
            named("build/dev/bin/c-tests", Outcome::Interrupted("signal: 2 (SIGINT)".into())),
            named("build/dev/bin/d-tests", Outcome::NotRun),
        ];
        assert_eq!(
            summary(&programs),
            "interrupted: 2 of 4 test programs ran to the end\n  \
             build/dev/bin/a-tests: passed\n  \
             build/dev/bin/b-tests: failed (exit status: 1)\n  \
             build/dev/bin/c-tests: interrupted (signal: 2 (SIGINT))\n  \
             build/dev/bin/d-tests: not run"
        );
    }

    #[test]
    fn only_a_program_that_failed_after_ctrl_c_is_interrupted() {
        assert_eq!(outcome(true, true, "exit status: 0"), Outcome::Passed);
        assert_eq!(outcome(false, true, "exit status: 0"), Outcome::Passed);
        assert_eq!(
            outcome(true, false, "signal: 2 (SIGINT)"),
            Outcome::Interrupted("signal: 2 (SIGINT)".into())
        );
        assert_eq!(
            outcome(false, false, "exit status: 1"),
            Outcome::Failed("exit status: 1".into())
        );
    }

    #[test]
    fn exit_code_is_128_plus_sigint() {
        assert_eq!(EXIT_CODE, 128 + 2);
    }
}
