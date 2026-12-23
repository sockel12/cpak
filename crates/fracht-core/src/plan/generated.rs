use std::path::Path;

use super::{Action, CommandSpec, Generated, Planner, Step};
use crate::compiler::HeaderReport;
use crate::generate::GENERATED_DIR;
use crate::layout;

impl Planner<'_> {
    /// Runs the unit's `[[generate]]` steps, once.
    pub(super) fn generated(&mut self, index: usize) -> Generated {
        if let Some(generated) = &self.generated[index] {
            return generated.clone();
        }
        let unit = &self.input.units[index];
        let label = unit.label();
        let mut generated = Generated::default();
        for generator in &unit.generate {
            let step = generator.name.as_str();
            let dir = self.out_dir(index).join(GENERATED_DIR).join(label).join(step);
            let mut include_dirs = Vec::new();
            let mut writers = Vec::new();
            for invocation in generator.invocations(&unit.root, &dir) {
                let (subject, run) = match &invocation.input {
                    Some(input) => (format!("{label} {step} {input}"), format!("each/{input}")),
                    None => (format!("{label} {step}"), "once".to_owned()),
                };
                let built = generator.built_programs();
                let mut inputs = vec![generator.program.clone()];
                inputs
                    .extend(built.iter().filter(|program| **program != generator.program).cloned());
                inputs.extend(invocation.inputs);
                let fingerprint = format!("{GENERATED_DIR}/{label}/{step}/{run}");
                let action = self.push(Action {
                    step: Step::Generate {
                        dir: dir.clone(),
                        outputs: invocation.outputs.clone(),
                        built,
                    },
                    package: label.to_owned(),
                    subject,
                    command: CommandSpec {
                        program: generator.program.clone(),
                        args: invocation.args,
                        cwd: unit.root.clone(),
                    },
                    inputs,
                    output: invocation.outputs.first().cloned().unwrap_or_else(|| dir.clone()),
                    headers: invocation.depfile.map(HeaderReport::Depfile),
                    fingerprint: self.fingerprint(index, &fingerprint),
                    needs: Vec::new(),
                    after: Vec::new(),
                });
                for output in invocation.outputs {
                    let relative = output.strip_prefix(&dir).unwrap_or(&output);
                    let relative = relative.to_string_lossy().into_owned();
                    if layout::is_source(&relative) {
                        let name = format!("{GENERATED_DIR}/{step}/{relative}");
                        generated.sources.push((output, name, action));
                        continue;
                    }
                    if include_dirs.is_empty() {
                        include_dirs.push(dir.clone());
                    }
                    if let Some(parent) = output.parent().map(Path::to_owned)
                        && !include_dirs.contains(&parent)
                    {
                        include_dirs.push(parent);
                    }
                    if !generated.other_files.contains(&action) {
                        generated.other_files.push(action);
                    }
                    if !writers.contains(&action) {
                        writers.push(action);
                    }
                }
            }
            if generator.public {
                generated.public_dirs.extend(include_dirs.iter().cloned());
                generated.public_actions.extend(writers);
            }
            generated.include_dirs.extend(include_dirs);
        }
        self.generated[index] = Some(generated.clone());
        generated
    }
}
