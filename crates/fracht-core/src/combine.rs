//! The plans of the builds of one command, joined into one graph of actions
//! that runs under one limit of jobs: the members of a workspace and the
//! tools their `[[generate]]` steps run.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};

use crate::plan::{Action, BuildPlan, Step};

/// A plan to join, with what its actions are made with besides their
/// commands. Two plans that hold one action must agree on it.
#[derive(Clone, Copy, Debug)]
pub struct Part<'a> {
    pub plan: &'a BuildPlan,
    /// For a build step: such as the compiler's identity.
    pub build: &'a str,
    /// For a `[[generate]]` step: such as the environment of its tools.
    pub generate: &'a str,
}

impl Part<'_> {
    fn salt(&self, action: &Action) -> &str {
        if matches!(action.step, Step::Generate { .. }) { self.generate } else { self.build }
    }
}

/// The actions of the joined plans, each once.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Combined {
    /// Only the actions; the programs and tests stay with each plan.
    pub plan: BuildPlan,
    /// For each action, the part it was first found in, by its place.
    pub part: Vec<usize>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum CombineError {
    #[error(
        "fracht failed internally: two different steps write {}: {first} and {second}\n  \
         this is a bug of fracht; please report it with the manifests of the packages",
        output.display()
    )]
    SameOutput { output: PathBuf, first: String, second: String },
    #[error(
        "fracht failed internally: the steps of the build wait for each other, among them {step}\n  \
         this is a bug of fracht; please report it with the manifests of the packages"
    )]
    Cycle { step: String },
}

/// Joins `parts` in their order. An action that several plans hold, one
/// that writes the same files with the same command, is kept once and waits
/// for what it waits for in any of them. A `[[generate]]` step waits for the
/// actions that build the programs it runs.
pub fn combine(parts: &[Part<'_>]) -> Result<Combined, CombineError> {
    let mut combined = Combined::default();
    let mut salts: Vec<&str> = Vec::new();
    let mut by_output: BTreeMap<&Path, usize> = BTreeMap::new();
    for (at, part) in parts.iter().enumerate() {
        let actions = &part.plan.actions;
        let mut places = Vec::with_capacity(actions.len());
        for action in actions {
            let salt = part.salt(action);
            let known = outputs(action).find_map(|output| by_output.get(output).copied());
            let place = match known {
                Some(known) => {
                    let first = combined.plan.actions.get(known);
                    let same = first.is_some_and(|first| same_work(first, action))
                        && salts.get(known) == Some(&salt);
                    if !same {
                        return Err(CombineError::SameOutput {
                            output: action.output.clone(),
                            first: first.map(Action::title).unwrap_or_default(),
                            second: action.title(),
                        });
                    }
                    known
                }
                None => {
                    let place = combined.plan.actions.len();
                    for output in outputs(action) {
                        by_output.insert(output, place);
                    }
                    let waits_for_nothing =
                        Action { needs: Vec::new(), after: Vec::new(), ..action.clone() };
                    combined.plan.actions.push(waits_for_nothing);
                    combined.part.push(at);
                    salts.push(salt);
                    place
                }
            };
            places.push(place);
        }
        for (action, &place) in actions.iter().zip(&places) {
            let needs: Vec<usize> =
                action.needs.iter().filter_map(|&i| places.get(i).copied()).collect();
            let after: Vec<usize> =
                action.after.iter().filter_map(|&i| places.get(i).copied()).collect();
            if let Some(joined) = combined.plan.actions.get_mut(place) {
                add(&mut joined.needs, needs);
                add(&mut joined.after, after);
            }
        }
    }
    for action in &mut combined.plan.actions {
        let Step::Generate { built, .. } = &action.step else { continue };
        let makers: Vec<usize> =
            built.iter().filter_map(|program| by_output.get(program.as_path()).copied()).collect();
        add(&mut action.after, makers);
    }
    check_order(&combined.plan.actions)?;
    Ok(combined)
}

fn outputs(action: &Action) -> impl Iterator<Item = &Path> {
    let outputs = match &action.step {
        Step::Generate { outputs, .. } => outputs.as_slice(),
        _ => std::slice::from_ref(&action.output),
    };
    std::iter::once(action.output.as_path()).chain(outputs.iter().map(PathBuf::as_path))
}

/// Whether two actions do the same, whatever they wait for.
fn same_work(one: &Action, other: &Action) -> bool {
    one.step == other.step
        && one.package == other.package
        && one.subject == other.subject
        && one.command == other.command
        && one.inputs == other.inputs
        && one.output == other.output
        && one.headers == other.headers
        && one.fingerprint == other.fingerprint
}

fn add(to: &mut Vec<usize>, places: Vec<usize>) {
    for place in places {
        if !to.contains(&place) {
            to.push(place);
        }
    }
}

/// An executor given actions that wait for each other would wait forever.
fn check_order(actions: &[Action]) -> Result<(), CombineError> {
    let mut waiting: Vec<usize> = actions.iter().map(|a| a.needs.len() + a.after.len()).collect();
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); actions.len()];
    for (index, action) in actions.iter().enumerate() {
        for &before in action.needs.iter().chain(&action.after) {
            if let Some(dependents) = dependents.get_mut(before) {
                dependents.push(index);
            }
        }
    }
    let mut ready: VecDeque<usize> = (0..actions.len()).filter(|&i| waiting[i] == 0).collect();
    let mut done = 0;
    while let Some(index) = ready.pop_front() {
        done += 1;
        for &dependent in dependents.get(index).into_iter().flatten() {
            if let Some(count) = waiting.get_mut(dependent) {
                *count -= 1;
                if *count == 0 {
                    ready.push_back(dependent);
                }
            }
        }
    }
    if done == actions.len() {
        return Ok(());
    }
    let stuck = waiting.iter().position(|&count| count > 0);
    let step = stuck.and_then(|index| actions.get(index)).map(Action::title).unwrap_or_default();
    Err(CombineError::Cycle { step })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::CommandSpec;

    fn action(output: &str, needs: &[usize]) -> Action {
        Action {
            step: Step::Compile { source: PathBuf::from(format!("/src/{output}.cpp")) },
            package: "p".to_owned(),
            subject: output.to_owned(),
            command: CommandSpec {
                program: PathBuf::from("/bin/cc"),
                args: vec![output.to_owned()],
                cwd: PathBuf::from("/"),
            },
            inputs: Vec::new(),
            output: PathBuf::from(format!("/out/{output}")),
            headers: None,
            fingerprint: PathBuf::from(format!("/fp/{output}")),
            needs: needs.to_vec(),
            after: Vec::new(),
        }
    }

    fn plan(actions: Vec<Action>) -> BuildPlan {
        BuildPlan { actions, ..BuildPlan::default() }
    }

    fn part(plan: &BuildPlan) -> Part<'_> {
        Part { plan, build: "gcc 13", generate: "tools" }
    }

    fn outputs_of(combined: &Combined) -> Vec<String> {
        let names = combined.plan.actions.iter().map(|a| a.subject.clone());
        names.collect()
    }

    #[test]
    fn one_plan_stays_as_it_is() {
        let one = plan(vec![action("a.o", &[]), action("b.o", &[]), action("lib.a", &[0, 1])]);
        let combined = combine(&[part(&one)]).unwrap();
        assert_eq!(combined.plan.actions, one.actions);
        assert_eq!(combined.part, vec![0, 0, 0]);
    }

    #[test]
    fn an_action_of_two_plans_is_kept_once_and_their_waits_are_renumbered() {
        let lib = plan(vec![action("core.o", &[]), action("libcore.a", &[0])]);
        let app = plan(vec![
            action("main.o", &[]),
            action("core.o", &[]),
            action("libcore.a", &[1]),
            action("app", &[0, 2]),
        ]);
        let combined = combine(&[part(&lib), part(&app)]).unwrap();
        assert_eq!(outputs_of(&combined), ["core.o", "libcore.a", "main.o", "app"]);
        assert_eq!(combined.part, vec![0, 0, 1, 1]);
        assert_eq!(combined.plan.actions[1].needs, vec![0]);
        assert_eq!(combined.plan.actions[3].needs, vec![2, 1]);
    }

    #[test]
    fn a_shared_action_waits_for_what_either_plan_has_it_wait_for() {
        let mut first = action("x.o", &[]);
        first.after = vec![1];
        let one = plan(vec![first, action("gen", &[])]);
        let other = plan(vec![action("x.o", &[1]), action("other", &[])]);
        let combined = combine(&[part(&one), part(&other)]).unwrap();
        assert_eq!(combined.plan.actions[0].after, vec![1]);
        assert_eq!(combined.plan.actions[0].needs, vec![2]);
    }

    #[test]
    fn two_different_actions_for_one_output_are_an_internal_error_that_names_it() {
        let one = plan(vec![action("x.o", &[])]);
        let mut changed = action("x.o", &[]);
        changed.command.args.push("-O2".to_owned());
        let other = plan(vec![changed]);
        let error = combine(&[part(&one), part(&other)]).unwrap_err();
        let CombineError::SameOutput { output, .. } = &error else { panic!("{error:?}") };
        assert_eq!(output, Path::new("/out/x.o"));
        assert!(
            error
                .to_string()
                .starts_with("fracht failed internally: two different steps write /out/x.o"),
            "{error}"
        );
    }

    #[test]
    fn the_same_action_with_another_compiler_is_an_internal_error() {
        let one = plan(vec![action("x.o", &[])]);
        let other = Part { build: "clang 17", ..part(&one) };
        assert!(matches!(combine(&[part(&one), other]), Err(CombineError::SameOutput { .. })));
    }

    #[test]
    fn a_generate_step_compares_the_environment_of_its_tools_not_the_compiler() {
        let mut generate = action("gen.cpp", &[]);
        generate.step = Step::Generate {
            dir: PathBuf::from("/out"),
            outputs: vec![PathBuf::from("/out/gen.cpp")],
            built: Vec::new(),
        };
        let one = plan(vec![generate]);
        let other = Part { build: "clang 17", ..part(&one) };
        assert_eq!(combine(&[part(&one), other]).unwrap().plan.actions.len(), 1);
        let tools = Part { generate: "other tools", ..part(&one) };
        assert!(combine(&[part(&one), tools]).is_err());
    }

    #[test]
    fn an_action_writing_another_actions_second_output_conflicts() {
        let mut generate = action("a.cpp", &[]);
        generate.step = Step::Generate {
            dir: PathBuf::from("/out"),
            outputs: vec![PathBuf::from("/out/a.cpp"), PathBuf::from("/out/b.hpp")],
            built: Vec::new(),
        };
        let one = plan(vec![generate]);
        let other = plan(vec![action("b.hpp", &[])]);
        let error = combine(&[part(&one), part(&other)]).unwrap_err();
        assert!(matches!(error, CombineError::SameOutput { .. }), "{error:?}");
    }

    #[test]
    fn a_generate_step_waits_for_the_build_of_the_program_it_runs() {
        let tool = plan(vec![action("tool.o", &[]), action("tool", &[0])]);
        let mut generate = action("gen.cpp", &[]);
        generate.step = Step::Generate {
            dir: PathBuf::from("/out"),
            outputs: vec![PathBuf::from("/out/gen.cpp")],
            built: vec![PathBuf::from("/out/tool")],
        };
        let app = plan(vec![generate, action("gen.o", &[0])]);
        let combined = combine(&[part(&tool), part(&app)]).unwrap();
        assert_eq!(combined.plan.actions[2].after, vec![1]);
        assert!(combined.plan.actions[2].needs.is_empty());
    }

    #[test]
    fn plans_whose_actions_wait_for_each_other_are_an_internal_error() {
        let one = plan(vec![action("a", &[1]), action("b", &[])]);
        let other = plan(vec![action("b", &[1]), action("a", &[])]);
        let error = combine(&[part(&one), part(&other)]).unwrap_err();
        assert!(matches!(error, CombineError::Cycle { .. }), "{error:?}");
    }
}
